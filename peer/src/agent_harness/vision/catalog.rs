//! Model and runtime catalog for the built-in vision engines.
//!
//! Built-in entries have a fixed URL (immutable commit / release) and a SHA-256 checked after
//! download. Custom models imported by the user live in `<vision dir>/custom/<id>/model.json`
//! (see [`super::custom`]) and are listed next to the built-in ones.
//!
//! Every model file path is relative to the vision folder (`models/…` for downloads,
//! `custom/<id>/…` for imports).

use crate::agent_harness::config::VisionConfig;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// ONNX Runtime release loaded at run time (the `ort` crate needs API 22 or newer; 1.22 has a
/// bug with RF-DETR's quantized graph, 1.24 and 1.29 do not).
pub const ORT_VERSION: &str = "1.29.0";
/// Last ONNX Runtime release with a DirectML build (DirectML moved to Windows ML afterwards).
pub const ORT_DIRECTML_VERSION: &str = "1.24.4";

/// Folder for the runtime and models (default `<data dir>/vision`).
pub fn vision_dir(cfg: &VisionConfig) -> PathBuf {
    cfg.models_dir
        .as_ref()
        .filter(|d| !d.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::agent_harness::config::data_dir().join("vision"))
}

// ------------------------------------------------------------------ runtimes

/// Which ONNX Runtime build is downloaded. Only one can be loaded per process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flavor {
    /// CPU build (on macOS it also carries CoreML).
    Cpu,
    /// NVIDIA CUDA 12 build (Linux x64, Windows x64); also runs on the CPU.
    Cuda,
    /// DirectML build for any DirectX 12 GPU (Windows); also runs on the CPU.
    DirectMl,
    /// A library the user pointed to (`vision.ort_library` / `ORT_DYLIB_PATH`).
    Custom,
}

impl Flavor {
    pub fn as_str(self) -> &'static str {
        match self {
            Flavor::Cpu => "cpu",
            Flavor::Cuda => "cuda",
            Flavor::DirectMl => "directml",
            Flavor::Custom => "custom",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Tgz,
    Zip,
}

/// A file to extract from an archive, to `dest` (a name inside the runtime folder).
pub struct Member {
    pub path: &'static str,
    pub dest: &'static str,
}

pub struct Download {
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
    pub kind: ArchiveKind,
    pub members: &'static [Member],
}

pub struct RuntimeArchive {
    pub flavor: Flavor,
    pub version: &'static str,
    /// Archives to download; their members are flattened into the runtime folder.
    pub downloads: Vec<Download>,
    /// File name of the main library in the runtime folder.
    pub lib: &'static str,
    /// Libraries to load before the runtime itself (e.g. `DirectML.dll`), in order.
    pub preload: &'static [&'static str],
}

impl RuntimeArchive {
    pub fn bytes(&self) -> u64 {
        self.downloads.iter().map(|d| d.bytes).sum()
    }

    /// Folder name under the vision folder.
    pub fn dir_name(&self) -> String {
        match self.flavor {
            // Keep the 0.6.0 location so existing installs are reused.
            Flavor::Cpu => format!("onnxruntime-{}", self.version),
            f => format!("onnxruntime-{}-{}", self.version, f.as_str()),
        }
    }
}

/// One-member download (the member keeps its path inside the runtime folder).
macro_rules! one {
    ($url:expr, $sha:expr, $bytes:expr, $kind:expr, $path:expr) => {
        Download {
            url: $url,
            sha256: $sha,
            bytes: $bytes,
            kind: $kind,
            members: &[Member {
                path: $path,
                dest: $path,
            }],
        }
    };
}

/// Prebuilt ONNX Runtime of this flavor for this OS/arch, if Microsoft publishes one (no Intel
/// macOS build since 1.27: set `vision.ort_library` there, or let the phone use another peer).
pub fn runtime_archive(flavor: Flavor) -> Option<RuntimeArchive> {
    runtime_archive_for(flavor, std::env::consts::OS, std::env::consts::ARCH)
}

