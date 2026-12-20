//! Built-in ONNX engines (feature `vision-onnx`): ONNX Runtime is loaded at run time
//! (`ort` with `load-dynamic`), from `vision.ort_library`, `ORT_DYLIB_PATH` or a pinned
//! Microsoft build downloaded into the vision folder: CPU, CUDA 12 or DirectML, as chosen by
//! [`accel`]. Sessions try the planned GPU provider first and fall back to the CPU.
//!
//! Files are downloaded on first use (SHA-256 checked) in a background task; a request waits a
//! while for it and otherwise reports the progress. Inference runs on blocking threads; one
//! session per model, serialized.

use super::accel::{self, Provider};
use super::catalog::{
    self, DetectFormat, DetectModel, Flavor, ModelFile, OcrModel, Preprocess, RuntimeArchive,
};
use super::custom::Signature;
use super::{detect, fetch, img, ocr};
use crate::agent_harness::config::VisionConfig;
use image::RgbImage;
use mtrxai_protocol::vision::{DetectResponse, OcrLine, OcrResponse};
use once_cell::sync::Lazy;
use ort::ep::ExecutionProvider;
use ort::session::builder::SessionBuilder;
use ort::session::Session;
use ort::value::Tensor;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub use catalog::vision_dir;

pub const COMPILED: bool = true;

/// How long a camera request waits for first-use downloads before reporting progress instead.
const REQUEST_WAIT: Duration = Duration::from_secs(45);

struct DetectEngine {
    session: Mutex<Session>,
    model: DetectModel,
    input_name: String,
    device: String,
}

struct OcrEngine {
    det: Mutex<Session>,
    rec: Mutex<Session>,
    dict: Vec<String>,
    device: String,
}

struct Runtime {
    path: PathBuf,
    flavor: Flavor,
    env: ort::environment::Environment,
}

#[derive(Default)]
struct Cache {
    runtime: Option<Runtime>,
    /// Accelerator settings the cached sessions were built with.
    key: String,
    detect: HashMap<String, Arc<DetectEngine>>,
    ocr: HashMap<String, Arc<OcrEngine>>,
    /// Why a GPU could not be used (shown in the status).
    notes: Vec<String>,
}

/// Serializes engine creation; inference only locks its own session.
static CACHE: Lazy<tokio::sync::Mutex<Cache>> =
    Lazy::new(|| tokio::sync::Mutex::new(Cache::default()));
/// Serializes downloads (runtime, GPU libraries, models).
static DOWNLOADS: Lazy<tokio::sync::Mutex<()>> = Lazy::new(|| tokio::sync::Mutex::new(()));
/// Last background download failure (cleared on success).
static DOWNLOAD_ERROR: Lazy<Mutex<Option<String>>> = Lazy::new(|| Mutex::new(None));

fn cache_key(cfg: &VisionConfig) -> String {
    format!("{}|{}|{}", cfg.accelerator, cfg.gpu_device, cfg.threads)
}

// ------------------------------------------------------------------ runtime files

struct Target {
    flavor: Flavor,
    lib: PathBuf,
    archive: Option<RuntimeArchive>,
}

fn custom_library(cfg: &VisionConfig) -> Option<PathBuf> {
    if let Some(p) = cfg.ort_library.as_ref().filter(|p| !p.trim().is_empty()) {
        return Some(PathBuf::from(p.trim()));
    }
    std::env::var("ORT_DYLIB_PATH")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from)
}

fn target(cfg: &VisionConfig) -> Option<Target> {
    let plan = accel::plan(cfg);
    if let Some(lib) = custom_library(cfg) {
        return Some(Target {
            flavor: Flavor::Custom,
            lib,
            archive: None,
        });
    }
    let archive =
        catalog::runtime_archive(plan.flavor).or_else(|| catalog::runtime_archive(Flavor::Cpu))?;
    let lib = vision_dir(cfg).join(archive.dir_name()).join(archive.lib);
    Some(Target {
        flavor: archive.flavor,
        lib,
        archive: Some(archive),
    })
}

/// Whether this peer can run the built-in engines at all (runtime present or downloadable).
pub fn supported(cfg: &VisionConfig) -> bool {
    match target(cfg) {
        Some(t) if t.lib.is_file() => true,
        Some(t) => cfg.auto_download && t.archive.is_some(),
        None => false,
    }
}

