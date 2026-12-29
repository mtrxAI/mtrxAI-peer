//! Files the user attaches to an agent session.
//!
//! The peer keeps the originals in `<data_dir>/agent_uploads/<session>/`, not in the project, so an
//! upload never ends up in a repository. Host sessions read that folder directly (read-only);
//! container sessions get a copy in [`CONTAINER_DIR`], written through `exec` because the peer may
//! itself run in a container and then cannot offer its own folders as mounts.
//!
//! Uploads arrive in chunks of base64 JSON, small enough for the link to a paired device.

use super::sandbox::{exec_script, SandboxSpec};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where container sessions find the files.
pub const CONTAINER_DIR: &str = "/tmp/uploads";
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 120;
/// Unfinished uploads, inside the session's folder.
const PARTS_DIR: &str = ".parts";
/// Latest images shown to the model with each call, and their longest side.
const MAX_IMAGES: usize = 4;
const IMAGE_SIDE: u32 = 1280;
/// Key of a stored user message that lists its files; removed before the model sees it.
const KEY: &str = "attachments";

/// A file of the session, as named by [`receive`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    #[serde(default)]
    pub size: u64,
    /// Made by the app (the text of a PDF), not picked by the user.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub derived: bool,
}

#[derive(Debug, Deserialize)]
pub struct Chunk {
    pub name: String,
    /// Returned by the first chunk, required by the next ones.
    #[serde(default)]
    pub upload_id: Option<String>,
    #[serde(default)]
    pub offset: u64,
    pub data_b64: String,
    /// Last chunk.
    #[serde(default)]
    pub done: bool,
}

pub fn session_dir(session_id: &str) -> PathBuf {
    super::config::data_dir().join("agent_uploads").join(session_id)
}

/// Folder of the uploads on this computer, without symlinks.
pub fn host_dir(session_id: &str) -> String {
    let dir = session_dir(session_id);
    std::fs::canonicalize(&dir).unwrap_or(dir).to_string_lossy().to_string()
}

/// Folder of the uploads as told to the agent.
pub fn visible_dir(session_id: &str, host: bool) -> String {
    if !host {
        // The container is shared by the sessions of a project.
        return format!("{CONTAINER_DIR}/{session_id}");
    }
    let dir = host_dir(session_id);
    // Tools run in a POSIX shell on Windows too, where C:/... is the form that always works.
    if cfg!(windows) { dir.trim_start_matches(r"\\?\").replace('\\', "/") } else { dir }
}

/// A plain file name that works on every system, whatever the client sent.
pub fn safe_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = last
        .chars()
        .map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let clean = clean.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if clean.is_empty() {
        return "file".into();
    }
    let (stem, ext) = split_ext(clean);
    let device = matches!(stem.to_ascii_lowercase().as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4 && stem.is_ascii() && ["com", "lpt"].contains(&stem[..3].to_ascii_lowercase().as_str()));
    let prefix = if device || stem.starts_with('-') { "_" } else { "" };
    let ext: String = ext.chars().take(20).collect();
    let stem: String = stem.chars().take(MAX_NAME_CHARS - ext.chars().count()).collect();
    format!("{prefix}{stem}{ext}")
}

/// `("report", ".pdf")`.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    }
}

/// Store one chunk. Answers `{upload_id}` until the last one, then `{file}` with its final name.
pub fn receive(dir: &Path, chunk: &Chunk) -> Result<Value, String> {
    let io = |e: std::io::Error| format!("the file could not be saved: {e}");
    let data = B64.decode(chunk.data_b64.as_bytes()).map_err(|_| "data_b64 is not valid base64")?;
    let id = match &chunk.upload_id {
        Some(id) => uuid::Uuid::parse_str(id).map_err(|_| "invalid upload_id")?,
        None if chunk.offset == 0 => uuid::Uuid::new_v4(),
        None => return Err("upload_id is required after the first chunk".into()),
    };
    let parts = dir.join(PARTS_DIR);
    std::fs::create_dir_all(&parts).map_err(io)?;
    let part = parts.join(id.to_string());
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if have != chunk.offset {
        return Err(format!("expected the chunk at offset {have}"));
    }
    let size = have + data.len() as u64;
    if size > MAX_FILE_BYTES {
        let _ = std::fs::remove_file(&part);
        return Err(format!("the file is larger than {} MB", MAX_FILE_BYTES / 1024 / 1024));
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&part).map_err(io)?;
    f.write_all(&data).map_err(io)?;
    drop(f);
    if !chunk.done {
        return Ok(json!({"upload_id": id.to_string()}));
    }
    let name = reserve_name(dir, &safe_name(&chunk.name)).map_err(io)?;
    std::fs::rename(&part, dir.join(&name)).map_err(io)?;
    Ok(json!({"file": Attachment { name, size, derived: false }}))
}

