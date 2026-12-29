//! Coding tools exposed to the model. Every tool runs inside the session sandbox.

use super::config::ApprovalMode;
use super::sandbox::{exec_script, ExecOutput, SandboxSpec};
use serde_json::{json, Value};
use std::time::Duration;

/// Max characters of tool output handed back to the model.
pub const MAX_TOOL_OUTPUT_CHARS: usize = 24_000;
const MAX_EDIT_FILE_BYTES: usize = 4 * 1024 * 1024;

pub const READ_TOOLS: &[&str] = &[
    "read_file", "list_dir", "find_files", "grep", "web_fetch", "load_skill", "todo_write",
    "read_preferences", "read_memory",
];
pub const WRITE_TOOLS: &[&str] = &[
    "write_file", "edit_file", "bash", "schedule_task", "save_preference", "delete_preference",
    "save_memory", "delete_memory",
];

pub fn tool_needs_approval(mode: &ApprovalMode, name: &str) -> bool {
    if name.starts_with("mcp__") {
        // Untrusted MCP servers are handled by the caller (approval unless trusted).
        return *mode != ApprovalMode::Auto;
    }
    match mode {
        ApprovalMode::Auto => false,
        ApprovalMode::AskWrites => WRITE_TOOLS.contains(&name),
        // Write tools are not offered at all in read-only mode.
        ApprovalMode::ReadOnly => !READ_TOOLS.contains(&name),
    }
}

pub fn tool_allowed(mode: &ApprovalMode, name: &str) -> bool {
    if name.starts_with("mcp__") {
        return *mode != ApprovalMode::ReadOnly;
    }
    match mode {
        ApprovalMode::ReadOnly => READ_TOOLS.contains(&name),
        _ => READ_TOOLS.contains(&name) || WRITE_TOOLS.contains(&name),
    }
}

fn function(name: &str, description: &str, parameters: Value) -> Value {
    json!({
        "type": "function",
        "function": { "name": name, "description": description, "parameters": parameters }
    })
}

/// OpenAI Chat Completions `tools` array.
pub fn tool_definitions(mode: &ApprovalMode) -> Vec<Value> {
    let mut tools = vec![
        function(
            "read_file",
            "Read a text file. Returns lines prefixed with line numbers. Use offset/limit for large files.",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path (absolute or relative to the working directory)"},
                    "offset": {"type": "integer", "description": "1-based first line (default 1)"},
                    "limit": {"type": "integer", "description": "Max lines to return (default 2000)"}
                },
                "required": ["path"]
            }),
        ),
        function(
            "list_dir",
            "List a directory (ls -la).",
            json!({
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Directory (default: working directory)"}}
            }),
        ),
        function(
            "find_files",
            "Find files whose name matches a shell glob (e.g. '*.rs'). Skips .git and node_modules.",
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string", "description": "Directory to search (default: working directory)"}
                },
                "required": ["pattern"]
            }),
        ),
        function(
            "grep",
            "Search file contents with a regular expression. Returns path:line:text matches.",
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "description": "Extended regular expression"},
                    "path": {"type": "string", "description": "File or directory (default: working directory)"},
                    "include": {"type": "string", "description": "Optional filename glob filter, e.g. '*.py'"}
                },
                "required": ["pattern"]
            }),
        ),
        function(
            "web_fetch",
            "Fetch a web page or file over HTTP(S) from inside the sandbox and return it as text (HTML is converted to plain text). Not available when the session has no network.",
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string"},
                    "max_chars": {"type": "integer", "description": "Max characters to return (default 20000)"}
                },
                "required": ["url"]
            }),
        ),
        function(
            "todo_write",
            "Replace the task list the user sees (often on a phone). Use it to plan multi-step work: always send the whole list, call it again whenever a task starts or finishes, and send a new list when the user asks for something new. Mark exactly one item in_progress while working.",
            json!({
                "type": "object",
                "properties": {
                    "todos": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": {"type": "string"},
                                "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]}
                            },
                            "required": ["content", "status"]
                        }
                    }
                },
                "required": ["todos"]
            }),
        ),
    ];
    if *mode != ApprovalMode::ReadOnly {
        tools.push(function(
            "write_file",
            "Create or overwrite a file with the given content. Parent directories are created.",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "content": {"type": "string"}
                },
                "required": ["path", "content"]
            }),
        ));
        tools.push(function(
            "edit_file",
            "Replace an exact string in a file. old_string must match exactly once unless replace_all is true. Read the file first.",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "old_string": {"type": "string"},
                    "new_string": {"type": "string"},
                    "replace_all": {"type": "boolean"}
                },
                "required": ["path", "old_string", "new_string"]
            }),
        ));
        tools.push(function(
            "bash",
            "Run a shell command in the sandbox (bash -lc) from the working directory. Use it for builds, tests, git, package installs.",
            json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string"},
                    "timeout_secs": {"type": "integer", "description": "Optional timeout in seconds"}
                },
                "required": ["command"]
            }),
        ));
        tools.push(function(
            "schedule_task",
            "Schedule this agent to run a prompt later or repeatedly (local time), with the same model, image and mounted folders as this session. Use when the user asks for recurring or deferred work.",
            json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "prompt": {"type": "string", "description": "What the agent should do on each run"},
                    "schedule": {
                        "type": "object",
                        "description": "One of: {kind:'once', at:<unix seconds>} | {kind:'interval', every_minutes:N} | {kind:'daily', time:'HH:MM'} | {kind:'weekly', days:[1..7 (Mon=1)], time:'HH:MM'}",
                        "properties": {
                            "kind": {"type": "string", "enum": ["once", "interval", "daily", "weekly"]},
                            "at": {"type": "integer"},
                            "every_minutes": {"type": "integer"},
                            "time": {"type": "string"},
                            "days": {"type": "array", "items": {"type": "integer"}}
                        },
                        "required": ["kind"]
                    },
                    "reuse_session": {"type": "boolean", "description": "Continue this same conversation on each run instead of a fresh session"}
                },
                "required": ["prompt", "schedule"]
            }),
        ));
    }
    tools
}

