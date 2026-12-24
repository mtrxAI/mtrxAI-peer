//! The user's installed programs and the environment confined commands get.

use super::{Policy, ENV_MARK};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Folders and files under the user's home that hold programs or harmless settings. Everything
/// else there stays hidden.
const HOME_TOOLS: &[&str] = &[
    ".cargo", ".rustup", ".nvm", ".fnm", ".volta", ".asdf", ".pyenv", ".rbenv", ".rvm", ".sdkman", ".jenv", ".goenv", ".nodenv",
    ".deno/bin", ".bun/bin", ".local/bin", ".local/lib", ".local/pipx", ".local/share/pipx", ".local/share/uv",
    ".local/share/mise", ".local/share/fnm", ".local/share/pnpm", ".local/share/rtx", ".dotnet", ".nix-profile", ".ghcup",
    ".poetry/bin", ".juliaup", ".opam", ".foundry/bin", "go/bin", "go/pkg", "miniconda3", "anaconda3", "miniforge3", "mambaforge",
    ".gitconfig", ".config/git/config", ".config/git/ignore",
    // macOS
    "Library/pnpm", "Library/Python", "Library/Application Support/fnm",
    // Windows
    "scoop", "AppData/Roaming/npm", "AppData/Roaming/nvm", "AppData/Local/Programs", "AppData/Local/fnm_multishells",
    "AppData/Local/pnpm", "AppData/Local/Volta", "AppData/Local/Microsoft/dotnet",
];

/// Credentials inside [`HOME_TOOLS`].
const HOME_TOOL_SECRETS: &[&str] = &[".cargo/credentials", ".cargo/credentials.toml", ".dotnet/corefx/cryptography"];

/// Program folders added to `PATH` when missing: a peer started from the desktop does not have
/// what the user's shell profile adds.
const HOME_BINS: &[&str] = &[
    ".cargo/bin", ".local/bin", ".volta/bin", ".asdf/shims", ".pyenv/shims", ".rbenv/shims", ".deno/bin", ".bun/bin", "go/bin",
    ".dotnet",
];

/// Version managers find their files through these when `HOME` is another folder.
const HOME_VARS: &[(&str, &str)] = &[
    ("RUSTUP_HOME", ".rustup"),
    ("NVM_DIR", ".nvm"),
    ("VOLTA_HOME", ".volta"),
    ("ASDF_DATA_DIR", ".asdf"),
    ("PYENV_ROOT", ".pyenv"),
    ("RBENV_ROOT", ".rbenv"),
    ("SDKMAN_DIR", ".sdkman"),
    ("GIT_CONFIG_GLOBAL", ".gitconfig"),
];

/// Variables that point into the user's real home for things commands want to write.
const DROPPED_VARS: &[&str] = &[
    "CARGO_HOME", "CARGO_TARGET_DIR", "GOPATH", "GOCACHE", "GOMODCACHE", "npm_config_cache", "PIP_CACHE_DIR", "UV_CACHE_DIR",
    "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR", "HISTFILE", "BASH_ENV", "ENV",
    // Ways to reach other programs of the user.
    "DOCKER_HOST", "CONTAINER_HOST", "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "WSL_INTEROP", "GNUPGHOME",
];

/// Whether a variable of the peer must not reach agents.
pub fn is_private_var(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    DROPPED_VARS.iter().any(|d| d.eq_ignore_ascii_case(name))
        || ["MTRXAI_", "SSH_", "GPG_", "DBUS_", "AWS_", "VSCODE_"].iter().any(|p| n.starts_with(p))
        || [
            "TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE", "CREDENTIAL", "API_KEY", "APIKEY", "ACCESS_KEY", "PRIVATE_KEY",
            "DATABASE_URL", "ASKPASS",
        ]
        .iter()
        .any(|p| n.contains(p))
}

