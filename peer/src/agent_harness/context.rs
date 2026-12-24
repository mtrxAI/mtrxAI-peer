//! Session context discovered inside the sandbox: skills (`SKILL.md` folders) and project
//! instructions (`AGENTS.md` / `CLAUDE.md`).
//!
//! Skill locations, in order: the peer-wide skills folder (mounted read-only at `/skills`), then
//! `.agents/skills/` and `.claude/skills/` inside every mounted folder.

use super::sandbox::{exec_script, SandboxSpec};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const SKILLS_MOUNT: &str = "/skills";
const MAX_INSTRUCTIONS_CHARS: usize = 16_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    /// Path of `SKILL.md` inside the sandbox.
    pub path: String,
}

/// Parse the `--- name/description ---` front matter of a SKILL.md head.
pub fn parse_skill_head(path: &str, head: &str) -> SkillInfo {
    let dir_name = path
        .trim_end_matches("/SKILL.md")
        .rsplit('/')
        .next()
        .unwrap_or("skill")
        .to_string();
    let mut name = None;
    let mut description = None;
    let mut lines = head.lines();
    if lines.next().map(str::trim) == Some("---") {
        for line in lines {
            let l = line.trim();
            if l == "---" {
                break;
            }
            if let Some(v) = l.strip_prefix("name:") {
                name = Some(unquote(v));
            } else if let Some(v) = l.strip_prefix("description:") {
                description = Some(unquote(v));
            }
        }
    }
    if description.as_deref().map(str::is_empty).unwrap_or(true) {
        description = head
            .lines()
            .skip_while(|l| l.trim() == "---" || l.contains(':'))
            .find(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| l.trim().to_string());
    }
    SkillInfo {
        name: name.filter(|n| !n.is_empty()).unwrap_or(dir_name),
        description: description.unwrap_or_default().chars().take(300).collect(),
        path: path.to_string(),
    }
}

/// Skills in the peer-wide skills folder, read on the host.
pub fn peer_skills(dir: &std::path::Path) -> Vec<SkillInfo> {
    let mut skills: Vec<SkillInfo> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path().join("SKILL.md")).ok()?;
            let head: String = text.lines().take(20).collect::<Vec<_>>().join("\n");
            Some(parse_skill_head(&format!("{SKILLS_MOUNT}/{}/SKILL.md", e.file_name().to_string_lossy()), &head))
        })
        .collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

fn unquote(v: &str) -> String {
    v.trim().trim_matches('"').trim_matches('\'').trim().to_string()
}

pub fn skill_roots(spec: &SandboxSpec) -> Vec<String> {
    let mut roots = Vec::new();
    match spec.mounts.iter().find(|m| m.container == SKILLS_MOUNT) {
        Some(m) => roots.push(spec.visible_path(m)),
        // Images may ship their own /skills.
        None if !spec.is_host() => roots.push(SKILLS_MOUNT.to_string()),
        None => {}
    }
    for m in &spec.mounts {
        if m.container == SKILLS_MOUNT {
            continue;
        }
        let base = spec.visible_path(m);
        roots.push(format!("{base}/.agents/skills"));
        roots.push(format!("{base}/.claude/skills"));
    }
    roots
}

pub async fn discover_skills(spec: &SandboxSpec) -> Vec<SkillInfo> {
    let roots = skill_roots(spec);
    let script = r#"for d in "$@"; do [ -d "$d" ] || continue; for f in "$d"/*/SKILL.md; do [ -f "$f" ] || continue; printf '\n=== %s\n' "$f"; head -n 20 "$f"; done; done"#;
    let args: Vec<&str> = roots.iter().map(String::as_str).collect();
    let Ok(out) = exec_script(spec, script, &args, None, Duration::from_secs(30)).await else {
        return Vec::new();
    };
    parse_skill_listing(&out.stdout)
}

pub fn parse_skill_listing(stdout: &str) -> Vec<SkillInfo> {
    let mut skills: Vec<SkillInfo> = Vec::new();
    for block in stdout.split("\n=== ").skip(1) {
        let (path, head) = block.split_once('\n').unwrap_or((block, ""));
        let s = parse_skill_head(path.trim(), head);
        // Project skills shadow global ones with the same name.
        skills.retain(|x| x.name != s.name);
        skills.push(s);
    }
    skills.truncate(100);
    skills
}

/// AGENTS.md / CLAUDE.md from the working directory (first match wins per file name).
pub async fn discover_instructions(spec: &SandboxSpec) -> Option<String> {
    let script = r#"for f in "$1/AGENTS.md" "$1/CLAUDE.md" "$1/.agents/AGENTS.md"; do [ -f "$f" ] && { printf '\n=== %s\n' "$f"; head -c 16000 "$f"; }; done; true"#;
    let out = exec_script(spec, script, &[&spec.workdir], None, Duration::from_secs(30))
        .await
        .ok()?;
    let text = out.stdout.trim();
    if text.is_empty() {
        return None;
    }
    let mut s = String::new();
    for block in out.stdout.split("\n=== ").skip(1) {
        let (path, body) = block.split_once('\n').unwrap_or((block, ""));
        s.push_str(&format!("### {}\n{}\n\n", path.trim(), body.trim()));
    }
    Some(s.chars().take(MAX_INSTRUCTIONS_CHARS).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_front_matter() {
        let s = parse_skill_head(
            "/skills/pdf/SKILL.md",
            "---\nname: pdf-tools\ndescription: \"Work with PDF files\"\n---\n# PDF\n",
        );
        assert_eq!(s.name, "pdf-tools");
        assert_eq!(s.description, "Work with PDF files");
        let s = parse_skill_head("/w/.agents/skills/deploy/SKILL.md", "# Deploy\nShip the app to prod.\n");
        assert_eq!(s.name, "deploy");
        assert_eq!(s.description, "Ship the app to prod.");
    }

    #[test]
    fn project_skills_shadow_global() {
        let out = "\n=== /skills/a/SKILL.md\n---\nname: a\ndescription: global\n---\n\n=== /workspace/.agents/skills/a/SKILL.md\n---\nname: a\ndescription: project\n---\n";
        let s = parse_skill_listing(out);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].description, "project");
    }
}
