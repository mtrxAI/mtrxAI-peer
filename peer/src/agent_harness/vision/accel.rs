//! Hardware acceleration for the vision engines: which ONNX Runtime build to download and which
//! execution providers to try, from `vision.accelerator` and what this machine has.
//!
//! `auto` picks the GPU path that needs nothing installed by hand:
//! - Windows: DirectML (any DirectX 12 GPU: NVIDIA, AMD, Intel, Qualcomm).
//! - Linux x64 with an NVIDIA driver: CUDA 12 (the CUDA/cuDNN libraries are downloaded when the
//!   system has none).
//! - macOS on Apple silicon: CoreML (GPU and Neural Engine), part of the normal build.
//! - Anything else: CPU.
//!
//! With a user-supplied runtime (`vision.ort_library`), `auto` tries every GPU provider that
//! library was built with, so ROCm, MIGraphX or OpenVINO builds work too.
//! If a provider cannot start (no device, missing driver libraries), the engines run on the CPU
//! and the status says why.

use super::catalog::{self, Flavor};
use crate::agent_harness::config::VisionConfig;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Cuda,
    DirectMl,
    CoreMl,
    Rocm,
    MiGraphX,
    OpenVino,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Provider::Cuda => "NVIDIA CUDA",
            Provider::DirectMl => "DirectML",
            Provider::CoreMl => "Apple CoreML",
            Provider::Rocm => "AMD ROCm",
            Provider::MiGraphX => "AMD MIGraphX",
            Provider::OpenVino => "Intel OpenVINO",
        }
    }
}

/// Accepted values of `vision.accelerator`.
pub const CHOICES: &[&str] = &[
    "auto", "cpu", "cuda", "directml", "coreml", "rocm", "migraphx", "openvino",
];

pub fn valid(choice: &str) -> bool {
    CHOICES.contains(&choice)
}

/// What the engines will try, in order, before falling back to the CPU.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    /// The runtime build to download (or `custom` for a user library).
    pub flavor: Flavor,
    /// GPU providers to try, best first; empty = CPU only.
    pub providers: Vec<Provider>,
    /// Why this plan (shown in the UI), or why the requested GPU is not possible here.
    pub note: Option<String>,
}

/// GPU hints from the operating system, without loading any driver library.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Gpus {
    pub nvidia: bool,
    /// Display names when cheap to read (Linux `/proc`, NVIDIA only).
    pub names: Vec<String>,
}

pub fn detect_gpus() -> Gpus {
    let mut g = Gpus::default();
    if cfg!(target_os = "linux") {
        if std::path::Path::new("/proc/driver/nvidia/version").exists() {
            g.nvidia = true;
            if let Ok(rd) = std::fs::read_dir("/proc/driver/nvidia/gpus") {
                for e in rd.flatten() {
                    if let Ok(info) = std::fs::read_to_string(e.path().join("information")) {
                        if let Some(model) = info
                            .lines()
                            .find_map(|l| l.strip_prefix("Model:"))
                            .map(|s| s.trim().to_string())
                        {
                            g.names.push(model);
                        }
                    }
                }
            }
        }
    } else if cfg!(windows) {
        // nvcuda.dll is installed by every NVIDIA display driver.
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        g.nvidia = std::path::Path::new(&sys)
            .join("System32")
            .join("nvcuda.dll")
            .exists();
    }
    g
}

pub fn custom_library(cfg: &VisionConfig) -> bool {
    cfg.ort_library
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
        || std::env::var("ORT_DYLIB_PATH")
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
}