/// Create an empty file under the first free name: `a.txt`, `a-2.txt`, ...
fn reserve_name(dir: &Path, name: &str) -> std::io::Result<String> {
    let (stem, ext) = split_ext(name);
    let mut n = 1;
    loop {
        let candidate = if n == 1 { name.to_string() } else { format!("{stem}-{n}{ext}") };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&candidate)) {
            Ok(_) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Finished uploads of a session.
fn stored(dir: &Path) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            Some((e.file_name().to_string_lossy().to_string(), m.len()))
        })
        .collect();
    out.sort();
    out
}

pub fn any(session_id: &str) -> bool {
    !stored(&session_dir(session_id)).is_empty()
}

/// The files a message refers to, with their real size.
pub fn check(dir: &Path, wanted: Vec<Attachment>) -> Result<Vec<Attachment>, String> {
    let have: HashMap<String, u64> = stored(dir).into_iter().collect();
    wanted
        .into_iter()
        .map(|a| match have.get(&a.name) {
            Some(size) => Ok(Attachment { size: *size, ..a }),
            None => Err(format!("attached file '{}' was not uploaded", a.name)),
        })
        .collect()
}

/// Text that tells the model about the files of a message.
pub fn describe(files: &[Attachment], visible_dir: &str) -> String {
    let mut out = String::from("Files attached by the user:");
    for f in files {
        let note = if f.derived { "; the text of the file above, read this one instead" } else { "" };
        out.push_str(&format!("\n- {visible_dir}/{} ({} bytes{note})", f.name, f.size));
    }
    out
}

/// Copy the files a container session does not have yet. `delivered` avoids asking again.
pub async fn deliver(spec: &SandboxSpec, delivered: &mut HashSet<String>) -> Result<(), String> {
    if spec.is_host() {
        return Ok(());
    }
    let dir = session_dir(&spec.session_id);
    let into = visible_dir(&spec.session_id, false);
    for (name, _) in stored(&dir) {
        if delivered.contains(&name) {
            continue;
        }
        let failed = |e: String| format!("the attached file '{name}' could not be copied into the sandbox: {e}");
        let target = format!("{into}/{name}");
        let there = exec_script(spec, r#"[ -f "$1" ]"#, &[&target], None, Duration::from_secs(30)).await.map_err(failed)?;
        if !there.success() {
            let data = tokio::fs::read(dir.join(&name)).await.map_err(|e| failed(e.to_string()))?;
            let script = r#"mkdir -p "$1" && cat > "$1/.partial" && mv -f "$1/.partial" "$2""#;
            let out = exec_script(spec, script, &[&into, &target], Some(data), Duration::from_secs(120))
                .await
                .map_err(failed)?;
            if !out.success() {
                return Err(failed(out.stderr.trim().to_string()));
            }
        }
        delivered.insert(name);
    }
    Ok(())
}

/// Names listed by the user messages in `messages`, to pass on to a subtask.
pub fn listed(messages: &[Value]) -> Value {
    let names = messages.iter().filter_map(|m| m[KEY].as_array()).flatten().cloned().collect();
    Value::Array(names)
}

/// A user message as kept in the transcript.
pub fn user_message(text: &str, files: &[Attachment], visible_dir: &str) -> Value {
    if files.is_empty() {
        return json!({"role": "user", "content": text});
    }
    let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    let content = format!("{text}\n\n{}", describe(files, visible_dir));
    json!({"role": "user", "content": content.trim_start(), KEY: names})
}

fn is_image(name: &str) -> bool {
    let ext = split_ext(name).1.to_ascii_lowercase();
    matches!(ext.as_str(), ".png" | ".jpg" | ".jpeg" | ".webp")
}

pub fn has_images(messages: &[Value]) -> bool {
    listed(messages).as_array().is_some_and(|l| l.iter().filter_map(Value::as_str).any(is_image))
}

/// Turn stored messages into what the model gets: with `show`, the latest images become content
/// parts; otherwise the model is told that it cannot see them.
pub async fn for_model(messages: &mut [Value], dir: &Path, show: bool, cache: &mut HashMap<String, Option<String>>) {
    let mut left = MAX_IMAGES;
    for m in messages.iter_mut().rev() {
        let Some(names) = m.as_object_mut().and_then(|o| o.remove(KEY)) else {
            continue;
        };
        let mut parts = Vec::new();
        let mut hidden = Vec::new();
        for name in names.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|n| is_image(n)) {
            let mut url = None;
            if show && left > 0 {
                if !cache.contains_key(name) {
                    let path = dir.join(name);
                    let made = tokio::task::spawn_blocking(move || image_url(&path).ok()).await.ok().flatten();
                    cache.insert(name.to_string(), made);
                }
                url = cache[name].clone();
            }
            match url {
                Some(url) => {
                    left -= 1;
                    parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                }
                None => hidden.push(name.to_string()),
            }
        }
        let mut text = m["content"].as_str().unwrap_or("").to_string();
        if !hidden.is_empty() {
            text.push_str(&format!("\n(Not shown to you as a picture: {}. Do not guess what it shows.)", hidden.join(", ")));
        }
        if parts.is_empty() {
            m["content"] = Value::String(text);
        } else {
            parts.insert(0, json!({"type": "text", "text": text}));
            m["content"] = Value::Array(parts);
        }
    }
}