fn cuda_dir(cfg: &VisionConfig) -> PathBuf {
    vision_dir(cfg).join("cuda12")
}

/// Whether the system already has the CUDA 12 / cuDNN 9 libraries (checked once, by loading
/// them by name the way ONNX Runtime will).
fn cuda_on_system() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let names: &[&str] = if cfg!(windows) {
            &["cudart64_12.dll", "cublas64_12.dll", "cudnn64_9.dll"]
        } else {
            &["libcudart.so.12", "libcublas.so.12", "libcudnn.so.9"]
        };
        names.iter().all(|n| ort::util::preload_dylib(*n).is_ok())
    })
}

fn cuda_downloaded(cfg: &VisionConfig) -> bool {
    let d = cuda_dir(cfg);
    !catalog::cuda_wheels().is_empty() && catalog::CUDA_LIBS.iter().all(|l| d.join(l).is_file())
}

/// Whether the CUDA libraries must be downloaded for this plan.
fn cuda_libs_needed(cfg: &VisionConfig, t: &Target) -> bool {
    t.flavor == Flavor::Cuda
        && !catalog::cuda_wheels().is_empty()
        && !cuda_downloaded(cfg)
        && !cuda_on_system()
}

/// Files that still have to be downloaded: (label, bytes).
fn missing(cfg: &VisionConfig, files: &[ModelFile]) -> Vec<(String, u64)> {
    let mut v = Vec::new();
    if let Some(t) = target(cfg) {
        if !t.lib.is_file() {
            if let Some(a) = &t.archive {
                v.push((
                    format!("ONNX Runtime {} ({})", a.version, a.flavor.as_str()),
                    a.bytes(),
                ));
            }
        }
        if cuda_libs_needed(cfg, &t) {
            for w in catalog::cuda_wheels() {
                v.push((w.name.to_string(), w.bytes));
            }
        }
    }
    let dir = vision_dir(cfg);
    for f in files {
        if !f.path(&dir).is_file() && !v.iter().any(|(l, _)| l == &f.file) {
            v.push((f.file.clone(), f.bytes));
        }
    }
    v
}

async fn download_all(cfg: &VisionConfig, files: &[ModelFile]) -> Result<(), String> {
    let _g = DOWNLOADS.lock().await;
    let t = target(cfg)
        .ok_or("no prebuilt ONNX Runtime for this platform: set its path in the camera settings")?;
    if !t.lib.is_file() {
        let Some(a) = &t.archive else {
            return Err(format!(
                "ONNX Runtime library not found at {}",
                t.lib.display()
            ));
        };
        let dir = vision_dir(cfg).join(a.dir_name());
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let n = a.downloads.len();
        for (i, d) in a.downloads.iter().enumerate() {
            let label = format!(
                "ONNX Runtime {} {} ({}/{n})",
                a.version,
                a.flavor.as_str(),
                i + 1
            );
            fetch::fetch_archive(d, &dir, &label).await?;
        }
        if !t.lib.is_file() {
            return Err(format!(
                "unpacking ONNX Runtime did not produce {}",
                t.lib.display()
            ));
        }
    }
    if cuda_libs_needed(cfg, &t) {
        let dir = cuda_dir(cfg);
        let wheels = catalog::cuda_wheels();
        for (i, w) in wheels.iter().enumerate() {
            let wheel = dir.join(format!("wheel-{i}.whl"));
            let label = format!("{} ({}/{})", w.name, i + 1, wheels.len());
            fetch::download(w.url, Some(w.sha256), &wheel, &label, None).await?;
            fetch::set_status(&format!("Unpacking {label}"));
            let (wh, d) = (wheel.clone(), dir.clone());
            let r = tokio::task::spawn_blocking(move || fetch::unzip_wheel_libs(&wh, &d))
                .await
                .map_err(|e| e.to_string());
            fetch::clear_status();
            let _ = tokio::fs::remove_file(&wheel).await;
            r??;
        }
    }
    let dir = vision_dir(cfg);
    for f in files {
        let p = f.path(&dir);
        if p.is_file() {
            continue;
        }
        let url = f
            .url
            .as_deref()
            .ok_or_else(|| format!("model file {} is missing", p.display()))?;
        fetch::download(url, f.sha256.as_deref(), &p, &f.file, None).await?;
    }
    Ok(())
}