#[derive(Debug, Clone)]
pub struct ToolOutcome {
    pub ok: bool,
    pub output: String,
}

impl ToolOutcome {
    fn ok(s: impl Into<String>) -> Self {
        Self { ok: true, output: s.into() }
    }
    fn err(s: impl Into<String>) -> Self {
        Self { ok: false, output: s.into() }
    }
}

pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max).collect();
    format!("{head}\n… [truncated, {} more characters]", s.chars().count() - max)
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str())
}

fn int_arg(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
}

fn exec_failure(out: &ExecOutput) -> String {
    let msg = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
    if out.timed_out {
        format!("timed out. {msg}")
    } else {
        format!("exit {}: {msg}", out.code.map(|c| c.to_string()).unwrap_or_else(|| "?".into()))
    }
}

const QUICK: Duration = Duration::from_secs(60);

/// Execute one tool call.
pub async fn execute(spec: &SandboxSpec, name: &str, args: &Value, command_timeout_secs: u64) -> ToolOutcome {
    let mut args = args.clone();
    if matches!(name, "read_file" | "list_dir" | "find_files" | "grep" | "write_file" | "edit_file") {
        let write = matches!(name, "write_file" | "edit_file");
        let path = match str_arg(&args, "path") {
            Some(p) => Some(p.to_string()),
            None if matches!(name, "list_dir" | "find_files" | "grep") => Some(".".to_string()),
            None => None, // reported by the tool itself
        };
        if let Some(p) = path {
            match spec.resolve_tool_path(&p, write) {
                Ok(p) => args["path"] = Value::String(p),
                Err(e) => return ToolOutcome::err(e),
            }
        }
    }
    let args = &args;
    let result = match name {
        "read_file" => read_file(spec, args).await,
        "list_dir" => list_dir(spec, args).await,
        "find_files" => find_files(spec, args).await,
        "grep" => grep(spec, args).await,
        "write_file" => write_file(spec, args).await,
        "edit_file" => edit_file(spec, args).await,
        "bash" => bash(spec, args, command_timeout_secs).await,
        "web_fetch" => web_fetch(spec, args).await,
        other => Err(format!("unknown tool '{other}'")),
    };
    match result {
        Ok(o) => ToolOutcome { output: truncate_chars(&o.output, MAX_TOOL_OUTPUT_CHARS), ..o },
        Err(e) => ToolOutcome::err(e),
    }
}

async fn read_file(spec: &SandboxSpec, args: &Value) -> Result<ToolOutcome, String> {
    let path = str_arg(args, "path").ok_or("path is required")?;
    let offset = int_arg(args, "offset").unwrap_or(1).max(1);
    let limit = int_arg(args, "limit").unwrap_or(2000).clamp(1, 10_000);
    let end = offset + limit - 1;
    let script = r#"[ -f "$1" ] || { echo "not a file: $1" >&2; exit 2; }
awk -v s="$2" -v e="$3" 'NR>=s && NR<=e {printf "%6d\t%s\n", NR, $0} END { if (NR>e) printf "… (%d more lines; use offset)\n", NR-e; if (NR==0) print "(empty file)" }' "$1""#;
    let out = exec_script(spec, script, &[path, &offset.to_string(), &end.to_string()], None, QUICK).await?;
    if out.success() {
        Ok(ToolOutcome::ok(out.stdout))
    } else {
        Ok(ToolOutcome::err(exec_failure(&out)))
    }
}

