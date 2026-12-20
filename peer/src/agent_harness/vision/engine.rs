//! Built-in ONNX engines (feature `vision-onnx`): ONNX Runtime is loaded at run time
//! (`ort` with `load-dynamic`), from `vision.ort_library`, `ORT_DYLIB_PATH` or a pinned
//! Microsoft release downloaded into the vision folder. Models are downloaded on first use and
//! SHA-256 checked. Inference runs on blocking threads; one session per model, serialized.

use super::catalog::{self, DetectModel, ModelFile, OcrModel};
use super::{detect, img, ocr};
use crate::agent_harness::config::VisionConfig;
use futures_util::StreamExt;
use image::RgbImage;
use mtrxai_protocol::vision::{DetectResponse, OcrLine, OcrResponse};
use once_cell::sync::Lazy;
use ort::session::Session;
use ort::value::Tensor;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const COMPILED: bool = true;

struct DetectEngine {
    session: Mutex<Session>,
    input: u32,
}

struct OcrEngine {
    det: Mutex<Session>,
    rec: Mutex<Session>,
    dict: Vec<String>,
}

#[derive(Default)]
struct Cache {
    runtime: Option<PathBuf>,
    env: Option<ort::environment::Environment>,
    detect: HashMap<String, Arc<DetectEngine>>,
    ocr: HashMap<String, Arc<OcrEngine>>,
}

/// Serializes downloads and engine creation; inference itself only locks its own session.
static CACHE: Lazy<tokio::sync::Mutex<Cache>> = Lazy::new(|| tokio::sync::Mutex::new(Cache::default()));

pub fn vision_dir(cfg: &VisionConfig) -> PathBuf {
    cfg.models_dir
        .as_ref()
        .filter(|d| !d.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::agent_harness::config::data_dir().join("vision"))
}

fn runtime_dir(cfg: &VisionConfig) -> PathBuf {
    vision_dir(cfg).join(format!("onnxruntime-{}", catalog::ORT_VERSION))
}

/// Library path we would load, and whether it is already on disk.
fn runtime_candidate(cfg: &VisionConfig) -> Option<(PathBuf, bool)> {
    if let Some(p) = cfg.ort_library.as_ref().filter(|p| !p.trim().is_empty()) {
        let p = PathBuf::from(p);
        let ok = p.is_file();
        return Some((p, ok));
    }
    if let Ok(p) = std::env::var("ORT_DYLIB_PATH") {
        if !p.trim().is_empty() {
            let p = PathBuf::from(p);
            let ok = p.is_file();
            return Some((p, ok));
        }
    }
    let a = catalog::runtime_archive()?;
    let p = runtime_dir(cfg).join(a.lib_path);
    let ok = p.is_file();
    Some((p, ok))
}

/// Whether this peer can run the built-in engines at all (runtime present or downloadable).
pub fn supported(cfg: &VisionConfig) -> bool {
    match runtime_candidate(cfg) {
        Some((_, true)) => true,
        Some((_, false)) => {
            cfg.auto_download
                && catalog::runtime_archive().is_some()
                && cfg.ort_library.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true)
        }
        None => false,
    }
}

fn model_path(cfg: &VisionConfig, f: &ModelFile) -> PathBuf {
    vision_dir(cfg).join("models").join(f.file)
}