/// Make sure the runtime and `files` are on disk. With `wait`, give up waiting after that long
/// (the download continues in the background) and report progress.
async fn ensure_files(
    cfg: &VisionConfig,
    files: &[ModelFile],
    wait: Option<Duration>,
) -> Result<(), String> {
    let need = missing(cfg, files);
    if need.is_empty() {
        return Ok(());
    }
    if !cfg.auto_download {
        let list = need
            .iter()
            .map(|(l, _)| l.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "vision files are missing and automatic download is off: {list}"
        ));
    }
    let (c, f) = (cfg.clone(), files.to_vec());
    let task = tokio::spawn(async move {
        let r = download_all(&c, &f).await;
        if let Ok(mut e) = DOWNLOAD_ERROR.lock() {
            *e = r.as_ref().err().cloned();
        }
        r
    });
    let joined = match wait {
        None => task.await,
        Some(d) => match tokio::time::timeout(d, task).await {
            Ok(j) => j,
            Err(_) => {
                let what = fetch::progress_text().unwrap_or_else(|| "vision engines".into());
                return Err(format!(
                    "the vision engines are still downloading ({what}); try again in a minute"
                ));
            }
        },
    };
    joined.map_err(|e| e.to_string())?
}

/// Load ONNX Runtime once per process (a different flavor needs a restart).
async fn ensure_runtime(cfg: &VisionConfig, cache: &mut Cache) -> Result<(), String> {
    if cache.runtime.is_some() {
        return Ok(());
    }
    let t = target(cfg)
        .ok_or("no prebuilt ONNX Runtime for this platform: set its path in the camera settings")?;
    if !t.lib.is_file() {
        return Err(format!(
            "ONNX Runtime library not found at {}",
            t.lib.display()
        ));
    }
    let mut notes = Vec::new();
    if t.flavor == Flavor::Cuda {
        if let Some(n) = preload_cuda(cfg) {
            notes.push(n);
        }
    }
    let lib_dir = t.lib.parent().map(Path::to_path_buf).unwrap_or_default();
    for name in t.archive.as_ref().map(|a| a.preload).unwrap_or(&[]) {
        if let Err(e) = ort::util::preload_dylib(lib_dir.join(name)) {
            notes.push(format!("cannot load {name}: {e}"));
        }
    }
    let p = t.lib.clone();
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
    .map_err(|e| format!("cannot load ONNX Runtime from {}: {e}", t.lib.display()))?;
    tracing::info!(path = %t.lib.display(), flavor = t.flavor.as_str(), "vision: ONNX Runtime loaded");
    cache.notes = notes;
    cache.runtime = Some(Runtime {
        path: t.lib,
        flavor: t.flavor,
        env,
    });
    Ok(())
}

/// Load the CUDA libraries before the CUDA provider looks for them: the system's, else the
/// downloaded ones. Returns a note when neither is available.
fn preload_cuda(cfg: &VisionConfig) -> Option<String> {
    if cuda_on_system() {
        return None;
    }
    let dir = cuda_dir(cfg);
    if !dir.is_dir() {
        return Some(if cfg!(windows) {
            "CUDA 12 and cuDNN 9 are not installed; install them from NVIDIA or choose DirectML"
                .into()
        } else {
            "CUDA 12 / cuDNN 9 libraries not found".into()
        });
    }
    for lib in catalog::CUDA_LIBS {
        let p = dir.join(lib);
        if p.is_file() {
            if let Err(e) = ort::util::preload_dylib(&p) {
                return Some(format!("cannot load {lib}: {e}"));
            }
        }
    }
    None
}

// ------------------------------------------------------------------ sessions

fn register(p: Provider, b: &mut SessionBuilder, device: i32, cache_dir: &Path) -> ort::Result<()> {
    use ort::ep;
    match p {
        Provider::Cuda => ep::CUDA::default().with_device_id(device).register(b),
        Provider::DirectMl => ep::DirectML::default().with_device_id(device).register(b),
        Provider::CoreMl => ep::CoreML::default()
            .with_model_format(ep::coreml::ModelFormat::MLProgram)
            .with_model_cache_dir(cache_dir.join("coreml-cache").display())
            .register(b),
        Provider::Rocm => ep::ROCm::default().with_device_id(device).register(b),
        Provider::MiGraphX => ep::MIGraphX::default().with_device_id(device).register(b),
        Provider::OpenVino => ep::OpenVINO::default().with_device_type("GPU").register(b),
    }
}