async fn list_dir(spec: &SandboxSpec, args: &Value) -> Result<ToolOutcome, String> {
    let path = str_arg(args, "path").unwrap_or(".");
    let out = exec_script(spec, r#"ls -la -- "$1""#, &[path], None, QUICK).await?;
    Ok(if out.success() { ToolOutcome::ok(out.stdout) } else { ToolOutcome::err(exec_failure(&out)) })
}

async fn find_files(spec: &SandboxSpec, args: &Value) -> Result<ToolOutcome, String> {
    let pattern = str_arg(args, "pattern").ok_or("pattern is required")?;
    let path = str_arg(args, "path").unwrap_or(".");
    let script = r#"find "$2" \( -name .git -o -name node_modules -o -name target \) -prune -o -name "$1" -print 2>/dev/null | head -n 500"#;
    let out = exec_script(spec, script, &[pattern, path], None, QUICK).await?;
    let text = if out.stdout.trim().is_empty() { "(no matches)".to_string() } else { out.stdout };
    Ok(ToolOutcome::ok(text))
}

async fn grep(spec: &SandboxSpec, args: &Value) -> Result<ToolOutcome, String> {
    let pattern = str_arg(args, "pattern").ok_or("pattern is required")?;
    let path = str_arg(args, "path").unwrap_or(".");
    let include = str_arg(args, "include").unwrap_or("");
    let script = r#"if command -v rg >/dev/null 2>&1; then
  if [ -n "$3" ]; then rg -n --no-heading -e "$1" -g "$3" -- "$2"; else rg -n --no-heading -e "$1" -- "$2"; fi
else
  if [ -n "$3" ]; then grep -rnIE --exclude-dir=.git --exclude-dir=node_modules --include="$3" -e "$1" -- "$2"; else grep -rnIE --exclude-dir=.git --exclude-dir=node_modules -e "$1" -- "$2"; fi
fi | head -n 300"#;
    let out = exec_script(spec, script, &[pattern, path, include], None, QUICK).await?;
    if !out.stdout.trim().is_empty() {
        return Ok(ToolOutcome::ok(out.stdout));
    }
    if !out.stderr.trim().is_empty() {
        return Ok(ToolOutcome::err(out.stderr));
    }
    Ok(ToolOutcome::ok("(no matches)"))
}

async fn write_bytes(spec: &SandboxSpec, path: &str, content: Vec<u8>) -> Result<ExecOutput, String> {
    let script = r#"d=$(dirname -- "$1") && mkdir -p -- "$d" && cat > "$1""#;
    exec_script(spec, script, &[path], Some(content), QUICK).await
}

async fn write_file(spec: &SandboxSpec, args: &Value) -> Result<ToolOutcome, String> {
    let path = str_arg(args, "path").ok_or("path is required")?;
    let content = str_arg(args, "content").ok_or("content is required")?;
    let bytes = content.len();
    let out = write_bytes(spec, path, content.as_bytes().to_vec()).await?;
    Ok(if out.success() {
        ToolOutcome::ok(format!("wrote {bytes} bytes to {path}"))
    } else {
        ToolOutcome::err(exec_failure(&out))
    })
}

/// Pure string replacement used by `edit_file` (unit tested).
pub fn apply_edit(original: &str, old: &str, new: &str, replace_all: bool) -> Result<(String, usize), String> {
    if old.is_empty() {
        return Err("old_string must not be empty".into());
    }
    if old == new {
        return Err("old_string and new_string are identical".into());
    }
    let count = original.matches(old).count();
    match (count, replace_all) {
        (0, _) => Err("old_string was not found in the file".into()),
        (1, _) | (_, true) => Ok((original.replace(old, new), count)),
        (n, false) => Err(format!(
            "old_string matches {n} times; add more context or set replace_all"
        )),
    }
}

async fn edit_file(spec: &SandboxSpec, args: &Value) -> Result<ToolOutcome, String> {
    let path = str_arg(args, "path").ok_or("path is required")?;
    let old = str_arg(args, "old_string").ok_or("old_string is required")?;
    let new = str_arg(args, "new_string").ok_or("new_string is required")?;
    let replace_all = args.get("replace_all").and_then(|v| v.as_bool()).unwrap_or(false);

    let read = exec_script(spec, r#"wc -c < "$1" && cat -- "$1""#, &[path], None, QUICK).await?;
    if !read.success() {
        return Ok(ToolOutcome::err(exec_failure(&read)));
    }
    let (size_line, body) = read.stdout.split_once('\n').unwrap_or(("0", ""));
    let size: usize = size_line.trim().parse().unwrap_or(0);
    if size > MAX_EDIT_FILE_BYTES || read.stdout_truncated {
        return Ok(ToolOutcome::err(format!(
            "file is too large to edit in place ({size} bytes); use bash (sed/patch) instead"
        )));
    }
    let (updated, n) = match apply_edit(body, old, new, replace_all) {
        Ok(v) => v,
        Err(e) => return Ok(ToolOutcome::err(e)),
    };
    let out = write_bytes(spec, path, updated.into_bytes()).await?;
    Ok(if out.success() {
        ToolOutcome::ok(format!("replaced {n} occurrence(s) in {path}"))
    } else {
        ToolOutcome::err(exec_failure(&out))
    })
}

async fn bash(spec: &SandboxSpec, args: &Value, default_timeout: u64) -> Result<ToolOutcome, String> {
    let command = str_arg(args, "command").ok_or("command is required")?;
    let timeout = int_arg(args, "timeout_secs").unwrap_or(default_timeout).clamp(1, 3600);
    // On Windows `bash` would be the one of WSL or Git, which cannot start confined.
    let plain_sh = if cfg!(windows) && spec.confine.is_some() { "sh" } else { "" };
    // Confined commands get their environment ready made; a login shell would undo it.
    let script = r#"t="$2"
if [ "$3" != sh ] && command -v bash >/dev/null 2>&1; then if [ -n "$MTRXAI_SANDBOX" ]; then sh_bin="bash -c"; else sh_bin="bash -lc"; fi; else sh_bin="sh -c"; fi
if command -v timeout >/dev/null 2>&1; then exec timeout -k 5 "$t" $sh_bin "$1"; else exec $sh_bin "$1"; fi"#;
    let out = exec_script(
        spec,
        script,
        &[command, &timeout.to_string(), plain_sh],
        None,
        Duration::from_secs(timeout + 5),
    )
    .await?;
    let mut text = String::new();
    if !out.stdout.is_empty() {
        text.push_str(&out.stdout);
    }
    if !out.stderr.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("[stderr]\n");
        text.push_str(&out.stderr);
    }
    if out.stdout_truncated || out.stderr_truncated {
        text.push_str("\n… [output truncated]");
    }
    let code = out.code;
    let timed_out = out.timed_out || code == Some(124) || code == Some(137);
    if timed_out {
        text.push_str(&format!("\n[timed out after {timeout}s]"));
    }
    text.push_str(&format!(
        "\n[exit code: {}]",
        code.map(|c| c.to_string()).unwrap_or_else(|| "killed".into())
    ));
    Ok(ToolOutcome { ok: code == Some(0), output: text })
}

/// Skill loader definition (only offered when the session has skills).
pub fn load_skill_definition(names: &[String]) -> Value {
    function(
        "load_skill",
        "Load a skill's full instructions (SKILL.md). Call it before doing a task that matches a listed skill; then follow the instructions and read any files it references.",
        json!({
            "type": "object",
            "properties": {"name": {"type": "string", "enum": names}},
            "required": ["name"]
        }),
    )
}

pub async fn read_whole_file(spec: &SandboxSpec, path: &str) -> Result<String, String> {
    let out = exec_script(spec, r#"cat -- "$1""#, &[path], None, QUICK).await?;
    if out.success() {
        Ok(out.stdout)
    } else {
        Err(exec_failure(&out))
    }
}

/// Very small HTML → text conversion for web_fetch.
pub fn html_to_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            // Skip script/style/noscript blocks entirely.
            let mut skipped = false;
            for tag in ["script", "style", "noscript", "svg"] {
                if lower[i + 1..].starts_with(tag) {
                    let close = format!("</{tag}");
                    if let Some(end) = lower[i..].find(&close) {
                        i += end;
                        if let Some(gt) = html[i..].find('>') {
                            i += gt + 1;
                        }
                        skipped = true;
                    }
                    break;
                }
            }
            if skipped {
                continue;
            }
            let block = ["<p", "<br", "<div", "<li", "<h1", "<h2", "<h3", "<h4", "<tr", "</p", "</div", "</li", "</h"]
                .iter()
                .any(|t| lower[i..].starts_with(t));
            match html[i..].find('>') {
                Some(gt) => i += gt + 1,
                None => break,
            }
            if block {
                out.push('\n');
            }
            continue;
        }
        let next = html[i..].find('<').map(|n| i + n).unwrap_or(html.len());
        out.push_str(&html[i..next]);
        i = next;
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    let mut lines: Vec<String> = Vec::new();
    for l in decoded.lines() {
        let t = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            lines.push(t);
        }
    }
    lines.join("\n")
}