pub fn plan(cfg: &VisionConfig) -> Plan {
    plan_for(
        cfg.accelerator.as_str(),
        custom_library(cfg),
        &detect_gpus(),
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

pub fn plan_for(choice: &str, custom: bool, gpus: &Gpus, os: &str, arch: &str) -> Plan {
    let has = |f: Flavor| catalog::runtime_archive_for(f, os, arch).is_some();
    let cpu = |note: Option<String>| Plan {
        flavor: if custom { Flavor::Custom } else { Flavor::Cpu },
        providers: vec![],
        note,
    };
    let gpu = |flavor: Flavor, p: Provider| Plan {
        flavor: if custom { Flavor::Custom } else { flavor },
        providers: vec![p],
        note: None,
    };
    match choice {
        "cpu" => cpu(None),
        "auto" | "" => {
            if custom {
                return Plan {
                    flavor: Flavor::Custom,
                    providers: vec![
                        Provider::Cuda,
                        Provider::Rocm,
                        Provider::MiGraphX,
                        Provider::DirectMl,
                        Provider::CoreMl,
                        Provider::OpenVino,
                    ],
                    note: Some(
                        "using every GPU provider the custom ONNX Runtime library offers".into(),
                    ),
                };
            }
            if os == "macos" && arch == "aarch64" {
                gpu(Flavor::Cpu, Provider::CoreMl)
            } else if os == "windows" && has(Flavor::DirectMl) {
                gpu(Flavor::DirectMl, Provider::DirectMl)
            } else if gpus.nvidia && has(Flavor::Cuda) {
                gpu(Flavor::Cuda, Provider::Cuda)
            } else if os == "linux" && !gpus.nvidia {
                cpu(Some(
                    "no NVIDIA GPU found; AMD and Intel GPUs need a ROCm, MIGraphX or OpenVINO build of ONNX Runtime (set its path)"
                        .into(),
                ))
            } else {
                cpu(Some(
                    "no GPU build of ONNX Runtime for this platform".into(),
                ))
            }
        }
        "cuda" if custom || has(Flavor::Cuda) => gpu(Flavor::Cuda, Provider::Cuda),
        "cuda" => cpu(Some("CUDA needs Linux or Windows on x64".into())),
        "directml" if custom || has(Flavor::DirectMl) => gpu(Flavor::DirectMl, Provider::DirectMl),
        "directml" => cpu(Some("DirectML is only available on Windows".into())),
        "coreml" if custom || os == "macos" => gpu(Flavor::Cpu, Provider::CoreMl),
        "coreml" => cpu(Some("CoreML is only available on macOS".into())),
        "rocm" | "migraphx" | "openvino" => {
            let p = match choice {
                "rocm" => Provider::Rocm,
                "migraphx" => Provider::MiGraphX,
                _ => Provider::OpenVino,
            };
            if custom {
                gpu(Flavor::Custom, p)
            } else {
                cpu(Some(format!(
                    "{} needs an ONNX Runtime library built with it: set its path under Advanced",
                    p.label()
                )))
            }
        }
        other => cpu(Some(format!("unknown accelerator '{other}'"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nv() -> Gpus {
        Gpus {
            nvidia: true,
            names: vec![],
        }
    }

    #[test]
    fn auto_picks_the_zero_install_gpu_path() {
        let none = Gpus::default();
        let p = plan_for("auto", false, &none, "windows", "x86_64");
        assert_eq!(
            (p.flavor, p.providers),
            (Flavor::DirectMl, vec![Provider::DirectMl])
        );
        let p = plan_for("auto", false, &nv(), "linux", "x86_64");
        assert_eq!(
            (p.flavor, p.providers),
            (Flavor::Cuda, vec![Provider::Cuda])
        );
        let p = plan_for("auto", false, &none, "linux", "x86_64");
        assert_eq!((p.flavor, p.providers.len()), (Flavor::Cpu, 0));
        assert!(p.note.is_some());
        let p = plan_for("auto", false, &none, "macos", "aarch64");
        assert_eq!(
            (p.flavor, p.providers),
            (Flavor::Cpu, vec![Provider::CoreMl])
        );
        // No CUDA build for Linux on ARM: CPU.
        let p = plan_for("auto", false, &nv(), "linux", "aarch64");
        assert_eq!((p.flavor, p.providers.len()), (Flavor::Cpu, 0));
    }

    #[test]
    fn explicit_choices() {
        let none = Gpus::default();
        assert_eq!(
            plan_for("cpu", false, &nv(), "linux", "x86_64")
                .providers
                .len(),
            0
        );
        let p = plan_for("cuda", false, &none, "windows", "x86_64");
        assert_eq!(
            (p.flavor, p.providers),
            (Flavor::Cuda, vec![Provider::Cuda])
        );
        let p = plan_for("directml", false, &none, "linux", "x86_64");
        assert_eq!(p.flavor, Flavor::Cpu);
        assert!(p.note.unwrap().contains("Windows"));
        let p = plan_for("rocm", false, &none, "linux", "x86_64");
        assert!(p.providers.is_empty() && p.note.is_some());
        let p = plan_for("rocm", true, &none, "linux", "x86_64");
        assert_eq!(
            (p.flavor, p.providers),
            (Flavor::Custom, vec![Provider::Rocm])
        );
        let p = plan_for("auto", true, &none, "linux", "x86_64");
        assert_eq!(p.flavor, Flavor::Custom);
        assert!(p.providers.len() > 3);
    }
}