fn base_builder(
    env: &ort::environment::Environment,
    threads: usize,
) -> Result<SessionBuilder, String> {
    let mut b = Session::builder(env).map_err(|e| e.to_string())?;
    if threads > 0 {
        b = b.with_intra_threads(threads).map_err(|e| e.to_string())?;
    }
    Ok(b)
}

/// Build a session on the first planned GPU provider that works, else on the CPU. Returns the
/// session, the device label and why GPUs were skipped.
fn build_session(
    env: &ort::environment::Environment,
    path: &Path,
    cfg: &VisionConfig,
    providers: &[Provider],
) -> Result<(Session, String, Vec<String>), String> {
    let mut notes = Vec::new();
    let device = cfg.gpu_device.min(64) as i32;
    let dir = vision_dir(cfg);
    for &p in providers {
        let attempt = (|| -> Result<Session, String> {
            let mut b = base_builder(env, cfg.threads)?;
            if p == Provider::DirectMl {
                // DirectML does not support memory patterns or parallel execution.
                b = b
                    .with_memory_pattern(false)
                    .and_then(|b| b.with_parallel_execution(false))
                    .map_err(|e| e.to_string())?;
            }
            register(p, &mut b, device, &dir).map_err(|e| e.to_string())?;
            b.commit_from_file(path).map_err(|e| e.to_string())
        })();
        match attempt {
            Ok(s) => return Ok((s, p.label().to_string(), notes)),
            Err(e) => {
                tracing::warn!(
                    provider = p.label(),
                    "vision: GPU provider unavailable, trying next: {e}"
                );
                notes.push(format!("{}: {}", p.label(), explain(&e)));
            }
        }
    }
    let s = base_builder(env, cfg.threads)?
        .commit_from_file(path)
        .map_err(|e| format!("cannot load model {}: {e}", path.display()))?;
    Ok((s, "CPU".to_string(), notes))
}

/// Short reason for the UI from an ONNX Runtime provider error.
fn explain(e: &str) -> String {
    let l = e.to_lowercase();
    if l.contains("libcuda.so")
        || l.contains("nvcuda.dll")
        || l.contains("no cuda-capable device")
        || l.contains("cudaerrornodevice")
    {
        return "no NVIDIA GPU or driver found".into();
    }
    if l.contains("dxgi") || l.contains("d3d12") || l.contains("0x887a0004") {
        return "no DirectX 12 GPU found".into();
    }
    if l.contains("failed to load library") || l.contains("cannot open shared object") {
        let tail: String = e
            .chars()
            .rev()
            .take(200)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return format!("its libraries could not be loaded (…{})", tail.trim());
    }
    first_line(e)
}

fn first_line(s: &str) -> String {
    let l = s.lines().next().unwrap_or(s);
    l.chars().take(240).collect()
}

fn add_notes(cache: &mut Cache, notes: Vec<String>) {
    for n in notes {
        if !cache.notes.contains(&n) {
            cache.notes.push(n);
        }
    }
}

/// Drop cached sessions built with other accelerator settings.
fn check_key(cfg: &VisionConfig, cache: &mut Cache) {
    let k = cache_key(cfg);
    if cache.key != k {
        cache.detect.clear();
        cache.ocr.clear();
        cache.key = k;
        let keep_runtime_notes: Vec<String> = cache
            .notes
            .iter()
            .filter(|n| n.contains("CUDA 12") || n.starts_with("cannot load"))
            .cloned()
            .collect();
        cache.notes = keep_runtime_notes;
    }
}