pub fn runtime_archive_for(flavor: Flavor, os: &str, arch: &str) -> Option<RuntimeArchive> {
    use ArchiveKind::{Tgz, Zip};
    let cpu = |d: Download,
               lib: &'static str|
     -> (
        &'static str,
        Vec<Download>,
        &'static str,
        &'static [&'static str],
    ) { (ORT_VERSION, vec![d], lib, &[]) };
    let (version, downloads, lib, preload): (&'static str, Vec<Download>, &'static str, &'static [&'static str]) = match (flavor, os, arch) {
        (Flavor::Cpu, "linux", "x86_64") => cpu(
            one!(
                "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-linux-x64-1.29.0.tgz",
                "c3fddc4f139a045b0c4902c57410f0694f1c2fdf9b6939fbe38b1aeae7cd14ba",
                11_082_880,
                Tgz,
                "onnxruntime-linux-x64-1.29.0/lib/libonnxruntime.so.1.29.0"
            ),
            "onnxruntime-linux-x64-1.29.0/lib/libonnxruntime.so.1.29.0",
        ),
        (Flavor::Cpu, "linux", "aarch64") => cpu(
            one!(
                "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-linux-aarch64-1.29.0.tgz",
                "e1799098ebc054b370f6176a450f158720f297818c613e5dc99b92e2ec82346f",
                10_027_600,
                Tgz,
                "onnxruntime-linux-aarch64-1.29.0/lib/libonnxruntime.so.1.29.0"
            ),
            "onnxruntime-linux-aarch64-1.29.0/lib/libonnxruntime.so.1.29.0",
        ),
        (Flavor::Cpu, "macos", "aarch64") => cpu(
            one!(
                "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-osx-arm64-1.29.0.tgz",
                "d0706fc34f315d8c88639d0a8c81f2e09e815f282cabed3493c06a054352cf92",
                41_578_864,
                Tgz,
                "onnxruntime-osx-arm64-1.29.0/lib/libonnxruntime.1.29.0.dylib"
            ),
            "onnxruntime-osx-arm64-1.29.0/lib/libonnxruntime.1.29.0.dylib",
        ),
        (Flavor::Cpu, "windows", "x86_64") => cpu(
            one!(
                "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-win-x64-1.29.0.zip",
                "c9b4b7086b529ad814f428c1bad028e20a25d7dc0699836775faace4ab5b78b2",
                79_645_520,
                Zip,
                "onnxruntime-win-x64-1.29.0/lib/onnxruntime.dll"
            ),
            "onnxruntime-win-x64-1.29.0/lib/onnxruntime.dll",
        ),
        (Flavor::Cpu, "windows", "aarch64") => cpu(
            one!(
                "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-win-arm64-1.29.0.zip",
                "a094a49c3ced0f9fca554647cc7566ae99d93a63a8ce6bf47975561c2de7608e",
                81_679_033,
                Zip,
                "onnxruntime-win-arm64-1.29.0/lib/onnxruntime.dll"
            ),
            "onnxruntime-win-arm64-1.29.0/lib/onnxruntime.dll",
        ),
        (Flavor::Cuda, "linux", "x86_64") => (
            ORT_VERSION,
            vec![Download {
                url: "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-linux-x64-gpu_cuda12-1.29.0.tgz",
                sha256: "4ca594a0da83927befbd73fe020d7f569be151d70bb4fe9741ad405f4882e2ad",
                bytes: 420_000_503,
                kind: Tgz,
                members: &[
                    Member {
                        path: "onnxruntime-linux-x64-gpu_cuda12-1.29.0/lib/libonnxruntime.so.1.29.0",
                        dest: "libonnxruntime.so.1.29.0",
                    },
                    Member {
                        path: "onnxruntime-linux-x64-gpu_cuda12-1.29.0/lib/libonnxruntime_providers_shared.so",
                        dest: "libonnxruntime_providers_shared.so",
                    },
                    Member {
                        path: "onnxruntime-linux-x64-gpu_cuda12-1.29.0/lib/libonnxruntime_providers_cuda.so",
                        dest: "libonnxruntime_providers_cuda.so",
                    },
                ],
            }],
            "libonnxruntime.so.1.29.0",
            &[],
        ),
        (Flavor::Cuda, "windows", "x86_64") => (
            ORT_VERSION,
            vec![Download {
                url: "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-win-x64-gpu_cuda12-1.29.0.zip",
                sha256: "3526773ba1fef5849a3e9d18558d87bbbb75b0db3ddcde4f08694a746ac3169f",
                bytes: 362_974_227,
                kind: Zip,
                members: &[
                    Member {
                        path: "onnxruntime-win-x64-gpu_cuda12-1.29.0/lib/onnxruntime.dll",
                        dest: "onnxruntime.dll",
                    },
                    Member {
                        path: "onnxruntime-win-x64-gpu_cuda12-1.29.0/lib/onnxruntime_providers_shared.dll",
                        dest: "onnxruntime_providers_shared.dll",
                    },
                    Member {
                        path: "onnxruntime-win-x64-gpu_cuda12-1.29.0/lib/onnxruntime_providers_cuda.dll",
                        dest: "onnxruntime_providers_cuda.dll",
                    },
                ],
            }],
            "onnxruntime.dll",
            &[],
        ),
        (Flavor::DirectMl, "windows", "x86_64") => (
            ORT_DIRECTML_VERSION,
            vec![
                Download {
                    members: &[Member { path: "runtimes/win-x64/native/onnxruntime.dll", dest: "onnxruntime.dll" }],
                    ..ORT_DIRECTML_NUPKG
                },
                Download {
                    members: &[Member { path: "bin/x64-win/DirectML.dll", dest: "DirectML.dll" }],
                    ..DIRECTML_NUPKG
                },
            ],
            "onnxruntime.dll",
            &["DirectML.dll"],
        ),
        (Flavor::DirectMl, "windows", "aarch64") => (
            ORT_DIRECTML_VERSION,
            vec![
                Download {
                    members: &[Member { path: "runtimes/win-arm64/native/onnxruntime.dll", dest: "onnxruntime.dll" }],
                    ..ORT_DIRECTML_NUPKG
                },
                Download {
                    members: &[Member { path: "bin/arm64-win/DirectML.dll", dest: "DirectML.dll" }],
                    ..DIRECTML_NUPKG
                },
            ],
            "onnxruntime.dll",
            &["DirectML.dll"],
        ),
        _ => return None,
    };
    Some(RuntimeArchive {
        flavor,
        version,
        downloads,
        lib,
        preload,
    })
}