async fn web_fetch(spec: &SandboxSpec, args: &Value) -> Result<ToolOutcome, String> {
    if spec.network == "none" {
        return Ok(ToolOutcome::err("this session has no network access (network: none)"));
    }
    let url = str_arg(args, "url").ok_or("url is required")?;
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Ok(ToolOutcome::err("only http(s) URLs are supported"));
    }
    let max = int_arg(args, "max_chars").unwrap_or(20_000).clamp(500, MAX_TOOL_OUTPUT_CHARS as u64) as usize;
    if spec.workspace.is_some() {
        // Phones may have no HTTP client on the command line.
        let body = fetch_in_process(url).await?;
        return Ok(ToolOutcome::ok(truncate_chars(&page_text(&body), max)));
    }
    let script = r#"u="$1"
if command -v curl >/dev/null 2>&1; then exec curl -sSL --max-time 30 --max-filesize 3000000 -A mtrxai-agent -- "$u"
elif command -v wget >/dev/null 2>&1; then exec wget -q -T 30 -O - -- "$u"
elif command -v python3 >/dev/null 2>&1; then exec python3 -c 'import sys,urllib.request;sys.stdout.write(urllib.request.urlopen(sys.argv[1],timeout=30).read(3000000).decode("utf-8","replace"))' "$u"
elif command -v node >/dev/null 2>&1; then exec node -e 'fetch(process.argv[1]).then(r=>r.text()).then(t=>process.stdout.write(t.slice(0,3000000))).catch(e=>{console.error(String(e));process.exit(1)})' "$u"
else echo "no HTTP client (curl/wget/python3/node) in the sandbox image" >&2; exit 127; fi"#;
    let out = exec_script(spec, script, &[url], None, Duration::from_secs(45)).await?;
    if !out.success() {
        return Ok(ToolOutcome::err(exec_failure(&out)));
    }
    Ok(ToolOutcome::ok(truncate_chars(&page_text(&out.stdout), max)))
}

