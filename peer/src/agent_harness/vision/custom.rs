//! Models imported by the user: an ONNX file uploaded from the browser or fetched from a URL
//! (e.g. a Hugging Face link). The format, input size and class names are read from the model
//! itself where possible (output names and shapes, Ultralytics `names`/`imgsz` metadata), so
//! most imports need only the file and a name.
//!
//! Layout: `<vision dir>/custom/<id>/model.json` plus the model files next to it. Uploads land in
//! `<vision dir>/uploads/` first and are moved in by the import.

use super::catalog::{self, DetectFormat, DetectModel, Fit, ModelFile, OcrModel, Preprocess};
use crate::agent_harness::config::VisionConfig;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Largest accepted model file.
pub const MAX_MODEL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Uploads not imported within this time are deleted.
const UPLOAD_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CustomModel {
    Detect(DetectModel),
    Ocr(OcrModel),
}

pub fn custom_dir(vision_dir: &Path) -> PathBuf {
    vision_dir.join("custom")
}

fn uploads_dir(vision_dir: &Path) -> PathBuf {
    vision_dir.join("uploads")
}

fn list(vision_dir: &Path) -> Vec<CustomModel> {
    let Ok(rd) = std::fs::read_dir(custom_dir(vision_dir)) else {
        return Vec::new();
    };
    let mut v: Vec<(String, CustomModel)> = rd
        .flatten()
        .filter_map(|e| {
            let raw = std::fs::read_to_string(e.path().join("model.json")).ok()?;
            let m: CustomModel = serde_json::from_str(&raw)
                .map_err(|err| tracing::warn!(path = %e.path().display(), "vision: bad custom model: {err}"))
                .ok()?;
            Some((e.file_name().to_string_lossy().to_string(), m))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.into_iter().map(|(_, m)| m).collect()
}

pub fn list_detect(vision_dir: &Path) -> Vec<DetectModel> {
    list(vision_dir)
        .into_iter()
        .filter_map(|m| match m {
            CustomModel::Detect(d) => Some(d),
            _ => None,
        })
        .collect()
}

pub fn list_ocr(vision_dir: &Path) -> Vec<OcrModel> {
    list(vision_dir)
        .into_iter()
        .filter_map(|m| match m {
            CustomModel::Ocr(o) => Some(o),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------------ inspection

/// Input/output signature of an ONNX model (filled by the engine).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Signature {
    pub inputs: Vec<(String, Vec<i64>)>,
    pub outputs: Vec<(String, Vec<i64>)>,
    pub metadata: HashMap<String, String>,
}

/// User overrides for a detection import.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DetectOptions {
    #[serde(default)]
    pub format: Option<DetectFormat>,
    #[serde(default)]
    pub input: Option<u32>,
    #[serde(default)]
    pub preprocess: Option<Preprocess>,
    /// Class names by output index (one per line also accepted via `labels_text`).
    #[serde(default)]
    pub labels: Option<Vec<String>>,
}

/// Parse Ultralytics' `names` metadata: `{0: 'person', 1: 'bicycle'}`.
pub fn parse_names(s: &str) -> Vec<String> {
    let inner = s.trim().trim_start_matches('{').trim_end_matches('}');
    let mut out: Vec<(usize, String)> = Vec::new();
    // Split on `, <digits>:` boundaries so names may contain commas.
    let mut rest = inner;
    while !rest.trim().is_empty() {
        let Some(colon) = rest.find(':') else { break };
        let Ok(idx) = rest[..colon]
            .trim()
            .trim_start_matches(',')
            .trim()
            .parse::<usize>()
        else {
            break;
        };
        let after = rest[colon + 1..].trim_start();
        let (name, tail) = match after.chars().next() {
            Some(q @ ('\'' | '"')) => {
                let end = after[1..].find(q).map(|i| i + 1).unwrap_or(after.len());
                (
                    &after[1..end.min(after.len())],
                    &after[(end + 1).min(after.len())..],
                )
            }
            _ => {
                let end = after.find(',').unwrap_or(after.len());
                (after[..end].trim(), &after[end..])
            }
        };
        out.push((idx, name.to_string()));
        rest = tail.trim_start().trim_start_matches(',');
    }
    out.sort_by_key(|(i, _)| *i);
    let n = out.last().map(|(i, _)| i + 1).unwrap_or(0);
    let mut v = vec![String::new(); n];
    for (i, name) in out {
        v[i] = name;
    }
    v
}

fn parse_imgsz(s: &str) -> Option<u32> {
    s.trim_matches(|c| c == '[' || c == ']' || c == '(' || c == ')')
        .split(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

/// Work out how to run a detection model from its signature and the user's overrides.
pub fn detect_spec(
    sig: &Signature,
    opts: &DetectOptions,
) -> Result<(DetectFormat, u32, Preprocess, Vec<String>), String> {
    let (in_name, in_shape) = sig.inputs.first().ok_or("the model has no inputs")?;
    if sig.inputs.len() != 1 {
        return Err(format!(
            "the model has {} inputs; only single-image models are supported",
            sig.inputs.len()
        ));
    }
    if in_shape.len() != 4 || (in_shape[1] > 0 && in_shape[1] != 3) {
        return Err(format!(
            "input '{in_name}' is {in_shape:?}; expected an image tensor [1, 3, H, W]"
        ));
    }
    let three: Vec<&(String, Vec<i64>)> =
        sig.outputs.iter().filter(|(_, s)| s.len() == 3).collect();
    let boxes = three.iter().find(|(_, s)| s[2] == 4);
    let detr_logits = boxes.and_then(|b| three.iter().find(|o| o.0 != b.0));
    let format = match opts.format {
        Some(f) => f,
        None if detr_logits.is_some() => DetectFormat::Detr,
        None if !three.is_empty() => DetectFormat::Yolo,
        None => {
            return Err(format!(
                "unrecognized outputs {:?}: expected DETR-style boxes + logits or a YOLO head",
                sig.outputs
            ))
        }
    };
    let names = sig
        .metadata
        .get("names")
        .map(|n| parse_names(n))
        .unwrap_or_default();
    let classes = match format {
        DetectFormat::Detr => detr_logits
            .map(|o| o.1[2])
            .filter(|&c| c > 0)
            .map(|c| c as usize),
        DetectFormat::Yolo => None,
    };
    let mut labels = match (&opts.labels, names.is_empty()) {
        (Some(l), _) if !l.is_empty() => l.iter().map(|s| s.trim().to_string()).collect(),
        (_, false) => names,
        _ => match classes {
            Some(91) => catalog::coco91_labels(),
            Some(80) => catalog::coco80_labels(),
            _ => Vec::new(),
        },
    };
    if format == DetectFormat::Yolo && labels.is_empty() {
        // An 80-class head is almost always COCO.
        if three.iter().any(|(_, s)| s[1] == 84 || s[2] == 84) {
            labels = catalog::coco80_labels();
        }
    }
    if let Some(c) = classes {
        if labels.len() > c {
            return Err(format!(
                "{} class names given but the model has {c} classes",
                labels.len()
            ));
        }
        // Name the remaining outputs so no class is mistaken for "no object".
        if !labels.is_empty() {
            for i in labels.len()..c {
                labels.push(format!("class {i}"));
            }
        }
    }
    let fixed = (in_shape[2] > 0 && in_shape[2] == in_shape[3]).then_some(in_shape[2] as u32);
    let meta = sig.metadata.get("imgsz").and_then(|s| parse_imgsz(s));
    let input = opts.input.or(fixed).or(meta).unwrap_or(640);
    if !(32..=2048).contains(&input) {
        return Err(format!("input size {input} is out of range (32-2048)"));
    }
    if let Some(f) = fixed {
        if f != input {
            return Err(format!("the model's input is fixed at {f}×{f}"));
        }
    }
    let preprocess = opts.preprocess.unwrap_or(match format {
        // Hugging Face exports (`pixel_values`) of D-FINE / RT-DETR take 0-1 pixels; RF-DETR's own
        // export ("input") is ImageNet-normalized.
        DetectFormat::Detr if in_name == "pixel_values" => Preprocess::Unit,
        DetectFormat::Detr => Preprocess::Imagenet,
        DetectFormat::Yolo => Preprocess::Unit,
    });
    Ok((format, input, preprocess, labels))
}

/// Check an OCR recognizer: one image input with height 48 (or dynamic), a 3-D output whose last
/// dimension is the dictionary size + 1 (CTC blank) when known.
pub fn check_rec(sig: &Signature, dict_len: usize) -> Result<(), String> {
    let (name, shape) = sig.inputs.first().ok_or("the recognizer has no inputs")?;
    if shape.len() != 4 || (shape[2] > 0 && shape[2] != 48) {
        return Err(format!(
            "recognizer input '{name}' is {shape:?}; expected a PaddleOCR recognizer [1, 3, 48, W]"
        ));
    }
    let (_, out) = sig.outputs.first().ok_or("the recognizer has no outputs")?;
    if out.len() != 3 {
        return Err(format!(
            "recognizer output is {out:?}; expected [1, T, classes]"
        ));
    }
    let classes = out[2];
    if classes > 0 && classes as usize != dict_len + 1 {
        return Err(format!(
            "the recognizer has {classes} classes but the dictionary has {dict_len} entries (expected {})",
            classes - 1
        ));
    }
    Ok(())
}

/// Check a text detector: one image input and a probability map output.
pub fn check_text_det(sig: &Signature) -> Result<(), String> {
    let (name, shape) = sig
        .inputs
        .first()
        .ok_or("the text detector has no inputs")?;
    if shape.len() != 4 {
        return Err(format!(
            "text detector input '{name}' is {shape:?}; expected [1, 3, H, W]"
        ));
    }
    match sig.outputs.first() {
        Some((_, s)) if s.len() == 4 => Ok(()),
        other => Err(format!(
            "text detector output is {other:?}; expected a [1, 1, H, W] map"
        )),
    }
}

/// Dictionary entries from a PaddleOCR `inference.yml` or a plain list (one entry per line).
pub fn parse_dict_any(text: &str) -> Result<Vec<String>, String> {
    if text.contains("character_dict") {
        return super::ocr::parse_dict(text);
    }
    let mut v: Vec<String> = text
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if v.is_empty() {
        return Err("the character dictionary is empty".into());
    }
    v.push(" ".to_string());
    Ok(v)
}

// ------------------------------------------------------------------ import

/// Where a model file comes from.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Source {
    /// From `PUT /api/client/vision/uploads`.
    #[serde(default)]
    pub upload_id: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
}

impl Source {
    pub fn is_set(&self) -> bool {
        self.upload_id
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
            || self
                .url
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportRequest {
    /// `detect` or `ocr`.
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub license: Option<String>,
    /// The detection model, or the OCR recognizer.
    pub model: Source,
    #[serde(default, flatten)]
    pub detect: DetectOptions,
    /// Class names, one per line (alternative to `labels`).
    #[serde(default)]
    pub labels_text: Option<String>,
    /// OCR: character dictionary file (`inference.yml` or one entry per line)…
    #[serde(default)]
    pub dict: Option<Source>,
    /// …or its text.
    #[serde(default)]
    pub dict_text: Option<String>,
    /// OCR: text detector; the built-in PP-OCRv5 mobile detector when unset.
    #[serde(default)]
    pub det: Option<Source>,
    #[serde(default)]
    pub languages: Option<String>,
}

pub fn new_id(name: &str) -> String {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug: String = slug.chars().take(40).collect();
    let short = uuid::Uuid::new_v4().simple().to_string();
    format!(
        "custom-{}{}",
        if slug.is_empty() {
            String::new()
        } else {
            format!("{slug}-")
        },
        &short[..6]
    )
}

fn valid_upload_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub fn upload_path(vision_dir: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_upload_id(id) {
        return Err("invalid upload id".into());
    }
    Ok(uploads_dir(vision_dir).join(format!("{id}.bin")))
}

/// Start an upload: a fresh id and its temporary path (old uploads are cleaned up).
pub fn new_upload(vision_dir: &Path) -> Result<(String, PathBuf), String> {
    let dir = uploads_dir(vision_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .map(|t| t.elapsed().unwrap_or_default() > UPLOAD_TTL)
                .unwrap_or(false);
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let p = upload_path(vision_dir, &id)?;
    Ok((id, p))
}

/// Bring a source file to `dest` (move an upload, or download a URL).
pub async fn materialize(
    vision_dir: &Path,
    src: &Source,
    dest: &Path,
    label: &str,
) -> Result<u64, String> {
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|e| e.to_string())?;
    }
    if let Some(id) = src.upload_id.as_deref().filter(|s| !s.trim().is_empty()) {
        let p = upload_path(vision_dir, id.trim())?;
        let len = tokio::fs::metadata(&p)
            .await
            .map_err(|_| format!("upload {id} not found (uploads expire after a day)"))?
            .len();
        if tokio::fs::rename(&p, dest).await.is_err() {
            tokio::fs::copy(&p, dest).await.map_err(|e| e.to_string())?;
            let _ = tokio::fs::remove_file(&p).await;
        }
        return Ok(len);
    }
    let url = src
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("no file or URL given")?;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("the URL must start with https://".into());
    }
    let url = hf_resolve_url(url);
    let sha = src
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (_, n) = super::fetch::download(&url, sha, dest, label, Some(MAX_MODEL_BYTES)).await?;
    Ok(n)
}

/// Hugging Face page links (`/blob/`) point at HTML; use the file link (`/resolve/`).
pub fn hf_resolve_url(url: &str) -> String {
    if url.starts_with("https://huggingface.co/") && url.contains("/blob/") {
        url.replacen("/blob/", "/resolve/", 1)
    } else {
        url.to_string()
    }
}

pub fn file_entry(id: &str, name: &str, bytes: u64) -> ModelFile {
    ModelFile {
        file: format!("custom/{id}/{name}"),
        url: None,
        sha256: None,
        bytes,
    }
}

pub fn save(vision_dir: &Path, m: &CustomModel) -> Result<(), String> {
    let id = match m {
        CustomModel::Detect(d) => &d.id,
        CustomModel::Ocr(o) => &o.id,
    };
    let dir = custom_dir(vision_dir).join(id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let raw = serde_json::to_string_pretty(m).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("model.json"), raw).map_err(|e| e.to_string())
}

/// Delete an imported model's folder. Returns false when `id` is not a custom model.
pub fn delete(vision_dir: &Path, id: &str) -> Result<bool, String> {
    if !id.starts_with("custom-") || !valid_upload_id(id) {
        return Ok(false);
    }
    let dir = custom_dir(vision_dir).join(id);
    if !dir.join("model.json").is_file() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&dir).map_err(|e| format!("cannot delete {}: {e}", dir.display()))?;
    Ok(true)
}

pub fn detect_model(
    id: &str,
    req: &ImportRequest,
    file: ModelFile,
    spec: (DetectFormat, u32, Preprocess, Vec<String>),
) -> DetectModel {
    let (format, input, preprocess, labels) = spec;
    DetectModel {
        id: id.to_string(),
        name: req.name.trim().to_string(),
        license: req.license.clone().unwrap_or_default(),
        onnx: file,
        input,
        format,
        preprocess,
        labels,
        fit: Fit::Any,
        custom: true,
    }
}

/// Labels from `labels` or `labels_text`.
pub fn requested_labels(req: &ImportRequest) -> Option<Vec<String>> {
    if let Some(l) = req.detect.labels.clone().filter(|l| !l.is_empty()) {
        return Some(l);
    }
    let t = req.labels_text.as_deref()?.trim();
    if t.is_empty() {
        return None;
    }
    Some(t.lines().map(|l| l.trim().to_string()).collect())
}

/// The built-in text detector used by imported recognizers without their own.
pub fn default_text_det() -> ModelFile {
    catalog::builtin_ocr_models().remove(0).det
}

/// Import a model: bring its files into `custom/<id>/`, check them with ONNX Runtime and save
/// the description. On failure nothing is left behind.
pub async fn import(cfg: &VisionConfig, req: ImportRequest) -> Result<CustomModel, String> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("give the model a name (at most 80 characters)".into());
    }
    if !req.model.is_set() {
        return Err("choose a model file or give its URL".into());
    }
    let vdir = catalog::vision_dir(cfg);
    let id = new_id(name);
    let dir = custom_dir(&vdir).join(&id);
    let r = import_into(cfg, &vdir, &id, &dir, &req).await;
    if r.is_err() {
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
    r
}

async fn import_into(
    cfg: &VisionConfig,
    vdir: &Path,
    id: &str,
    dir: &Path,
    req: &ImportRequest,
) -> Result<CustomModel, String> {
    match req.kind.as_str() {
        "detect" => {
            let bytes =
                materialize(vdir, &req.model, &dir.join("model.onnx"), name_of(req)).await?;
            let sig = super::engine::inspect(cfg, &dir.join("model.onnx")).await?;
            let mut opts = req.detect.clone();
            opts.labels = requested_labels(req);
            let spec = detect_spec(&sig, &opts)?;
            let m = CustomModel::Detect(detect_model(
                id,
                req,
                file_entry(id, "model.onnx", bytes),
                spec,
            ));
            save(vdir, &m)?;
            Ok(m)
        }
        "ocr" => {
            let rec_bytes =
                materialize(vdir, &req.model, &dir.join("rec.onnx"), name_of(req)).await?;
            let dict_text = match (&req.dict_text, &req.dict) {
                (Some(t), _) if !t.trim().is_empty() => t.clone(),
                (_, Some(src)) if src.is_set() => {
                    materialize(
                        vdir,
                        src,
                        &dir.join("dict.download"),
                        "character dictionary",
                    )
                    .await?;
                    let t = tokio::fs::read_to_string(dir.join("dict.download"))
                        .await
                        .map_err(|_| {
                            "the character dictionary must be a UTF-8 text or YAML file".to_string()
                        })?;
                    let _ = tokio::fs::remove_file(dir.join("dict.download")).await;
                    t
                }
                _ => return Err(
                    "an OCR recognizer needs its character dictionary (inference.yml or a list)"
                        .into(),
                ),
            };
            let dict = parse_dict_any(&dict_text)?;
            let dict_name = if dict_text.contains("character_dict") {
                "dict.yml"
            } else {
                "dict.txt"
            };
            tokio::fs::write(dir.join(dict_name), &dict_text)
                .await
                .map_err(|e| e.to_string())?;
            let rec_sig = super::engine::inspect(cfg, &dir.join("rec.onnx")).await?;
            // The plain-list format adds a space entry; PaddleOCR models are trained with it.
            check_rec(&rec_sig, dict.len()).or_else(|e| {
                if dict_name == "dict.txt" {
                    check_rec(&rec_sig, dict.len() - 1).map_err(|_| e)
                } else {
                    Err(e)
                }
            })?;
            let det = match &req.det {
                Some(src) if src.is_set() => {
                    let n = materialize(vdir, src, &dir.join("det.onnx"), "text detector").await?;
                    check_text_det(&super::engine::inspect(cfg, &dir.join("det.onnx")).await?)?;
                    file_entry(id, "det.onnx", n)
                }
                _ => default_text_det(),
            };
            let m = CustomModel::Ocr(OcrModel {
                id: id.to_string(),
                name: req.name.trim().to_string(),
                license: req.license.clone().unwrap_or_default(),
                languages: req.languages.clone().unwrap_or_default(),
                det,
                rec: file_entry(id, "rec.onnx", rec_bytes),
                dict: file_entry(id, dict_name, dict_text.len() as u64),
                fit: Fit::Any,
                custom: true,
            });
            save(vdir, &m)?;
            Ok(m)
        }
        other => Err(format!("unknown model kind '{other}' (detect or ocr)")),
    }
}

fn name_of(req: &ImportRequest) -> &str {
    req.name.trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sig(inputs: &[(&str, &[i64])], outputs: &[(&str, &[i64])]) -> Signature {
        Signature {
            inputs: inputs
                .iter()
                .map(|(n, s)| (n.to_string(), s.to_vec()))
                .collect(),
            outputs: outputs
                .iter()
                .map(|(n, s)| (n.to_string(), s.to_vec()))
                .collect(),
            metadata: HashMap::new(),
        }
    }

    #[test]
    fn parses_ultralytics_names() {
        let v = parse_names("{0: 'person', 1: 'traffic, light', 2: \"dog\", 3: cat}");
        assert_eq!(v, vec!["person", "traffic, light", "dog", "cat"]);
        assert_eq!(parse_imgsz("[640, 640]"), Some(640));
    }

    #[test]
    fn recognizes_detr_exports() {
        // Hugging Face D-FINE export.
        let s = sig(
            &[("pixel_values", &[-1, 3, 640, 640])],
            &[("logits", &[-1, 300, 80]), ("pred_boxes", &[-1, 300, 4])],
        );
        let (f, input, pre, labels) = detect_spec(&s, &DetectOptions::default()).unwrap();
        assert_eq!((f, input, pre), (DetectFormat::Detr, 640, Preprocess::Unit));
        assert_eq!(labels[0], "person");
        // RF-DETR's own export: `dets` + `labels`, ImageNet input, 91 classes.
        let s = sig(
            &[("input", &[1, 3, 384, 384])],
            &[("dets", &[1, 300, 4]), ("labels", &[1, 300, 91])],
        );
        let (f, input, pre, labels) = detect_spec(&s, &DetectOptions::default()).unwrap();
        assert_eq!(
            (f, input, pre, labels.len()),
            (DetectFormat::Detr, 384, Preprocess::Imagenet, 91)
        );
        // Custom-trained 3-class DETR with names.
        let s = sig(
            &[("input", &[1, 3, 512, 512])],
            &[("dets", &[1, 300, 4]), ("labels", &[1, 300, 4])],
        );
        let opts = DetectOptions {
            labels: Some(vec!["".into(), "a".into(), "b".into(), "c".into()]),
            ..Default::default()
        };
        assert_eq!(detect_spec(&s, &opts).unwrap().3.len(), 4);
        let too_many = DetectOptions {
            labels: Some(vec!["x".into(); 5]),
            ..Default::default()
        };
        assert!(detect_spec(&s, &too_many).is_err());
    }

    #[test]
    fn recognizes_yolo_exports() {
        let mut s = sig(
            &[("images", &[1, 3, 640, 640])],
            &[("output0", &[1, 6, 8400])],
        );
        s.metadata
            .insert("names".into(), "{0: 'helmet', 1: 'vest'}".into());
        s.metadata.insert("imgsz".into(), "[640, 640]".into());
        let (f, input, pre, labels) = detect_spec(&s, &DetectOptions::default()).unwrap();
        assert_eq!((f, input, pre), (DetectFormat::Yolo, 640, Preprocess::Unit));
        assert_eq!(labels, vec!["helmet", "vest"]);
        // Dynamic input: size from the user or 640; 84 rows = COCO.
        let s = sig(&[("images", &[1, 3, -1, -1])], &[("output0", &[1, 84, -1])]);
        let (_, input, _, labels) = detect_spec(
            &s,
            &DetectOptions {
                input: Some(320),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!((input, labels.len()), (320, 80));
        // A fixed input that disagrees with the override is refused.
        let s = sig(
            &[("images", &[1, 3, 640, 640])],
            &[("output0", &[1, 84, 8400])],
        );
        let wrong = DetectOptions {
            input: Some(320),
            ..Default::default()
        };
        assert!(detect_spec(&s, &wrong).is_err());
    }

    #[test]
    fn refuses_non_detectors() {
        let s = sig(&[("x", &[1, 3, 224, 224])], &[("probs", &[1, 1000])]);
        assert!(detect_spec(&s, &DetectOptions::default()).is_err());
        let s = sig(&[("ids", &[1, 128])], &[("out", &[1, 128, 4])]);
        assert!(detect_spec(&s, &DetectOptions::default()).is_err());
    }

    #[test]
    fn checks_ocr_parts() {
        let rec = sig(&[("x", &[-1, 3, 48, -1])], &[("y", &[-1, -1, 438])]);
        assert!(check_rec(&rec, 437).is_ok());
        assert!(check_rec(&rec, 100).unwrap_err().contains("437"));
        let det = sig(&[("x", &[-1, 3, -1, -1])], &[("y", &[-1, 1, -1, -1])]);
        assert!(check_text_det(&det).is_ok());
        assert_eq!(
            parse_dict_any("a\nb\r\nc\n").unwrap(),
            vec!["a", "b", "c", " "]
        );
    }

    #[test]
    fn ids_urls_and_storage() {
        let id = new_id("My Helmets v2!");
        assert!(id.starts_with("custom-my-helmets-v2-"), "{id}");
        assert!(valid_upload_id(&id));
        assert!(upload_path(Path::new("/x"), "../etc").is_err());
        assert_eq!(
            hf_resolve_url("https://huggingface.co/a/b/blob/main/model.onnx"),
            "https://huggingface.co/a/b/resolve/main/model.onnx"
        );

        let dir = std::env::temp_dir().join(format!("mtrxai-custom-{}", uuid::Uuid::new_v4()));
        let req: ImportRequest = serde_json::from_value(serde_json::json!({
            "kind": "detect", "name": "Helmets", "model": {"upload_id": "x"}, "labels_text": "helmet\nvest"
        }))
        .unwrap();
        assert_eq!(requested_labels(&req).unwrap(), vec!["helmet", "vest"]);
        let m = detect_model(
            &id,
            &req,
            file_entry(&id, "model.onnx", 10),
            (
                DetectFormat::Yolo,
                640,
                Preprocess::Unit,
                vec!["helmet".into()],
            ),
        );
        save(&dir, &CustomModel::Detect(m)).unwrap();
        let listed = catalog::detect_models(&dir);
        let got = listed.iter().find(|m| m.id == id).unwrap();
        assert!(got.custom && got.onnx.file == format!("custom/{id}/model.onnx"));
        assert!(catalog::detect_model(&dir, &id).is_some());
        assert!(list_ocr(&dir).is_empty());
        assert!(!delete(&dir, "rfdetr-nano-int8").unwrap());
        assert!(delete(&dir, &id).unwrap());
        assert!(catalog::detect_model(&dir, &id).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