/// Engine status for the UI.
pub async fn status(cfg: &VisionConfig) -> Value {
    let cache = CACHE.lock().await;
    let runtime = runtime_candidate(cfg);
    let det = catalog::detect_model(&cfg.detect_model);
    let ocr = catalog::ocr_model(&cfg.ocr_model);
    let det_ready = det
        .as_ref()
        .map(|m| model_path(cfg, &m.onnx).is_file())
        .unwrap_or(false);
    let ocr_ready = ocr
        .as_ref()
        .map(|m| {
            [&m.det, &m.rec, &m.rec_config]
                .iter()
                .all(|f| model_path(cfg, f).is_file())
        })
        .unwrap_or(false);
    let pending: u64 = det.iter().filter(|_| !det_ready).map(|m| m.onnx.bytes).sum::<u64>()
        + ocr
            .iter()
            .filter(|_| !ocr_ready)
            .map(|m| m.det.bytes + m.rec.bytes + m.rec_config.bytes)
            .sum::<u64>();
    json!({
        "compiled": true,
        "supported": supported(cfg),
        "runtime": {
            "version": catalog::ORT_VERSION,
            "path": runtime.as_ref().map(|(p, _)| p.display().to_string()),
            "present": runtime.as_ref().map(|(_, ok)| *ok).unwrap_or(false),
            "loaded": cache.runtime.is_some(),
        },
        "detect": det.as_ref().map(|m| json!({"id": m.id, "name": m.name, "license": m.license, "downloaded": det_ready, "loaded": cache.detect.contains_key(m.id)})),
        "ocr": ocr.as_ref().map(|m| json!({"id": m.id, "name": m.name, "license": m.license, "downloaded": ocr_ready, "loaded": cache.ocr.contains_key(m.id)})),
        "download_bytes_pending": pending,
        "detect_models": catalog::detect_models().iter().map(|m| json!({"id": m.id, "name": m.name, "bytes": m.onnx.bytes})).collect::<Vec<_>>(),
        "ocr_models": catalog::ocr_models().iter().map(|m| json!({"id": m.id, "name": m.name})).collect::<Vec<_>>(),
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

async fn download_verified(url: &str, sha256: &str, dest: &Path) -> Result<(), String> {
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    tracing::info!(url, dest = %dest.display(), "vision: downloading");
    let mut builder = reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(20));
    for cert in extra_root_certs() {
        builder = builder.add_root_certificate(cert);
    }
    let http = builder.build().map_err(|e| e.to_string())?;
    let res = http
        .get(url)
        .send()
        .await
        .map_err(|e| format!("download failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("download of {url} returned {}", res.status()));
    }
    let tmp = dest.with_extension("part");
    let mut file = tokio::fs::File::create(&tmp).await.map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut stream = res.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("download interrupted: {e}"))?;
        hasher.update(&chunk);
        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
            .await
            .map_err(|e| e.to_string())?;
    }
    tokio::io::AsyncWriteExt::flush(&mut file)
        .await
        .map_err(|e| e.to_string())?;
    drop(file);
    let got = hex::encode(hasher.finalize());
    if !got.eq_ignore_ascii_case(sha256) {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(format!("checksum mismatch for {url} (got {got})"));
    }
    tokio::fs::rename(&tmp, dest).await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn ensure_file(cfg: &VisionConfig, f: &ModelFile) -> Result<PathBuf, String> {
    let p = model_path(cfg, f);
    if p.is_file() {
        return Ok(p);
    }
    if !cfg.auto_download {
        return Err(format!(
            "model file {} is missing and automatic download is off",
            p.display()
        ));
    }
    download_verified(f.url, f.sha256, &p).await?;
    Ok(p)
}

async fn ensure_runtime(cfg: &VisionConfig, cache: &mut Cache) -> Result<(), String> {
    if cache.runtime.is_some() {
        return Ok(());
    }
    let (path, present) =
        runtime_candidate(cfg).ok_or("no prebuilt ONNX Runtime for this platform: set vision.ort_library")?;
    if !present {
        let custom = cfg
            .ort_library
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
            || std::env::var("ORT_DYLIB_PATH")
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
        if custom || !cfg.auto_download {
            return Err(format!("ONNX Runtime library not found at {}", path.display()));
        }
        let a = catalog::runtime_archive().ok_or("no prebuilt ONNX Runtime for this platform")?;
        let dir = runtime_dir(cfg);
        let archive = dir.join(a.url.rsplit('/').next().unwrap_or("onnxruntime.tgz"));
        download_verified(a.url, a.sha256, &archive).await?;
        // `tar` ships with Linux, macOS and Windows 10+ (bsdtar, which also reads .zip).
        let out = tokio::process::Command::new("tar")
            .arg("-xf")
            .arg(&archive)
            .arg("-C")
            .arg(&dir)
            .output()
            .await
            .map_err(|e| format!("cannot run tar to unpack ONNX Runtime: {e}"))?;
        let _ = tokio::fs::remove_file(&archive).await;
        if !out.status.success() || !path.is_file() {
            return Err(format!(
                "unpacking ONNX Runtime failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }
    let p = path.clone();
    let env = tokio::task::spawn_blocking(move || -> Result<_, String> {
        ort::init_from(&p)
            .map_err(|e| e.to_string())?
            .with_name("mtrxai-vision")
            .with_telemetry(false)
            .build()
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("cannot load ONNX Runtime from {}: {e}", path.display()))?;
    cache.env = Some(env);
    cache.runtime = Some(path);
    Ok(())
}

fn build_session(env: &ort::environment::Environment, path: &Path, threads: usize) -> Result<Session, String> {
    let mut b = Session::builder(env).map_err(|e| e.to_string())?;
    if threads > 0 {
        b = b.with_intra_threads(threads).map_err(|e| e.to_string())?;
    }
    b.commit_from_file(path)
        .map_err(|e| format!("cannot load model {}: {e}", path.display()))
}

async fn detect_engine(cfg: &VisionConfig) -> Result<(Arc<DetectEngine>, DetectModel), String> {
    let m = catalog::detect_model(&cfg.detect_model)
        .ok_or_else(|| format!("unknown detection model {}", cfg.detect_model))?;
    let mut cache = CACHE.lock().await;
    if let Some(e) = cache.detect.get(m.id) {
        return Ok((e.clone(), m));
    }
    ensure_runtime(cfg, &mut cache).await?;
    let path = ensure_file(cfg, &m.onnx).await?;
    let threads = cfg.threads;
    let env = cache.env.clone().ok_or("ONNX Runtime is not loaded")?;
    let session = tokio::task::spawn_blocking(move || build_session(&env, &path, threads))
        .await
        .map_err(|e| e.to_string())??;
    let e = Arc::new(DetectEngine {
        session: Mutex::new(session),
        input: m.input,
    });
    cache.detect.insert(m.id.to_string(), e.clone());
    Ok((e, m))
}

async fn ocr_engine(cfg: &VisionConfig) -> Result<(Arc<OcrEngine>, OcrModel), String> {
    let m = catalog::ocr_model(&cfg.ocr_model).ok_or_else(|| format!("unknown OCR model {}", cfg.ocr_model))?;
    let mut cache = CACHE.lock().await;
    if let Some(e) = cache.ocr.get(m.id) {
        return Ok((e.clone(), m));
    }
    ensure_runtime(cfg, &mut cache).await?;
    let det = ensure_file(cfg, &m.det).await?;
    let rec = ensure_file(cfg, &m.rec).await?;
    let yml = ensure_file(cfg, &m.rec_config).await?;
    let dict = ocr::parse_dict(&tokio::fs::read_to_string(&yml).await.map_err(|e| e.to_string())?)?;
    let threads = cfg.threads;
    let env = cache.env.clone().ok_or("ONNX Runtime is not loaded")?;
    let (det, rec) = tokio::task::spawn_blocking(move || -> Result<_, String> {
        Ok((build_session(&env, &det, threads)?, build_session(&env, &rec, threads)?))
    })
    .await
    .map_err(|e| e.to_string())??;
    let e = Arc::new(OcrEngine {
        det: Mutex::new(det),
        rec: Mutex::new(rec),
        dict,
    });
    cache.ocr.insert(m.id.to_string(), e.clone());
    Ok((e, m))
}

/// Download the runtime and the configured models and load them.
pub async fn prepare(cfg: &VisionConfig) -> Result<(), String> {
    detect_engine(cfg).await?;
    ocr_engine(cfg).await?;
    Ok(())
}

fn run_detect(
    e: &DetectEngine,
    image: &RgbImage,
    threshold: f32,
    max: usize,
    only: &[String],
) -> Result<Vec<mtrxai_protocol::vision::Detection>, String> {
    let s = e.input;
    let data = img::to_chw(image, s, s, detect::MEAN, detect::STD, false);
    let input = Tensor::from_array(([1usize, 3, s as usize, s as usize], data)).map_err(|e| e.to_string())?;
    let mut session = e
        .session
        .lock()
        .map_err(|_| "detection engine is poisoned".to_string())?;
    let outputs = session
        .run(ort::inputs!["pixel_values" => input])
        .map_err(|e| format!("detection failed: {e}"))?;
    let (_, boxes) = outputs["pred_boxes"]
        .try_extract_tensor::<f32>()
        .map_err(|e| e.to_string())?;
    let (lshape, logits) = outputs["logits"]
        .try_extract_tensor::<f32>()
        .map_err(|e| e.to_string())?;
    let classes = *lshape.last().unwrap_or(&91) as usize;
    Ok(detect::decode(boxes, logits, classes, threshold, max, only))
}

fn run_ocr(e: &OcrEngine, image: &RgbImage) -> Result<Vec<OcrLine>, String> {
    let (w, h) = ocr::det_input_size(image.width(), image.height());
    let data = img::to_chw(image, w, h, ocr::DET_MEAN, ocr::DET_STD, true);
    let input = Tensor::from_array(([1usize, 3, h as usize, w as usize], data)).map_err(|e| e.to_string())?;
    let boxes = {
        let mut det = e.det.lock().map_err(|_| "OCR engine is poisoned".to_string())?;
        let outputs = det
            .run(ort::inputs![input])
            .map_err(|e| format!("text detection failed: {e}"))?;
        let (shape, prob) = outputs[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let (ph, pw) = (shape[shape.len() - 2] as usize, shape[shape.len() - 1] as usize);
        ocr::find_text_boxes(prob, pw, ph)
    };
    let mut rec = e.rec.lock().map_err(|_| "OCR engine is poisoned".to_string())?;
    let mut lines = Vec::new();
    for b in boxes {
        let Some(crop) = ocr::crop_for_rec(image, &b) else {
            continue;
        };
        let data = img::to_chw(&crop, crop.width(), crop.height(), ocr::REC_MEAN, ocr::REC_STD, true);
        let input = Tensor::from_array(([1usize, 3, crop.height() as usize, crop.width() as usize], data))
            .map_err(|e| e.to_string())?;
        let outputs = rec
            .run(ort::inputs![input])
            .map_err(|e| format!("text recognition failed: {e}"))?;
        let (shape, probs) = outputs[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let classes = *shape.last().unwrap_or(&1) as usize;
        let (text, score) = ocr::ctc_decode(probs, classes, &e.dict);
        if text.is_empty() || score < ocr::MIN_LINE_SCORE {
            continue;
        }
        lines.push(OcrLine {
            text,
            score,
            polygon: vec![[b.x0, b.y0], [b.x1, b.y0], [b.x1, b.y1], [b.x0, b.y1]],
        });
    }
    Ok(lines)
}

pub async fn detect_local(
    cfg: &VisionConfig,
    image: RgbImage,
    threshold: Option<f32>,
    max: Option<usize>,
    only: Vec<String>,
) -> Result<DetectResponse, String> {
    let started = Instant::now();
    let (engine, model) = detect_engine(cfg).await?;
    let threshold = threshold.unwrap_or(cfg.score_threshold).clamp(0.05, 0.99);
    let max = max.unwrap_or(50).clamp(1, 300);
    let (w, h) = image.dimensions();
    let detections = tokio::task::spawn_blocking(move || run_detect(&engine, &image, threshold, max, &only))
        .await
        .map_err(|e| e.to_string())??;
    Ok(DetectResponse {
        detections,
        width: w,
        height: h,
        model: model.id.to_string(),
        source: "local".into(),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

pub async fn ocr_local(cfg: &VisionConfig, image: RgbImage) -> Result<OcrResponse, String> {
    let started = Instant::now();
    let (engine, model) = ocr_engine(cfg).await?;
    let lines = tokio::task::spawn_blocking(move || run_ocr(&engine, &image))
        .await
        .map_err(|e| e.to_string())??;
    let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    Ok(OcrResponse {
        lines,
        text,
        model: model.id.to_string(),
        source: "local".into(),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Real-model checks. They need ONNX Runtime and the models: set `MTRXAI_VISION_TEST_DIR` to a
/// vision folder (same layout as `<data dir>/vision`); with `MTRXAI_VISION_TEST_DOWNLOAD=1` the
/// missing files are downloaded into it first. Skipped otherwise.
#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg() -> Option<VisionConfig> {
        let dir = std::env::var("MTRXAI_VISION_TEST_DIR")
            .ok()
            .filter(|d| !d.trim().is_empty())?;
        let mut cfg = VisionConfig::default();
        cfg.models_dir = Some(dir);
        cfg.auto_download = std::env::var("MTRXAI_VISION_TEST_DOWNLOAD").as_deref() == Ok("1");
        Some(cfg)
    }

    fn sample() -> RgbImage {
        image::load_from_memory(include_bytes!("testdata/ocr_sample.png"))
            .unwrap()
            .to_rgb8()
    }

    #[tokio::test]
    async fn ocr_reads_the_sample() {
        let Some(cfg) = test_cfg() else { return };
        let r = ocr_local(&cfg, sample()).await.unwrap();
        let lines: Vec<&str> = r.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            lines,
            vec![
                "mtrxAI VISION",
                "Peer inference over the device link",
                "Order #4021 - total 12.50 EUR",
                "Hello, world!"
            ]
        );
        for l in &r.lines {
            assert!(l
                .polygon
                .iter()
                .all(|p| (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1])));
        }
    }

    #[tokio::test]
    async fn detection_runs_and_is_normalized() {
        let Some(cfg) = test_cfg() else { return };
        let r = detect_local(&cfg, sample(), Some(0.05), Some(20), vec![])
            .await
            .unwrap();
        assert_eq!((r.width, r.height), (640, 360));
        assert!(r.detections.len() <= 20);
        for d in &r.detections {
            assert!(d.bbox.iter().all(|v| (0.0..=1.0).contains(v)), "{d:?}");
        }
        if let Ok(p) = std::env::var("MTRXAI_VISION_TEST_IMAGE") {
            let img = image::open(p).unwrap().to_rgb8();
            let r = detect_local(&cfg, img, None, None, vec![]).await.unwrap();
            eprintln!("DETECT {:?}", r);
        }
    }
}