fn page_text(body: &str) -> String {
    let looks_html = body.trim_start().starts_with('<') || body.contains("<html") || body.contains("<body");
    if looks_html {
        html_to_text(body)
    } else {
        body.to_string()
    }
}

async fn fetch_in_process(url: &str) -> Result<String, String> {
    const MAX_BYTES: usize = 3_000_000;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("mtrxai-agent")
        .build()
        .map_err(|e| e.to_string())?;
    let mut res = client.get(url).send().await.map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() >= MAX_BYTES {
            body.truncate(MAX_BYTES);
            break;
        }
    }
    Ok(String::from_utf8_lossy(&body).to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn html_conversion() {
        let t = super::html_to_text("<html><head><style>x{}</style><script>var a=1;</script></head><body><h1>Title</h1><p>Hello&nbsp;<b>world</b> &amp; co</p></body></html>");
        assert_eq!(t, "Title\nHello world & co");
    }

    use super::*;

    #[test]
    fn edit_requires_unique_match() {
        assert_eq!(apply_edit("a b a", "b", "c", false).unwrap(), ("a c a".into(), 1));
        assert!(apply_edit("a b a", "a", "c", false).is_err());
        assert_eq!(apply_edit("a b a", "a", "c", true).unwrap(), ("c b c".into(), 2));
        assert!(apply_edit("abc", "zz", "y", false).is_err());
        assert!(apply_edit("abc", "", "y", false).is_err());
    }

    #[test]
    fn read_only_mode_hides_write_tools() {
        let names: Vec<String> = tool_definitions(&ApprovalMode::ReadOnly)
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap().to_string())
            .collect();
        assert!(names.contains(&"read_file".to_string()));
        assert!(!names.contains(&"bash".to_string()));
        assert_eq!(tool_definitions(&ApprovalMode::Auto).len(), 10);
        assert!(tool_needs_approval(&ApprovalMode::AskWrites, "bash"));
        assert!(!tool_needs_approval(&ApprovalMode::AskWrites, "grep"));
        assert!(!tool_needs_approval(&ApprovalMode::Auto, "bash"));
        assert!(!tool_allowed(&ApprovalMode::ReadOnly, "write_file"));
    }

    #[test]
    fn truncation() {
        let s = "x".repeat(10);
        assert_eq!(truncate_chars(&s, 20), s);
        assert!(truncate_chars(&s, 4).contains("6 more characters"));
    }
}