async fn detect_engine(
    cfg: &VisionConfig,
    wait: Option<Duration>,
) -> Result<Arc<DetectEngine>, String> {
    let dir = vision_dir(cfg);
    let m = catalog::detect_model(&dir, &cfg.detect_model)
        .ok_or_else(|| format!("unknown detection model {}", cfg.detect_model))?;
    {
        let mut cache = CACHE.lock().await;
        check_key(cfg, &mut cache);
        if let Some(e) = cache.detect.get(&m.id) {
            return Ok(e.clone());
        }
    }
    ensure_files(cfg, &[m.onnx.clone()], wait).await?;
    let mut cache = CACHE.lock().await;
    check_key(cfg, &mut cache);
    if let Some(e) = cache.detect.get(&m.id) {
        return Ok(e.clone());
    }
    ensure_runtime(cfg, &mut cache).await?;
    let env = cache
        .runtime
        .as_ref()
        .map(|r| r.env.clone())
        .ok_or("ONNX Runtime is not loaded")?;
    let providers = accel::plan(cfg).providers;
    let (path, c) = (m.onnx.path(&dir), cfg.clone());
    let (session, device, notes) =
        tokio::task::spawn_blocking(move || build_session(&env, &path, &c, &providers))
            .await
            .map_err(|e| e.to_string())??;
    add_notes(&mut cache, notes);
    let input_name = session
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "pixel_values".into());
    tracing::info!(model = %m.id, device = %device, "vision: detection model loaded");
    let e = Arc::new(DetectEngine {
        session: Mutex::new(session),
        model: m.clone(),
        input_name,
        device,
    });
    cache.detect.insert(m.id.clone(), e.clone());
    Ok(e)
}

async fn ocr_engine(
    cfg: &VisionConfig,
    wait: Option<Duration>,
) -> Result<(Arc<OcrEngine>, OcrModel), String> {
    let dir = vision_dir(cfg);
    let m = catalog::ocr_model(&dir, &cfg.ocr_model)
        .ok_or_else(|| format!("unknown OCR model {}", cfg.ocr_model))?;
    {
        let mut cache = CACHE.lock().await;
        check_key(cfg, &mut cache);
        if let Some(e) = cache.ocr.get(&m.id) {
            return Ok((e.clone(), m));
        }
    }
    ensure_files(cfg, &[m.det.clone(), m.rec.clone(), m.dict.clone()], wait).await?;
    let mut cache = CACHE.lock().await;
    check_key(cfg, &mut cache);
    if let Some(e) = cache.ocr.get(&m.id) {
        return Ok((e.clone(), m));
    }
    ensure_runtime(cfg, &mut cache).await?;
    let raw = tokio::fs::read_to_string(m.dict.path(&dir))
        .await
        .map_err(|e| e.to_string())?;
    let dict = super::custom::parse_dict_any(&raw)?;
    let env = cache
        .runtime
        .as_ref()
        .map(|r| r.env.clone())
        .ok_or("ONNX Runtime is not loaded")?;
    let providers = accel::plan(cfg).providers;
    let (det, rec, c) = (m.det.path(&dir), m.rec.path(&dir), cfg.clone());
    let ((det, device, n1), (rec, _, n2)) =
        tokio::task::spawn_blocking(move || -> Result<_, String> {
            Ok((
                build_session(&env, &det, &c, &providers)?,
                build_session(&env, &rec, &c, &providers)?,
            ))
        })
        .await
        .map_err(|e| e.to_string())??;
    add_notes(&mut cache, n1);
    add_notes(&mut cache, n2);
    tracing::info!(model = %m.id, device = %device, "vision: OCR model loaded");
    let e = Arc::new(OcrEngine {
        det: Mutex::new(det),
        rec: Mutex::new(rec),
        dict,
        device,
    });
    cache.ocr.insert(m.id.clone(), e.clone());
    Ok((e, m))
}

/// Download the runtime and the configured models and load them.
pub async fn prepare(cfg: &VisionConfig) -> Result<(), String> {
    detect_engine(cfg, None).await?;
    ocr_engine(cfg, None).await?;
    Ok(())
}

/// Forget cached sessions of a model (after its files were deleted).
pub async fn forget(id: &str) {
    let mut cache = CACHE.lock().await;
    cache.detect.remove(id);
    cache.ocr.remove(id);
}