pub fn user_home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Installed programs confined commands may read: the known folders of `home` and whatever `PATH`
/// points to. Canonical paths, without the protected ones.
pub fn program_paths(policy: &Policy, home: Option<&Path>, extra_path: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if let Ok(c) = std::fs::canonicalize(p) {
            // A program folder set to the whole home (or disk) would expose everything.
            let too_wide = c.parent().is_none() || home.is_some_and(|h| std::fs::canonicalize(h).is_ok_and(|h| h.starts_with(&c)));
            if !too_wide && !policy.is_protected(&c) && !out.contains(&c) {
                out.push(c);
            }
        }
    };
    for p in extra_path.iter().cloned().chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())) {
        if p.is_absolute() {
            add(p);
        }
    }
    for t in home.into_iter().flat_map(|h| HOME_TOOLS.iter().map(move |t| h.join(t))) {
        add(t);
    }
    out
}

/// Credentials kept next to installed programs.
pub fn tool_secrets(home: Option<&Path>) -> Vec<PathBuf> {
    home.into_iter()
        .flat_map(|h| HOME_TOOL_SECRETS.iter().map(move |s| h.join(s)))
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .collect()
}

/// `bin` of the newest Node.js that nvm installed.
fn nvm_bin(home: &Path) -> Option<PathBuf> {
    let version = |p: &Path| -> Vec<u32> {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        name.trim_start_matches('v').split('.').map(|n| n.parse().unwrap_or(0)).collect()
    };
    std::fs::read_dir(home.join(".nvm/versions/node"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .max_by_key(|p| version(p))
        .map(|p| p.join("bin"))
}

/// Variables set for every confined command.
pub fn environment(policy: &Policy, home: Option<&Path>, extra_path: &[PathBuf]) -> Vec<(&'static str, OsString)> {
    let mut path: Vec<PathBuf> = extra_path.to_vec();
    path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).filter(|p| p.is_absolute()));
    if let Some(h) = home {
        path.extend(HOME_BINS.iter().map(|b| h.join(b)).chain(nvm_bin(h)).filter(|p| p.is_dir()));
    }
    let mut seen = std::collections::HashSet::new();
    path.retain(|p| seen.insert(p.clone()));

    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut joined = OsString::new();
    for (i, p) in path.iter().enumerate() {
        if i > 0 {
            joined.push(sep);
        }
        joined.push(p);
    }
    let mut out = vec![
        (ENV_MARK, OsString::from("1")),
        ("PATH", joined),
        ("HOME", policy.home().into()),
        ("TMPDIR", policy.tmp().into()),
    ];
    if cfg!(windows) {
        out.push(("USERPROFILE", policy.home().into()));
        out.push(("APPDATA", policy.private.join("roaming").into()));
        out.push(("LOCALAPPDATA", policy.private.join("local").into()));
        out.push(("TEMP", policy.tmp().into()));
        out.push(("TMP", policy.tmp().into()));
    }
    for (var, dir) in HOME_VARS {
        if let Some(p) = home.map(|h| h.join(dir)).filter(|p| p.exists() && std::env::var_os(var).is_none()) {
            out.push((var, p.into()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_stay_out_of_the_environment() {
        for v in ["MTRXAI_PROXY_TOKEN", "OPENAI_API_KEY", "GITHUB_TOKEN", "SSH_AUTH_SOCK", "AWS_PROFILE", "Db_Password", "DISPLAY"] {
            assert!(is_private_var(v), "{v}");
        }
        for v in ["PATH", "LANG", "JAVA_HOME", "EDITOR", "KEYBOARD"] {
            assert!(!is_private_var(v), "{v}");
        }
    }

    #[test]
    fn a_program_folder_never_exposes_the_home() {
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("agent-sandbox-tools-{}", std::process::id()));
        let home = base.join("me");
        std::fs::create_dir_all(home.join(".cargo/bin")).unwrap();
        let policy = Policy::default();
        let got = program_paths(&policy, Some(&home), &[home.clone(), base.clone(), home.join(".cargo/bin")]);
        let home = std::fs::canonicalize(&home).unwrap();
        assert!(got.contains(&home.join(".cargo")));
        assert!(!got.contains(&home) && !got.iter().any(|p| home.starts_with(p)));
        let _ = std::fs::remove_dir_all(&base);
    }
}
