//! The task list the user sees above a session. It belongs to one request: a new request starts
//! with an empty list, and the model is reminded to keep the list in step with its work, since
//! many models write it once and then forget it.

use super::session::Todo;
use serde_json::{json, Value};

/// Model steps without `todo_write` before the model is reminded of the list.
const REMIND_EVERY: usize = 6;

/// The list in a `todo_write` call. Accepts the usual slips of smaller models: the list as a JSON
/// string, plain strings as items, other names for the fields and the statuses.
pub fn parse(args: &Value) -> Result<Vec<Todo>, String> {
    let list = if args.is_array() { args } else { args.get("todos").unwrap_or(&Value::Null) };
    let decoded = list.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok());
    decoded
        .as_ref()
        .unwrap_or(list)
        .as_array()
        .and_then(|items| items.iter().map(item).collect())
        .ok_or_else(|| {
            "The task list was not changed: `todos` must be an array of {\"content\": \"...\", \"status\": \"pending|in_progress|completed\"}.".to_string()
        })
}

fn item(v: &Value) -> Option<Todo> {
    let field = |names: &[&str]| names.iter().find_map(|n| v.get(*n).and_then(Value::as_str));
    let content = v.as_str().or_else(|| field(&["content", "task", "title", "text", "description"]))?.trim();
    if content.is_empty() {
        return None;
    }
    let status = field(&["status", "state"]).unwrap_or("").trim().to_lowercase().replace(['-', ' '], "_");
    let status = match status.as_str() {
        "completed" | "complete" | "done" | "finished" => "completed",
        "in_progress" | "inprogress" | "active" | "doing" | "started" => "in_progress",
        _ => "pending",
    };
    Some(Todo { content: content.to_string(), status: status.to_string() })
}

pub fn unfinished(todos: &[Todo]) -> Vec<Todo> {
    todos.iter().filter(|t| t.status != "completed").cloned().collect()
}

pub fn render(todos: &[Todo]) -> String {
    todos.iter().map(|t| format!("[{}] {}", t.status, t.content)).collect::<Vec<_>>().join("\n")
}

/// Append a note about the list to the last message of a request, when one is due. The note goes
/// at the end, not in the system prompt, so that model servers can keep reusing the conversation
/// they already processed. `earlier` are tasks left unfinished by previous requests.
pub fn remind(messages: &mut [Value], todos: &[Todo], earlier: &[Todo]) {
    let Some(note) = note(messages, todos, earlier) else { return };
    let Some(last) = messages.last_mut() else { return };
    if let Some(text) = last["content"].as_str() {
        last["content"] = json!(format!("{text}\n\n<system-reminder>\n{note}\n</system-reminder>"));
    }
}

fn note(messages: &[Value], todos: &[Todo], earlier: &[Todo]) -> Option<String> {
    if messages.last()?["role"] == "user" {
        if !todos.is_empty() {
            return Some(format!(
                "The user wrote while you were working. The task list they see is:\n{}\n\
If this message adds or changes work, call todo_write now with the whole updated list.",
                render(todos)
            ));
        }
        if !earlier.is_empty() {
            return Some(format!(
                "This message starts with an empty task list. Left unfinished before it:\n{}\n\
If the work ahead has several steps, call todo_write first with the tasks for this message, \
including those above only if they still apply. Do not mention this note.",
                render(earlier)
            ));
        }
        return None;
    }
    let steps = steps_since_update(messages);
    if steps == 0 || steps % REMIND_EVERY != 0 {
        return None;
    }
    if todos.is_empty() {
        return Some(
            "The user sees no task list for this work. If several steps remain, write one with todo_write.".to_string(),
        );
    }
    (!unfinished(todos).is_empty()).then(|| {
        format!(
            "The task list the user sees has not changed for {steps} steps:\n{}\n\
If it no longer matches your work, call todo_write with the whole updated list.",
            render(todos)
        )
    })
}

/// Model replies since the last `todo_write` or user message.
fn steps_since_update(messages: &[Value]) -> usize {
    messages
        .iter()
        .rev()
        .take_while(|m| m["role"] != "user" && !writes_list(m))
        .filter(|m| m["role"] == "assistant")
        .count()
}

fn writes_list(message: &Value) -> bool {
    message["tool_calls"]
        .as_array()
        .is_some_and(|calls| calls.iter().any(|c| c["function"]["name"] == "todo_write"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(content: &str, status: &str) -> Todo {
        Todo { content: content.into(), status: status.into() }
    }

    #[test]
    fn reads_lists_as_models_write_them() {
        let want = vec![todo("a", "completed"), todo("b", "in_progress"), todo("c", "pending")];
        let list = json!([{"content": "a", "status": "done"}, {"task": "b", "status": "In progress"}, "c"]);
        assert_eq!(parse(&json!({ "todos": list })).unwrap(), want);
        assert_eq!(parse(&json!({ "todos": list.to_string() })).unwrap(), want);
        assert_eq!(parse(&json!({"todos": []})).unwrap(), vec![]);
        for bad in [json!({}), json!({"todos": "a, b"}), json!({"todos": [{"status": "pending"}]})] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reminds_on_new_messages_and_after_many_steps() {
        let step = |name: &str| {
            [
                json!({"role": "assistant", "content": "", "tool_calls": [{"function": {"name": name}}]}),
                json!({"role": "tool", "content": "ok"}),
            ]
        };
        let noted = |messages: &[Value], todos: &[Todo], earlier: &[Todo]| {
            let mut m = messages.to_vec();
            remind(&mut m, todos, earlier);
            assert_eq!(m[..m.len() - 1], messages[..m.len() - 1]);
            m.last().unwrap()["content"].as_str().unwrap().contains("<system-reminder>")
        };
        let open = [todo("a", "in_progress")];
        let done = [todo("a", "completed")];
        let mut m = vec![json!({"role": "user", "content": "hi"})];
        assert!(!noted(&m, &[], &[]));
        assert!(noted(&m, &open, &[]));
        assert!(noted(&m, &[], &open));

        m.extend(step("todo_write"));
        for _ in 0..REMIND_EVERY {
            assert!(!noted(&m, &open, &[]));
            m.extend(step("bash"));
        }
        assert!(noted(&m, &open, &[]));
        assert!(!noted(&m, &done, &[]));
        m.extend(step("todo_write"));
        assert!(!noted(&m, &open, &[]));
    }
}