/// Read a model's inputs, outputs and metadata (for imports). Loads the runtime if needed.
pub async fn inspect(cfg: &VisionConfig, path: &Path) -> Result<Signature, String> {
    ensure_files(cfg, &[], None).await?;
    let mut cache = CACHE.lock().await;
    ensure_runtime(cfg, &mut cache).await?;
    let env = cache
        .runtime
        .as_ref()
        .map(|r| r.env.clone())
        .ok_or("ONNX Runtime is not loaded")?;
    drop(cache);
    let p = path.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<Signature, String> {
        let s = Session::builder(&env)
            .map_err(|e| e.to_string())?
            .commit_from_file(&p)
            .map_err(|e| format!("not a valid ONNX model: {}", first_line(&e.to_string())))?;
        let shape = |o: &ort::value::Outlet| {
            o.dtype()
                .tensor_shape()
                .map(|s| s.to_vec())
                .unwrap_or_default()
        };
        let mut sig = Signature {
            inputs: s
                .inputs()
                .iter()
                .map(|o| (o.name().to_string(), shape(o)))
                .collect(),
            outputs: s
                .outputs()
                .iter()
                .map(|o| (o.name().to_string(), shape(o)))
                .collect(),
            ..Default::default()
        };
        if let Ok(meta) = s.metadata() {
            for k in meta.custom_keys().unwrap_or_default() {
                if let Some(v) = meta.custom(&k) {
                    sig.metadata.insert(k, v);
                }
            }
        }
        Ok(sig)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ------------------------------------------------------------------ status

fn file_json(dir: &Path, files: &[&ModelFile]) -> (bool, u64) {
    let ready = files.iter().all(|f| f.path(dir).is_file());
    // Shared files (the OCR text detector) count once.
    let mut seen: Vec<&str> = Vec::new();
    let mut bytes = 0;
    for f in files {
        if !seen.contains(&f.file.as_str()) {
            seen.push(&f.file);
            bytes += f.bytes;
        }
    }
    (ready, bytes)
}

/// Engine status for the UI.
pub async fn status(cfg: &VisionConfig) -> Value {
    let dir = vision_dir(cfg);
    let cache = CACHE.lock().await;
    let plan = accel::plan(cfg);
    let t = target(cfg);
    let det = catalog::detect_model(&dir, &cfg.detect_model);
    let ocr = catalog::ocr_model(&dir, &cfg.ocr_model);
    let mut needed: Vec<ModelFile> = Vec::new();
    if let Some(m) = &det {
        needed.push(m.onnx.clone());
    }
    if let Some(m) = &ocr {
        needed.extend([m.det.clone(), m.rec.clone(), m.dict.clone()]);
    }
    let pending = missing(cfg, &needed);
    let loaded = cache.runtime.as_ref();
    let restart = match (loaded, &t) {
        (Some(r), Some(t)) => {
            r.flavor != t.flavor || (t.flavor == Flavor::Custom && r.path != t.lib)
        }
        _ => false,
    };
    let device = |id: &str, ocr: bool| -> Option<String> {
        if ocr {
            cache.ocr.get(id).map(|e| e.device.clone())
        } else {
            cache.detect.get(id).map(|e| e.device.clone())
        }
    };
    let detect_models: Vec<Value> = catalog::detect_models(&dir)
        .iter()
        .map(|m| {
            let (downloaded, bytes) = file_json(&dir, &m.files());
            json!({"id": m.id, "name": m.name, "license": m.license, "bytes": bytes, "downloaded": downloaded,
                "fit": m.fit, "custom": m.custom, "format": m.format, "input": m.input,
                "classes": m.labels.iter().filter(|l| !l.is_empty()).count()})
        })
        .collect();
    let ocr_models: Vec<Value> = catalog::ocr_models(&dir)
        .iter()
        .map(|m| {
            let (downloaded, bytes) = file_json(&dir, &m.files());
            json!({"id": m.id, "name": m.name, "license": m.license, "languages": m.languages, "bytes": bytes,
                "downloaded": downloaded, "fit": m.fit, "custom": m.custom})
        })
        .collect();
    let gpus = accel::detect_gpus();
    json!({
        "compiled": true,
        "supported": supported(cfg),
        "runtime": {
            "version": t.as_ref().and_then(|t| t.archive.as_ref()).map(|a| a.version).unwrap_or(catalog::ORT_VERSION),
            "flavor": t.as_ref().map(|t| t.flavor.as_str()),
            "path": t.as_ref().map(|t| t.lib.display().to_string()),
            "present": t.as_ref().map(|t| t.lib.is_file()).unwrap_or(false),
            "loaded": loaded.is_some(),
            "loaded_flavor": loaded.map(|r| r.flavor.as_str()),
            "loaded_path": loaded.map(|r| r.path.display().to_string()),
        },
        "accelerator": {
            "choice": cfg.accelerator,
            "choices": accel::CHOICES,
            "flavor": plan.flavor.as_str(),
            "providers": plan.providers.iter().map(|p| p.label()).collect::<Vec<_>>(),
            "note": plan.note,
            "gpus": gpus,
            "restart_required": restart,
            "notes": cache.notes,
        },
        "detect": det.as_ref().map(|m| json!({"id": m.id, "name": m.name, "license": m.license,
            "downloaded": file_json(&dir, &m.files()).0, "loaded": cache.detect.contains_key(&m.id), "device": device(&m.id, false)})),
        "ocr": ocr.as_ref().map(|m| json!({"id": m.id, "name": m.name, "license": m.license,
            "downloaded": file_json(&dir, &m.files()).0, "loaded": cache.ocr.contains_key(&m.id), "device": device(&m.id, true)})),
        "download_bytes_pending": pending.iter().map(|(_, b)| b).sum::<u64>(),
        "downloads_pending": pending.iter().map(|(l, b)| json!({"what": l, "bytes": b})).collect::<Vec<_>>(),
        "progress": fetch::progress(),
        "download_error": DOWNLOAD_ERROR.lock().ok().and_then(|e| e.clone()),
        "detect_models": detect_models,
        "ocr_models": ocr_models,
    })
}

// ------------------------------------------------------------------ inference

fn run_detect(
    e: &DetectEngine,
    image: &RgbImage,
    threshold: f32,
    max: usize,
    only: &[String],
) -> Result<Vec<mtrxai_protocol::vision::Detection>, String> {
    let m = &e.model;
    let s = m.input;
    let (w, h) = image.dimensions();
    let (data, lb) = match m.format {
        DetectFormat::Yolo => {
            let (data, scale, pad_x, pad_y) = img::letterbox_chw(image, s);
            (
                data,
                Some(detect::Letterbox {
                    size: s,
                    scale,
                    pad_x,
                    pad_y,
                    width: w,
                    height: h,
                }),
            )
        }
        DetectFormat::Detr => {
            let (mean, std) = match m.preprocess {
                Preprocess::Imagenet => (detect::MEAN, detect::STD),
                Preprocess::Unit => ([0.0; 3], [1.0; 3]),
            };
            (img::to_chw(image, s, s, mean, std, false), None)
        }
    };
    let input = Tensor::from_array(([1usize, 3, s as usize, s as usize], data))
        .map_err(|e| e.to_string())?;
    let mut session = e
        .session
        .lock()
        .map_err(|_| "detection engine is poisoned".to_string())?;
    let outputs = session
        .run(ort::inputs![e.input_name.as_str() => input])
        .map_err(|e| format!("detection failed: {e}"))?;
    let f = detect::Filter {
        threshold,
        max,
        only,
    };
    // Collect the float outputs with their shapes.
    let mut outs: Vec<(String, Vec<i64>, Vec<f32>)> = Vec::new();
    for (name, v) in outputs.iter() {
        if let Ok((shape, data)) = v.try_extract_tensor::<f32>() {
            outs.push((name.to_string(), shape.to_vec(), data.to_vec()));
        }
    }
    match lb {
        Some(lb) => {
            let (_, shape, data) = outs.first().ok_or("the model returned no float output")?;
            Ok(detect::decode_yolo(data, shape, m, &lb, &f))
        }
        None => {
            let three = |o: &&(String, Vec<i64>, Vec<f32>)| o.1.len() == 3;
            let boxes = outs
                .iter()
                .filter(three)
                .find(|o| o.0 == "pred_boxes")
                .or_else(|| outs.iter().filter(three).find(|o| o.1[2] == 4))
                .ok_or("the model has no box output")?;
            let logits = outs
                .iter()
                .filter(three)
                .find(|o| o.0 != boxes.0)
                .ok_or("the model has no class output")?;
            let classes = *logits.1.last().unwrap_or(&1) as usize;
            Ok(detect::decode_detr(&boxes.2, &logits.2, classes, m, &f))
        }
    }
}

fn run_ocr(e: &OcrEngine, image: &RgbImage) -> Result<Vec<OcrLine>, String> {
    let (w, h) = ocr::det_input_size(image.width(), image.height());
    let data = img::to_chw(image, w, h, ocr::DET_MEAN, ocr::DET_STD, true);
    let input = Tensor::from_array(([1usize, 3, h as usize, w as usize], data))
        .map_err(|e| e.to_string())?;
    let boxes = {
        let mut det = e
            .det
            .lock()
            .map_err(|_| "OCR engine is poisoned".to_string())?;
        let outputs = det
            .run(ort::inputs![input])
            .map_err(|e| format!("text detection failed: {e}"))?;
        let (shape, prob) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let (ph, pw) = (
            shape[shape.len() - 2] as usize,
            shape[shape.len() - 1] as usize,
        );
        ocr::find_text_boxes(prob, pw, ph)
    };
    let mut rec = e
        .rec
        .lock()
        .map_err(|_| "OCR engine is poisoned".to_string())?;
    let mut lines = Vec::new();
    for b in boxes {
        let Some(crop) = ocr::crop_for_rec(image, &b) else {
            continue;
        };
        let data = img::to_chw(
            &crop,
            crop.width(),
            crop.height(),
            ocr::REC_MEAN,
            ocr::REC_STD,
            true,
        );
        let input = Tensor::from_array((
            [1usize, 3, crop.height() as usize, crop.width() as usize],
            data,
        ))
        .map_err(|e| e.to_string())?;
        let outputs = rec
            .run(ort::inputs![input])
            .map_err(|e| format!("text recognition failed: {e}"))?;
        let (shape, probs) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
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
    let engine = detect_engine(cfg, Some(REQUEST_WAIT)).await?;
    let threshold = threshold.unwrap_or(cfg.score_threshold).clamp(0.05, 0.99);
    let max = max.unwrap_or(50).clamp(1, 300);
    let (w, h) = image.dimensions();
    let e = engine.clone();
    let detections =
        tokio::task::spawn_blocking(move || run_detect(&e, &image, threshold, max, &only))
            .await
            .map_err(|e| e.to_string())??;
    Ok(DetectResponse {
        detections,
        width: w,
        height: h,
        model: engine.model.id.clone(),
        source: format!("local, {}", engine.device),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

pub async fn ocr_local(cfg: &VisionConfig, image: RgbImage) -> Result<OcrResponse, String> {
    let started = Instant::now();
    let (engine, model) = ocr_engine(cfg, Some(REQUEST_WAIT)).await?;
    let e = engine.clone();
    let lines = tokio::task::spawn_blocking(move || run_ocr(&e, &image))
        .await
        .map_err(|e| e.to_string())??;
    let text = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Ok(OcrResponse {
        lines,
        text,
        model: model.id,
        source: format!("local, {}", engine.device),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Real-model checks. They need ONNX Runtime and the models: set `MTRXAI_VISION_TEST_DIR` to a
/// vision folder (same layout as `<data dir>/vision`); with `MTRXAI_VISION_TEST_DOWNLOAD=1` the
/// missing files are downloaded into it first. `MTRXAI_VISION_TEST_DETECT` / `_OCR` pick other
/// models. Skipped otherwise.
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
        if let Ok(m) = std::env::var("MTRXAI_VISION_TEST_DETECT") {
            cfg.detect_model = m;
        }
        if let Ok(m) = std::env::var("MTRXAI_VISION_TEST_OCR") {
            cfg.ocr_model = m;
        }
        if let Ok(a) = std::env::var("MTRXAI_VISION_TEST_ACCEL") {
            cfg.accelerator = a;
        }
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
        if cfg.auto_download {
            prepare(&cfg).await.unwrap();
        }
        let r = ocr_local(&cfg, sample()).await.unwrap();
        let lines: Vec<&str> = r.lines.iter().map(|l| l.text.as_str()).collect();
        eprintln!("OCR {} {:?} {}", r.model, lines, r.source);
        if cfg.ocr_model == "ppocrv5-mobile-en" {
            assert_eq!(
                lines,
                vec![
                    "mtrxAI VISION",
                    "Peer inference over the device link",
                    "Order #4021 - total 12.50 EUR",
                    "Hello, world!"
                ]
            );
        } else {
            assert!(lines.iter().any(|l| l.contains("4021")), "{lines:?}");
        }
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
        if cfg.auto_download {
            prepare(&cfg).await.unwrap();
        }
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
        eprintln!("STATUS {}", status(&cfg).await["accelerator"]);
    }
}