const ORT_DIRECTML_NUPKG: Download = Download {
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.24.4/microsoft.ml.onnxruntime.directml.1.24.4.nupkg",
    sha256: "57e9f11b73437bef7a309496135d4c1f96b1a8e9ddba60013fa27bfc1d788681",
    bytes: 12_458_649,
    kind: ArchiveKind::Zip,
    members: &[],
};

/// The DirectML redistributable (one NuGet package for every architecture).
const DIRECTML_NUPKG: Download = Download {
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ai.directml/1.15.4/microsoft.ai.directml.1.15.4.nupkg",
    sha256: "4e7cb7ddce8cf837a7a75dc029209b520ca0101470fcdf275c1f49736a3615b9",
    bytes: 202_292_617,
    kind: ArchiveKind::Zip,
    members: &[],
};

/// NVIDIA's CUDA 12 / cuDNN 9 runtime libraries as published on PyPI, for Linux x64 peers with
/// an NVIDIA driver but no CUDA toolkit. Every `.so` in the wheel is extracted into one folder.
pub struct CudaWheel {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub const CUDA_WHEELS_LINUX: &[CudaWheel] = &[
    CudaWheel {
        name: "cuda-runtime 12.9",
        url: "https://files.pythonhosted.org/packages/bc/46/a92db19b8309581092a3add7e6fceb4c301a3fd233969856a8cbf042cd3c/nvidia_cuda_runtime_cu12-12.9.79-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl",
        sha256: "25bba2dfb01d48a9b59ca474a1ac43c6ebf7011f1b0b8cc44f54eb6ac48a96c3",
        bytes: 3_493_179,
    },
    CudaWheel {
        name: "cuBLAS 12.9",
        url: "https://files.pythonhosted.org/packages/7b/ea/9b6c36aef90766eebb4763aded157039e797ae9789c9c216e960d1d3cd47/nvidia_cublas_cu12-12.9.3.13-py3-none-manylinux_2_27_x86_64.whl",
        sha256: "d7d51055f161b317c7105ddaae90e71eda059026074ffef93cf7cde2886bfe72",
        bytes: 581_217_458,
    },
    CudaWheel {
        name: "cuRAND 10.3",
        url: "https://files.pythonhosted.org/packages/31/44/193a0e171750ca9f8320626e8a1f2381e4077a65e69e2fb9708bd479e34a/nvidia_curand_cu12-10.3.10.19-py3-none-manylinux_2_27_x86_64.whl",
        sha256: "49b274db4780d421bd2ccd362e1415c13887c53c214f0d4b761752b8f9f6aa1e",
        bytes: 68_295_626,
    },
    CudaWheel {
        name: "NVRTC 12.9",
        url: "https://files.pythonhosted.org/packages/b8/85/e4af82cc9202023862090bfca4ea827d533329e925c758f0cde964cb54b7/nvidia_cuda_nvrtc_cu12-12.9.86-py3-none-manylinux2010_x86_64.manylinux_2_12_x86_64.whl",
        sha256: "210cf05005a447e29214e9ce50851e83fc5f4358df8b453155d5e1918094dcb4",
        bytes: 89_568_129,
    },
    CudaWheel {
        name: "cuDNN 9.29",
        url: "https://files.pythonhosted.org/packages/b0/d4/61e0dbc4673928440c8be78293ae2eb8c485889d29e71b09cc3041934c59/nvidia_cudnn_cu12-9.29.0.40-py3-none-manylinux_2_27_x86_64.whl",
        sha256: "d9b9184290e7f9997bcd7ccaef4e992f7f736e0717755bbd6002afac611e97aa",
        bytes: 722_408_951,
    },
];

/// CUDA libraries the CUDA build needs, in load order (dependencies first).
#[cfg(not(windows))]
pub const CUDA_LIBS: &[&str] = &[
    "libcudart.so.12",
    "libcublasLt.so.12",
    "libcublas.so.12",
    "libcurand.so.10",
    "libnvrtc.so.12",
    "libcudnn_graph.so.9",
    "libcudnn_ops.so.9",
    "libcudnn_heuristic.so.9",
    "libcudnn_engines_precompiled.so.9",
    "libcudnn_engines_runtime_compiled.so.9",
    "libcudnn_cnn.so.9",
    "libcudnn_adv.so.9",
    "libcudnn.so.9",
];
#[cfg(windows)]
pub const CUDA_LIBS: &[&str] = &[
    "cudart64_12.dll",
    "cublasLt64_12.dll",
    "cublas64_12.dll",
    "curand64_10.dll",
    "cudnn_graph64_9.dll",
    "cudnn_ops64_9.dll",
    "cudnn_heuristic64_9.dll",
    "cudnn_engines_precompiled64_9.dll",
    "cudnn_engines_runtime_compiled64_9.dll",
    "cudnn_cnn64_9.dll",
    "cudnn_adv64_9.dll",
    "cudnn64_9.dll",
];

pub fn cuda_wheels() -> &'static [CudaWheel] {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        CUDA_WHEELS_LINUX
    } else {
        &[]
    }
}

