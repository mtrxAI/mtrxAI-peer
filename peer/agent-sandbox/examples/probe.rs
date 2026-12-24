//! Temporary: how child programs behave inside the Windows sandbox.
#[cfg(windows)]
fn main() {
    use mxc_sdk::v1::*;
    use std::io::Read;
    let args: Vec<String> = std::env::args().collect();
    let base = std::env::temp_dir().join("probe");
    std::fs::create_dir_all(&base).unwrap();
    let base = std::fs::canonicalize(&base).unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let sh = args[1].clone();
    let dir = std::path::Path::new(&sh).parent().unwrap().to_string_lossy().to_string();
    let sub = r#"-c "(echo sub); echo rc=$?""#;
    let one = r#"-c "cmd.exe /c echo one""#;
    let mv = r#"-c "echo b > f; mv f g; echo rc=$?; x=$(cat g); echo $x""#;
    let only = args.get(2).is_some();
    let base_env = |extra: &[(&str, &str)]| -> Vec<(String, String)> {
        let mut e: Vec<(String, String)> = std::env::vars().filter(|(k, _)| ["SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "SYSTEMDRIVE", "LOCALAPPDATA", "USERPROFILE", "OS", "PROCESSOR_ARCHITECTURE"].contains(&k.to_uppercase().as_str())).collect();
        e.push(("PATH".into(), format!("{dir};C:\\Windows\\System32")));
        e.push(("TEMP".into(), base.clone()));
        e.push(("TMP".into(), base.clone()));
        e.extend(extra.iter().map(|(a, b)| (a.to_string(), b.to_string())));
        e
    };
    let full: Vec<(String, String)> = std::env::vars().collect();
    let tries: Vec<(&str, String, SpawnStdio, Option<bool>, Vec<(String, String)>, bool)> = vec![
        ("inherit", format!("{sh} {sub}"), SpawnStdio::Inherit, Some(false), base_env(&[]), true),
        ("pipes", format!("{sh} {sub}"), SpawnStdio::Pipes, Some(false), base_env(&[]), true),
        ("pipes one", format!("{sh} {one}"), SpawnStdio::Pipes, Some(false), base_env(&[]), true),
        ("pipes mv", format!("{sh} {mv}"), SpawnStdio::Pipes, Some(false), base_env(&[]), true),
        ("merged", format!("{sh} {sub}"), SpawnStdio::MergedPipes, Some(false), base_env(&[]), true),
        ("pipes, no ui policy", format!("{sh} {sub}"), SpawnStdio::Pipes, None, base_env(&[]), true),
        ("pipes, no network policy", format!("{sh} {sub}"), SpawnStdio::Pipes, Some(false), base_env(&[]), false),
        ("pipes, full env", format!("{sh} {sub}"), SpawnStdio::Pipes, Some(false), full, true),
        ("under cmd", format!("cmd.exe /c {sh} {sub}"), SpawnStdio::Pipes, Some(false), base_env(&[]), true),
        ("under cmd one", format!("cmd.exe /c {sh} {one}"), SpawnStdio::Pipes, Some(false), base_env(&[]), true),
        ("under cmd mv", format!("cmd.exe /c {sh} {mv}"), SpawnStdio::Pipes, Some(false), base_env(&[]), true),
    ];
    for (name, line, stdio, ui, env, net) in tries {
        if only && name != "pipes" {
            continue;
        }
        let req = ContainerRequest {
            filesystem: Some(FilesystemPolicy { readonly_paths: vec![dir.clone()], readwrite_paths: vec![base.clone()], denied_paths: vec![], clear_policy_on_exit: None }),
            network: net.then(|| NetworkPolicy {
                egress: Some(NetworkEgressPolicy { default: Some(NetworkAction::Allow), ..Default::default() }),
                ingress: Some(NetworkIngressPolicy { default: Some(NetworkAction::Deny), host_loopback: Some(NetworkAction::Deny) }),
                runtime_config: None,
            }),
            ui: Some(UiPolicy { disable: ui.unwrap_or(false), clipboard: if ui.is_none() { ClipboardPolicy::All } else { ClipboardPolicy::None }, allow_input_injection: ui.is_none() }),
            working_directory: Some(base.clone()),
            environment: Some(env),
            ..ContainerRequest::new(line)
        };
        let mut o = SpawnExtendedOptions::default();
        o.stdio = stdio;
        let mut p = match spawn_with_extended_options(req, o) {
            Ok(p) => p,
            Err(e) => {
                println!("PROBE {name}: spawn {e}");
                continue;
            }
        };
        drop(p.take_stdin());
        let mut out = String::new();
        let mut err = String::new();
        if let Some(mut s) = p.take_stdout() {
            let _ = s.read_to_string(&mut out);
        }
        if let Some(mut s) = p.take_stderr() {
            let _ = s.read_to_string(&mut err);
        }
        println!("PROBE {name}: {:?} out={out:?} err={err:?} warnings={:?}", p.wait(), p.warnings());
    }
}
#[cfg(not(windows))]
fn main() {}
