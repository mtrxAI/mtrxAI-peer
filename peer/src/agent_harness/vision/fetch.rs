//! Downloads (SHA-256 checked, with progress for the UI) and archive unpacking for the vision
//! runtime, GPU libraries and models.

use super::catalog::{ArchiveKind, Download};
use futures_util::StreamExt;
use once_cell::sync::Lazy;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone)]
struct Progress {
    what: String,
    done: u64,
    total: u64,
}

static PROGRESS: Lazy<Mutex<Option<Progress>>> = Lazy::new(|| Mutex::new(None));

fn set_progress(p: Option<Progress>) {
    if let Ok(mut g) = PROGRESS.lock() {
        *g = p;
    }
}

/// Current download, for the status endpoint.
pub fn progress() -> Option<Value> {
    let g = PROGRESS.lock().ok()?;
    g.as_ref().map(|p| {
        json!({
            "what": p.what,
            "done": p.done,
            "total": p.total,
            "percent": (p.done * 100).checked_div(p.total).unwrap_or(0).min(100),
        })
    })
}

/// "still downloading …" text for requests that arrive mid-download.
pub fn progress_text() -> Option<String> {
    let g = PROGRESS.lock().ok()?;
    g.as_ref().map(|p| {
        match (p.done * 100).checked_div(p.total) {
            Some(pct) => format!("{} ({}%)", p.what, pct.min(100)),
            None => p.what.clone(),
        }
    })
}

/// Extra trust roots from `SSL_CERT_FILE` (TLS-inspecting corporate proxies); the bundled
/// webpki roots stay in place.
fn extra_root_certs() -> Vec<reqwest::Certificate> {
    let Ok(path) = std::env::var("SSL_CERT_FILE") else {
        return Vec::new();
    };
    let Ok(pem) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    pem.split_inclusive("-----END CERTIFICATE-----")
        .filter(|c| c.contains("-----BEGIN CERTIFICATE-----"))
        .filter_map(|c| reqwest::Certificate::from_pem(c.trim().as_bytes()).ok())
        .collect()
}

pub fn http() -> Result<reqwest::Client, String> {
    client(|b| b)
}

/// Like [`http`], with other options.
pub fn client(
    options: impl FnOnce(reqwest::ClientBuilder) -> reqwest::ClientBuilder,
) -> Result<reqwest::Client, String> {
    let mut builder = options(
        reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(20)),
    );
    for cert in extra_root_certs() {
        builder = builder.add_root_certificate(cert);
    }
    builder.build().map_err(|e| e.to_string())
}

/// Download `url` to `dest`. With `sha256`, a mismatch deletes the file and fails. Returns the
/// SHA-256 and size. `max_bytes` stops oversized downloads (imports from arbitrary URLs).
pub async fn download(
    url: &str,
    sha256: Option<&str>,
    dest: &Path,
    label: &str,
    max_bytes: Option<u64>,
) -> Result<(String, u64), String> {
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    tracing::info!(url, dest = %dest.display(), "vision: downloading");
    let res = http()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("download failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("download of {url} returned {}", res.status()));
    }
    let total = res.content_length().unwrap_or(0);
    if let (Some(max), true) = (max_bytes, total > 0) {
        if total > max {
            return Err(format!("{url} is too large ({} MB)", total / 1_000_000));
        }
    }
    let tmp = dest.with_extension("part");
    let mut file = tokio::fs::File::create(&tmp)
        .await
        .map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut stream = res.bytes_stream();
    let mut done = 0u64;
    set_progress(Some(Progress {
        what: format!("Downloading {label}"),
        done,
        total,
    }));
    let result = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("download interrupted: {e}"))?;
            done += chunk.len() as u64;
            if max_bytes.map(|m| done > m).unwrap_or(false) {
                return Err(format!("{url} is too large"));
            }
            hasher.update(&chunk);
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                .await
                .map_err(|e| e.to_string())?;
            if let Ok(mut g) = PROGRESS.lock() {
                if let Some(p) = g.as_mut() {
                    p.done = done;
                }
            }
        }
        tokio::io::AsyncWriteExt::flush(&mut file)
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    set_progress(None);
    drop(file);
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    let got = hex::encode(hasher.finalize());
    if let Some(want) = sha256 {
        if !got.eq_ignore_ascii_case(want) {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(format!("checksum mismatch for {url} (got {got})"));
        }
    }
    tokio::fs::rename(&tmp, dest)
        .await
        .map_err(|e| e.to_string())?;
    Ok((got, done))
}

pub fn set_status(what: &str) {
    set_progress(Some(Progress {
        what: what.to_string(),
        done: 0,
        total: 0,
    }));
}

pub fn clear_status() {
    set_progress(None);
}

/// Download an archive into `dir` and unpack its members there (each to its `dest` name).
pub async fn fetch_archive(d: &Download, dir: &Path, label: &str) -> Result<(), String> {
    let name = d.url.rsplit('/').next().unwrap_or("archive");
    let archive = dir.join(name);
    download(d.url, Some(d.sha256), &archive, label, None).await?;
    set_status(&format!("Unpacking {label}"));
    let members: Vec<(String, PathBuf)> = d
        .members
        .iter()
        .map(|m| (m.path.to_string(), dir.join(m.dest)))
        .collect();
    let r = match d.kind {
        ArchiveKind::Zip => {
            let a = archive.clone();
            tokio::task::spawn_blocking(move || unzip_members(&a, &members))
                .await
                .map_err(|e| e.to_string())?
        }
        ArchiveKind::Tgz => untar_members(&archive, dir, &members).await,
    };
    clear_status();
    let _ = tokio::fs::remove_file(&archive).await;
    r
}