/// The picture upright and small enough for a model, as a JPEG `data:` URL.
fn image_url(path: &Path) -> Result<String, String> {
    use image::ImageDecoder;
    let text = |e: image::ImageError| e.to_string();
    let reader = image::ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(text)?;
    let orientation = decoder.orientation().map_err(text)?;
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(text)?;
    img.apply_orientation(orientation);
    if img.width().max(img.height()) > IMAGE_SIDE {
        img = img.resize(IMAGE_SIDE, IMAGE_SIDE, image::imageops::FilterType::Triangle);
    }
    // JPEG has no transparency: put the picture on white.
    let rgba = img.to_rgba8();
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (out, p) in rgb.pixels_mut().zip(rgba.pixels()) {
        let a = p[3] as u32;
        *out = image::Rgb([0, 1, 2].map(|i| ((p[i] as u32 * a + 255 * (255 - a)) / 255) as u8));
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80).encode_image(&rgb).map_err(text)?;
    Ok(format!("data:image/jpeg;base64,{}", B64.encode(jpeg)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("mtrxai-uploads-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn chunk(name: &str, id: Option<&str>, offset: u64, data: &[u8], done: bool) -> Chunk {
        Chunk { name: name.into(), upload_id: id.map(str::to_string), offset, data_b64: B64.encode(data), done }
    }

    #[test]
    fn names_cannot_leave_the_folder() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name(r"C:\Users\x\Report 1.pdf"), "Report 1.pdf");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name(".env"), "env");
        assert_eq!(safe_name("a:b\n?.txt"), "a_b__.txt");
        assert_eq!(safe_name("-rf"), "_-rf");
        assert_eq!(safe_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_name("com1"), "_com1");
        assert_eq!(safe_name("perché.md"), "perché.md");
        assert!(safe_name(&("x".repeat(500) + ".pdf")).ends_with("x.pdf"));
        assert_eq!(safe_name(&("x".repeat(500) + ".pdf")).chars().count(), MAX_NAME_CHARS);
    }

    #[test]
    fn chunks_are_joined_in_order() {
        let d = tmp();
        let first = receive(&d, &chunk("a.txt", None, 0, b"hello ", false)).unwrap();
        let id = first["upload_id"].as_str().unwrap();
        assert!(stored(&d).is_empty(), "unfinished files are not offered");
        assert!(receive(&d, &chunk("a.txt", Some(id), 3, b"x", false)).is_err());
        assert!(receive(&d, &chunk("a.txt", Some("../x"), 6, b"x", false)).is_err());
        let last = receive(&d, &chunk("a.txt", Some(id), 6, b"world", true)).unwrap();
        assert_eq!(last["file"], json!({"name": "a.txt", "size": 11}));
        assert_eq!(std::fs::read(d.join("a.txt")).unwrap(), b"hello world");
        // The same name again does not replace the first file.
        let again = receive(&d, &chunk("a.txt", None, 0, b"2", true)).unwrap();
        assert_eq!(again["file"]["name"], "a-2.txt");
        let files = check(&d, vec![Attachment { name: "a.txt".into(), size: 0, derived: false }]).unwrap();
        assert_eq!(files[0].size, 11);
        assert!(check(&d, vec![Attachment { name: "../a".into(), size: 0, derived: false }]).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn images_reach_the_model_only_when_shown() {
        let d = tmp();
        image::RgbaImage::from_pixel(2000, 1000, image::Rgba([0, 0, 0, 0])).save(d.join("shot.png")).unwrap();
        let files = vec![
            Attachment { name: "shot.png".into(), size: 9, derived: false },
            Attachment { name: "n.txt".into(), size: 1, derived: false },
        ];
        let stored = user_message("look", &files, "/tmp/uploads");
        assert!(has_images(std::slice::from_ref(&stored)));
        assert!(stored["content"].as_str().unwrap().contains("/tmp/uploads/shot.png (9 bytes)"));

        let mut shown = vec![stored.clone()];
        for_model(&mut shown, &d, true, &mut HashMap::new()).await;
        assert!(shown[0].get(KEY).is_none());
        let url = shown[0]["content"][1]["image_url"]["url"].as_str().unwrap();
        let jpeg = B64.decode(url.strip_prefix("data:image/jpeg;base64,").unwrap()).unwrap();
        let img = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        assert_eq!(img.dimensions(), (1280, 640));
        assert!(img.get_pixel(5, 5)[0] > 250, "transparent turns white");

        let mut text = vec![stored];
        for_model(&mut text, &d, false, &mut HashMap::new()).await;
        assert!(text[0].get(KEY).is_none());
        assert!(text[0]["content"].as_str().unwrap().contains("Not shown to you as a picture: shot.png"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