// ------------------------------------------------------------------ models

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelFile {
    /// Path relative to the vision folder.
    pub file: String,
    /// Download URL (built-in models); imported files have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default)]
    pub bytes: u64,
}

impl ModelFile {
    fn hf(file: &str, url: &str, sha256: &str, bytes: u64) -> Self {
        ModelFile {
            file: format!("models/{file}"),
            url: Some(url.to_string()),
            sha256: Some(sha256.to_string()),
            bytes,
        }
    }

    pub fn path(&self, vision_dir: &Path) -> PathBuf {
        vision_dir.join(&self.file)
    }
}

/// Output layout of a detection model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectFormat {
    /// DETR family (RF-DETR, D-FINE, RT-DETR, …): `logits` (queries × classes, sigmoid) and
    /// `pred_boxes` (queries × 4, normalized centre boxes).
    Detr,
    /// YOLO-style single output, `(4 + classes) × anchors` or `anchors × (4 + classes)` (an extra
    /// objectness column is detected), centre boxes in input pixels; letterboxed input; NMS.
    Yolo,
}

/// Input normalization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preprocess {
    /// `(x/255 - mean) / std` with the ImageNet statistics.
    Imagenet,
    /// `x/255`.
    Unit,
}

/// Where a model runs best (a hint for the UI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Cpu,
    Gpu,
    Any,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectModel {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub license: String,
    pub onnx: ModelFile,
    /// Square input size.
    pub input: u32,
    pub format: DetectFormat,
    pub preprocess: Preprocess,
    /// Class names by output index; an empty name is a "no object" class. Empty list = unnamed
    /// classes (`class 3`).
    #[serde(default)]
    pub labels: Vec<String>,
    pub fit: Fit,
    #[serde(default)]
    pub custom: bool,
}

impl DetectModel {
    /// Label of output class `idx`, or `None` for "no object" classes.
    pub fn label(&self, idx: usize) -> Option<String> {
        if self.labels.is_empty() {
            return Some(format!("class {idx}"));
        }
        self.labels.get(idx).filter(|s| !s.is_empty()).cloned()
    }

