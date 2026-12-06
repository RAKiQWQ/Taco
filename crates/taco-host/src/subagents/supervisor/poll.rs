//! Remote `t3_thread_wait` + `t3_thread_read` polling and summary extraction.
use crate::subagents::{
    Subagents,
    mcp::{McpError, SenderThread},
    store::{SubagentTask, TaskStatus},
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

/// Perform one bounded `t3_thread_wait` + `t3_thread_read` check against a remote T3 Code peer.
pub(crate) async fn poll_remote_settlement(
    subagents: &Subagents,
    task: &SubagentTask,
    timeout_ms: u64,
    cancel: &CancellationToken,
) -> Result<Option<(TaskStatus, String, Option<String>)>, (bool, String)> {
    let settings = subagents
        .current_settings()
        .map_err(|e| (true, e.to_string()))?;
    let peer = settings.peers.get(&task.peer).ok_or_else(|| {
        (
            true,
            format!("peer `{}` was removed from `[subagents.peers]`", task.peer),
        )
    })?;
    let sender = SenderThread {
        session_id: task.parent_session_id.to_string(),
        session_name: task.parent_session_name.clone(),
    };
    let wait_res = subagents
        .mcp()
        .call_tool(
            peer,
            Some(&sender),
            "t3_thread_wait",
            json!({
                "threadId": task.remote_thread_id,
                "timeoutMs": timeout_ms.clamp(1_000, 45_000),
                "untilDelegatedWorkSettled": true
            }),
            cancel,
        )
        .await
        .map_err(classify_mcp_error)?;
    if !remote_wait_settled(&wait_res) {
        return Ok(None);
    }
    let read_res = subagents
        .mcp()
        .call_tool(
            peer,
            Some(&sender),
            "t3_thread_read",
            json!({
                "threadId": task.remote_thread_id,
                "view": "messages",
                "limit": 8,
                "maxCharsPerItem": 12000
            }),
            cancel,
        )
        .await
        .map_err(classify_mcp_error)?;
    Ok(Some(extract_settlement(&wait_res, &read_res)))
}

fn classify_mcp_error(err: McpError) -> (bool, String) {
    match &err {
        McpError::MissingSecret(_) | McpError::Unauthorized { .. } | McpError::ClientInit(_) => {
            (true, err.to_string())
        }
        McpError::RemoteTool(msg) if msg.contains("thread_not_found") => (true, err.to_string()),
        McpError::Cancelled
        | McpError::Transport(_)
        | McpError::Ambiguous(_)
        | McpError::RemoteTool(_) => (false, err.to_string()),
    }
}

fn remote_wait_settled(wait_val: &Value) -> bool {
    if wait_val.get("timedOut").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    if let Some(status) = wait_val
        .get("status")
        .or_else(|| wait_val.pointer("/run/status"))
        .and_then(Value::as_str)
    {
        return !matches!(
            status,
            "preparing" | "running" | "queued" | "starting" | "waiting_for_children"
        );
    }
    wait_val
        .get("workState")
        .and_then(Value::as_str)
        .is_none_or(|state| !matches!(state, "working" | "waiting_for_children"))
}

pub(crate) fn extract_settlement(
    wait_val: &Value,
    read_val: &Value,
) -> (TaskStatus, String, Option<String>) {
    let link = read_val
        .pointer("/thread/link")
        .or_else(|| read_val.get("link"))
        .or_else(|| wait_val.get("link"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let run_status = wait_val
        .get("status")
        .or_else(|| wait_val.pointer("/run/status"))
        .and_then(Value::as_str)
        .unwrap_or("completed");
    let status = match run_status {
        "failed" | "error" => TaskStatus::Failed,
        "cancelled" | "interrupted" | "stopped" => TaskStatus::Cancelled,
        _ => TaskStatus::Completed,
    };
    let summary = extract_assistant_text(read_val)
        .or_else(|| {
            wait_val
                .get("summary")
                .or_else(|| wait_val.get("error"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| format!("Remote thread settled with status `{run_status}`."));
    (status, summary, link)
}

fn extract_assistant_text(read_val: &Value) -> Option<String> {
    let items = read_val
        .get("items")
        .or_else(|| read_val.get("messages"))
        .and_then(Value::as_array)?;
    for item in items.iter().rev() {
        let role = item
            .get("type")
            .or_else(|| item.get("role"))
            .or_else(|| item.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if (role.contains("assistant") || role == "agent_message")
            && let Some(text) = item
                .get("text")
                .or_else(|| item.get("content"))
                .and_then(Value::as_str)
            && !text.trim().is_empty()
        {
            return Some(text.trim().to_owned());
        }
    }
    items.last().and_then(|item| {
        item.get("text")
            .or_else(|| item.get("content"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_owned())
    })
}