/// Download a zip archive and unpack all of it into the new folder `dir`.
pub async fn fetch_all(url: &str, sha256: &str, dir: &Path, label: &str) -> Result<(), String> {
    let archive = dir.with_extension("zip");
    download(url, Some(sha256), &archive, label, None).await?;
    set_status(&format!("Unpacking {label}"));
    let (from, to) = (archive.clone(), dir.with_extension("part"));
    let dest = dir.to_path_buf();
    let r = tokio::task::spawn_blocking(move || {
        let _ = std::fs::remove_dir_all(&to);
        let f = std::fs::File::open(&from).map_err(|e| e.to_string())?;
        let mut z = zip::ZipArchive::new(f).map_err(|e| format!("bad archive: {e}"))?;
        z.extract(&to).map_err(|e| format!("unpacking failed: {e}"))?;
        std::fs::rename(&to, &dest).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    clear_status();
    let _ = tokio::fs::remove_file(&archive).await;
    r
}

fn copy_entry<R: Read>(mut r: R, dest: &Path) -> Result<(), String> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension("part");
    let mut f =
        std::fs::File::create(&tmp).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::io::copy(&mut r, &mut f).map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

fn unzip_members(archive: &Path, members: &[(String, PathBuf)]) -> Result<(), String> {
    let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut z =
        zip::ZipArchive::new(f).map_err(|e| format!("bad archive {}: {e}", archive.display()))?;
    for (path, dest) in members {
        let entry = z
            .by_name(path)
            .map_err(|e| format!("{path} missing from {}: {e}", archive.display()))?;
        copy_entry(entry, dest)?;
    }
    Ok(())
}

async fn untar_members(
    archive: &Path,
    dir: &Path,
    members: &[(String, PathBuf)],
) -> Result<(), String> {
    let scratch = dir.join(".unpack");
    let _ = tokio::fs::remove_dir_all(&scratch).await;
    tokio::fs::create_dir_all(&scratch)
        .await
        .map_err(|e| e.to_string())?;
    // `tar` ships with Linux, macOS and Windows 10+.
    let out = tokio::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(&scratch)
        .args(members.iter().map(|(p, _)| p))
        .output()
        .await
        .map_err(|e| format!("cannot run tar to unpack {}: {e}", archive.display()))?;
    let mut r = if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "unpacking {} failed: {}",
            archive.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    };
    if r.is_ok() {
        for (path, dest) in members {
            if let Some(p) = dest.parent() {
                let _ = tokio::fs::create_dir_all(p).await;
            }
            if let Err(e) = tokio::fs::rename(scratch.join(path), dest).await {
                r = Err(format!("unpacking {path} failed: {e}"));
                break;
            }
        }
    }
    let _ = tokio::fs::remove_dir_all(&scratch).await;
    r
}

/// Extract every shared library under `nvidia/*/lib` (or `bin` on Windows) of a Python wheel
/// into `dir`, flat.
pub fn unzip_wheel_libs(wheel: &Path, dir: &Path) -> Result<usize, String> {
    let f = std::fs::File::open(wheel).map_err(|e| e.to_string())?;
    let mut z =
        zip::ZipArchive::new(f).map_err(|e| format!("bad wheel {}: {e}", wheel.display()))?;
    let mut n = 0;
    for i in 0..z.len() {
        let entry = z.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        let parts: Vec<&str> = name.split('/').collect();
        let lib = parts.len() == 4
            && parts[0] == "nvidia"
            && (parts[2] == "lib" || parts[2] == "bin")
            && (parts[3].contains(".so") || parts[3].ends_with(".dll"));
        if !lib || entry.is_dir() {
            continue;
        }
        copy_entry(entry, &dir.join(parts[3]))?;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
        let f = std::fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        for (name, data) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn unzips_members_and_wheel_libs() {
        let dir = std::env::temp_dir().join(format!("mtrxai-fetch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.zip");
        write_zip(
            &a,
            &[
                ("runtimes/win-x64/native/onnxruntime.dll", b"ort"),
                ("other.txt", b"x"),
            ],
        );
        unzip_members(
            &a,
            &[(
                "runtimes/win-x64/native/onnxruntime.dll".into(),
                dir.join("rt/onnxruntime.dll"),
            )],
        )
        .unwrap();
        assert_eq!(
            std::fs::read(dir.join("rt/onnxruntime.dll")).unwrap(),
            b"ort"
        );
        assert!(unzip_members(&a, &[("missing".into(), dir.join("m"))]).is_err());

        let w = dir.join("w.whl");
        write_zip(
            &w,
            &[
                ("nvidia/cudnn/lib/libcudnn.so.9", b"c"),
                ("nvidia/cudnn/include/cudnn.h", b"h"),
                ("nvidia/cudnn/lib/__init__.py", b""),
                ("nvidia_cudnn_cu12-9.dist-info/RECORD", b""),
            ],
        );
        assert_eq!(unzip_wheel_libs(&w, &dir.join("libs")).unwrap(), 1);
        assert!(dir.join("libs/libcudnn.so.9").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