    pub fn files(&self) -> Vec<&ModelFile> {
        vec![&self.onnx]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrModel {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub license: String,
    /// Languages / scripts it reads (display text).
    #[serde(default)]
    pub languages: String,
    pub det: ModelFile,
    pub rec: ModelFile,
    /// Character dictionary: PaddleOCR `inference.yml` or a text file with one entry per line.
    pub dict: ModelFile,
    pub fit: Fit,
    #[serde(default)]
    pub custom: bool,
}

impl OcrModel {
    pub fn files(&self) -> Vec<&ModelFile> {
        vec![&self.det, &self.rec, &self.dict]
    }
}

fn hf_url(repo: &str, rev: &str, file: &str) -> String {
    format!("https://huggingface.co/{repo}/resolve/{rev}/{file}")
}

struct Det {
    id: &'static str,
    name: &'static str,
    license: &'static str,
    repo: &'static str,
    rev: &'static str,
    path: &'static str,
    sha256: &'static str,
    bytes: u64,
    input: u32,
    preprocess: Preprocess,
    coco80: bool,
    fit: Fit,
}

const RFDETR_NANO: &str = "eae21cee0687a91bcf9fa071605c48d7705d2d91";
const RFDETR_SMALL: &str = "63463b68b200177d1fea7015f11f3cebb0ba4eeb";
const RFDETR_MEDIUM: &str = "8553cefdd984bbaeb9d9ca8743d6a6a1c3e29dce";
const RFDETR_LARGE: &str = "4988fbacee4aa815e43c2e0666377ab26bddf1e8";
const DFINE_S: &str = "a3cf03147a9b86c78475139115c8ac142577352d";
const DFINE_M: &str = "489756db2825cb068a588fe930af239a656d1fe1";

const DETECT: &[Det] = &[
    Det {
        id: "rfdetr-nano-int8",
        name: "RF-DETR Nano (int8, fastest on CPU)",
        license: "Apache-2.0",
        repo: "onnx-community/rfdetr_nano-ONNX",
        rev: RFDETR_NANO,
        path: "onnx/model_int8.onnx",
        sha256: "b7ac65b911fdb07b2f3f17b4a4e3bfada76e202f8b9c536b91159945c9fea7e1",
        bytes: 28_825_949,
        input: 384,
        preprocess: Preprocess::Imagenet,
        coco80: false,
        fit: Fit::Cpu,
    },
    Det {
        id: "rfdetr-nano",
        name: "RF-DETR Nano (fp32)",
        license: "Apache-2.0",
        repo: "onnx-community/rfdetr_nano-ONNX",
        rev: RFDETR_NANO,
        path: "onnx/model.onnx",
        sha256: "9cbac6b11ce34a03034e4d5a24cfac5f18632fd6761d1311dd640232088d7fee",
        bytes: 108_074_865,
        input: 384,
        preprocess: Preprocess::Imagenet,
        coco80: false,
        fit: Fit::Gpu,
    },
    Det {
        id: "rfdetr-small-int8",
        name: "RF-DETR Small (int8)",
        license: "Apache-2.0",
        repo: "onnx-community/rfdetr_small-ONNX",
        rev: RFDETR_SMALL,
        path: "onnx/model_int8.onnx",
        sha256: "28b2ef4ccba4654e064027c6416cc53ac4ba5989c593bd2cbf3313f17c434ea4",
        bytes: 31_045_886,
        input: 512,
        preprocess: Preprocess::Imagenet,
        coco80: false,
        fit: Fit::Cpu,
    },
    Det {
        id: "rfdetr-small",
        name: "RF-DETR Small (fp32)",
        license: "Apache-2.0",
        repo: "onnx-community/rfdetr_small-ONNX",
        rev: RFDETR_SMALL,
        path: "onnx/model.onnx",
        sha256: "121cc1476a7b69d865ca4bdc2bca59a3239020d227e4c3f35a811bef81aeb7f1",
        bytes: 114_680_416,
        input: 512,
        preprocess: Preprocess::Imagenet,
        coco80: false,
        fit: Fit::Gpu,
    },
    Det {
        id: "rfdetr-medium-int8",
        name: "RF-DETR Medium (int8)",
        license: "Apache-2.0",
        repo: "onnx-community/rfdetr_medium-ONNX",
        rev: RFDETR_MEDIUM,
        path: "onnx/model_int8.onnx",
        sha256: "7df405b4b6759e2ec9ac682dc391c3dbd990c07926012b70f0dd1d27c3c7c6c9",
        bytes: 32_995_267,
        input: 576,
        preprocess: Preprocess::Imagenet,
        coco80: false,
        fit: Fit::Cpu,
    },
    Det {
        id: "rfdetr-medium",
        name: "RF-DETR Medium (fp32)",
        license: "Apache-2.0",
        repo: "onnx-community/rfdetr_medium-ONNX",
        rev: RFDETR_MEDIUM,
        path: "onnx/model.onnx",
        sha256: "768928acf337ac86d069c9d55a929e11e563c1e1d272a3ffc9366248d66b2654",
        bytes: 121_015_411,
        input: 576,
        preprocess: Preprocess::Imagenet,
        coco80: false,
        fit: Fit::Gpu,
    },
    Det {
        id: "rfdetr-large",
        name: "RF-DETR Large (fp32, most accurate)",
        license: "Apache-2.0",
        repo: "onnx-community/rfdetr_large-ONNX",
        rev: RFDETR_LARGE,
        path: "onnx/model.onnx",
        sha256: "3dded29a94ddaf3835a5c982a243f8f4aec7da22d47a0c8c690ba7d7fb658d6a",
        bytes: 486_217_143,
        input: 560,
        preprocess: Preprocess::Imagenet,
        coco80: false,
        fit: Fit::Gpu,
    },
    Det {
        id: "dfine-s",
        name: "D-FINE S (small download)",
        license: "Apache-2.0",
        repo: "onnx-community/dfine_s_coco-ONNX",
        rev: DFINE_S,
        path: "onnx/model.onnx",
        sha256: "cd8a49a945feda6d28c6304ae8ae85c2759ba1d78a5a83a22c5ce8db82ef7238",
        bytes: 41_535_197,
        input: 640,
        preprocess: Preprocess::Unit,
        coco80: true,
        fit: Fit::Any,
    },
    Det {
        id: "dfine-m",
        name: "D-FINE M",
        license: "Apache-2.0",
        repo: "onnx-community/dfine_m_coco-ONNX",
        rev: DFINE_M,
        path: "onnx/model.onnx",
        sha256: "70aaa837978a06ba44ad17398c7079ae5a1a7b1a9032b5d7053981e1ada02d6b",
        bytes: 78_624_257,
        input: 640,
        preprocess: Preprocess::Unit,
        coco80: true,
        fit: Fit::Gpu,
    },
];

pub fn builtin_detect_models() -> Vec<DetectModel> {
    DETECT
        .iter()
        .map(|d| DetectModel {
            id: d.id.into(),
            name: d.name.into(),
            license: d.license.into(),
            onnx: ModelFile::hf(
                &format!("{}.onnx", d.id),
                &hf_url(d.repo, d.rev, d.path),
                d.sha256,
                d.bytes,
            ),
            input: d.input,
            format: DetectFormat::Detr,
            preprocess: d.preprocess,
            labels: if d.coco80 {
                coco80_labels()
            } else {
                coco91_labels()
            },
            fit: d.fit,
            custom: false,
        })
        .collect()
}

const PP_DET_MOBILE: (&str, &str) = (
    "PaddlePaddle/PP-OCRv5_mobile_det_onnx",
    "e6f4fa85f00e168c862bc462aebca69eef9b3d3d",
);

fn pp_mobile_det() -> ModelFile {
    ModelFile::hf(
        "ppocrv5-mobile-det.onnx",
        &hf_url(PP_DET_MOBILE.0, PP_DET_MOBILE.1, "inference.onnx"),
        "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d",
        4_826_518,
    )
}

/// Recognizer from a PaddleOCR ONNX repo: (file stem, repo, revision, onnx sha, onnx bytes,
/// yml sha, yml bytes).
#[allow(clippy::too_many_arguments)]
fn pp_rec(
    stem: &str,
    repo: &str,
    rev: &str,
    sha: &str,
    bytes: u64,
    yml_sha: &str,
    yml_bytes: u64,
) -> (ModelFile, ModelFile) {
    (
        ModelFile::hf(
            &format!("{stem}.onnx"),
            &hf_url(repo, rev, "inference.onnx"),
            sha,
            bytes,
        ),
        ModelFile::hf(
            &format!("{stem}.yml"),
            &hf_url(repo, rev, "inference.yml"),
            yml_sha,
            yml_bytes,
        ),
    )
}

pub fn builtin_ocr_models() -> Vec<OcrModel> {
    let mk = |id: &str,
              name: &str,
              languages: &str,
              det: ModelFile,
              (rec, dict): (ModelFile, ModelFile),
              fit| OcrModel {
        id: id.into(),
        name: name.into(),
        license: "Apache-2.0".into(),
        languages: languages.into(),
        det,
        rec,
        dict,
        fit,
        custom: false,
    };
    vec![
        mk(
            "ppocrv5-mobile-en",
            "PP-OCRv5 mobile · English",
            "English",
            pp_mobile_det(),
            pp_rec(
                "ppocrv5-mobile-rec-en",
                "PaddlePaddle/en_PP-OCRv5_mobile_rec_onnx",
                "3fafbc3b5dcf93dd72add9f48368be8a3a2cd33b",
                "b5f833dfc5d0eb71da397b4efa06ebeee9b431b690a47d6af40d77d8eabc557f",
                7_848_423,
                "27e91d0582f40168aa218303c76e184bc78fa7a5d105aad0cfbad8458b441067",
                3_964,
            ),
            Fit::Any,
        ),
        mk(
            "ppocrv5-mobile-latin",
            "PP-OCRv5 mobile · Latin languages",
            "Italian, French, German, Spanish, Portuguese and other Latin-script languages",
            pp_mobile_det(),
            pp_rec(
                "ppocrv5-mobile-rec-latin",
                "PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx",
                "89d3a50e2c27e2e7cceeab0e944c25c807d5db4f",
                "7888113072263cb471b93f66dd5e2ad70548dc526fa1ace760d0d973dd121498",
                8_042_023,
                "0bbe984570f597af3638e50bdf2e8276f3ab26a61966096538b3b0d1849f5c84",
                6_817,
            ),
            Fit::Any,
        ),
        mk(
            "ppocrv5-mobile-multi",
            "PP-OCRv5 mobile · Chinese, English, Japanese",
            "Chinese (simplified and traditional), English, Japanese",
            pp_mobile_det(),
            pp_rec(
                "ppocrv5-mobile-rec-multi",
                "PaddlePaddle/PP-OCRv5_mobile_rec_onnx",
                "ed152b8b495f84de93cda5709d768548a9127622",
                "da72dc72ca4dc220df0dfde68c1dedc31c58d3e76a25871122e5056227d50092",
                16_534_782,
                "5dfeb2777f6d0db8177d8128a8acfcf6e6276dc4ac73ea3bf0dc06d6a5e85d8e",
                148_345,
            ),
            Fit::Any,
        ),
        mk(
            "ppocrv5-mobile-cyrillic",
            "PP-OCRv5 mobile · Cyrillic",
            "Russian, Ukrainian, Belarusian and other East Slavic languages",
            pp_mobile_det(),
            pp_rec(
                "ppocrv5-mobile-rec-eslav",
                "PaddlePaddle/eslav_PP-OCRv5_mobile_rec_onnx",
                "9a32171fc5718746875e1a261818884517975013",
                "b3018ef2b09a0250b6e0c8e871c927098363e5fd4df890cc68e8358eb0aaf1bd",
                7_887_627,
                "025039bac23eb4a308efcefa4d58eab3af440767815c6ba6938468bf6353ee5a",
                4_538,
            ),
            Fit::Any,
        ),
        mk(
            "ppocrv5-mobile-korean",
            "PP-OCRv5 mobile · Korean",
            "Korean, English",
            pp_mobile_det(),
            pp_rec(
                "ppocrv5-mobile-rec-korean",
                "PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx",
                "5c6f574b8e2230adf4287b33e736d71b9fabd28e",
                "92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08",
                13_418_787,
                "f757fa1c40e99edcf27e9cce879b93eb2a51fa46f5ef39095689b8c37dd75998",
                96_039,
            ),
            Fit::Any,
        ),
        mk(
            "ppocrv5-server-multi",
            "PP-OCRv5 server · Chinese, English, Japanese (most accurate)",
            "Chinese (simplified and traditional), English, Japanese",
            ModelFile::hf(
                "ppocrv5-server-det.onnx",
                &hf_url(
                    "PaddlePaddle/PP-OCRv5_server_det_onnx",
                    "dcf248c4dcc064c6d030db241255f9e8fbc6733a",
                    "inference.onnx",
                ),
                "10803475a591f7dc623e24670fb5752ec94d39a1f8cf069aac1b6f0ce19cfc85",
                88_116_791,
            ),
            pp_rec(
                "ppocrv5-server-rec",
                "PaddlePaddle/PP-OCRv5_server_rec_onnx",
                "b70df217f4fd99d14f970bad092cebe7d74cc4d1",
                "d9dc333c9c7b042c6dffb8e33d72b6f65c9c1d463d0a3c2f78174fea55e94752",
                84_503_027,
                "2c719dba044c4e2228aef8ff92f5f575394d75d24c16de096a33b7cfd902f66d",
                148_345,
            ),
            Fit::Gpu,
        ),
    ]
}

/// Built-in and imported detection models.
pub fn detect_models(vision_dir: &Path) -> Vec<DetectModel> {
    let mut v = builtin_detect_models();
    v.extend(super::custom::list_detect(vision_dir));
    v
}

/// Built-in and imported OCR models.
pub fn ocr_models(vision_dir: &Path) -> Vec<OcrModel> {
    let mut v = builtin_ocr_models();
    v.extend(super::custom::list_ocr(vision_dir));
    v
}

pub fn detect_model(vision_dir: &Path, id: &str) -> Option<DetectModel> {
    if let Some(m) = builtin_detect_models().into_iter().find(|m| m.id == id) {
        return Some(m);
    }
    super::custom::list_detect(vision_dir)
        .into_iter()
        .find(|m| m.id == id)
}

pub fn ocr_model(vision_dir: &Path, id: &str) -> Option<OcrModel> {
    if let Some(m) = builtin_ocr_models().into_iter().find(|m| m.id == id) {
        return Some(m);
    }
    super::custom::list_ocr(vision_dir)
        .into_iter()
        .find(|m| m.id == id)
}

/// COCO labels by RF-DETR class index (index 0 and the COCO gaps are unused).
const COCO91: [&str; 91] = [
    "",
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "",
    "backpack",
    "umbrella",
    "",
    "",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "",
    "dining table",
    "",
    "",
    "toilet",
    "",
    "tv",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair drier",
    "toothbrush",
];

/// 91-slot COCO ids (RF-DETR).
pub fn coco91_labels() -> Vec<String> {
    COCO91.iter().map(|s| s.to_string()).collect()
}

/// The 80 COCO classes, contiguous (D-FINE, RT-DETR, YOLO).
pub fn coco80_labels() -> Vec<String> {
    COCO91
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_files_pinned() {
        let det = builtin_detect_models();
        let ocr = builtin_ocr_models();
        let mut ids: Vec<&str> = det
            .iter()
            .map(|m| m.id.as_str())
            .chain(ocr.iter().map(|m| m.id.as_str()))
            .collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
        for f in det
            .iter()
            .flat_map(|m| m.files())
            .chain(ocr.iter().flat_map(|m| m.files()))
        {
            assert!(f.file.starts_with("models/"), "{}", f.file);
            assert!(f
                .url
                .as_deref()
                .unwrap()
                .starts_with("https://huggingface.co/"));
            assert_eq!(f.sha256.as_deref().unwrap().len(), 64);
            assert!(f.bytes > 0);
        }
        // The 0.6.0 defaults keep their file names, so existing downloads are reused.
        let nano = det.iter().find(|m| m.id == "rfdetr-nano-int8").unwrap();
        assert_eq!(nano.onnx.file, "models/rfdetr-nano-int8.onnx");
        let en = ocr.iter().find(|m| m.id == "ppocrv5-mobile-en").unwrap();
        assert_eq!(en.det.file, "models/ppocrv5-mobile-det.onnx");
        assert_eq!(en.rec.file, "models/ppocrv5-mobile-rec-en.onnx");
        assert_eq!(en.dict.file, "models/ppocrv5-mobile-rec-en.yml");
    }

    #[test]
    fn coco_label_sets() {
        assert_eq!(coco80_labels().len(), 80);
        assert_eq!(coco80_labels()[0], "person");
        let m = &builtin_detect_models()[0];
        assert_eq!(m.label(1).as_deref(), Some("person"));
        assert_eq!(m.label(0), None);
        assert_eq!(m.label(12), None);
    }

    #[test]
    fn runtimes_per_platform() {
        for (os, arch) in [
            ("linux", "x86_64"),
            ("linux", "aarch64"),
            ("macos", "aarch64"),
            ("windows", "x86_64"),
            ("windows", "aarch64"),
        ] {
            let a = runtime_archive_for(Flavor::Cpu, os, arch).unwrap();
            assert_eq!(a.version, ORT_VERSION);
            assert_eq!(a.dir_name(), "onnxruntime-1.29.0");
        }
        assert!(runtime_archive_for(Flavor::Cuda, "linux", "x86_64").is_some());
        assert!(runtime_archive_for(Flavor::Cuda, "windows", "x86_64").is_some());
        assert!(runtime_archive_for(Flavor::Cuda, "macos", "aarch64").is_none());
        let dml = runtime_archive_for(Flavor::DirectMl, "windows", "x86_64").unwrap();
        assert_eq!(dml.preload, &["DirectML.dll"]);
        assert_eq!(dml.dir_name(), "onnxruntime-1.24.4-directml");
        assert!(runtime_archive_for(Flavor::DirectMl, "linux", "x86_64").is_none());
    }
}
