//! Background supervisor for `[subagents.hub]` and `RemoteDelegation`-style task followers.
use super::{
    Subagents,
    bridge::start_hub_listener,
    mcp::{McpError, SenderThread},
    settings::HubSettings,
    store::{SubagentTask, TaskStatus},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use taco_core::{Event, EventBody, EventId, EventSource, PulseKind};
use taco_kernel::{Accepted, Clock, Kernel};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const SWEEP_INTERVAL: Duration = Duration::from_secs(3);
const REMOTE_WAIT_CHUNK_MS: u64 = 25_000;
const MAX_CONSECUTIVE_DEFECTS: u32 = 4;

struct RunningHub {
    settings: HubSettings,
    bound_addr: SocketAddr,
    stop: CancellationToken,
    handle: JoinHandle<()>,
}

/// Background actor maintaining the reverse-bridge hub and following open remote subagent tasks.
pub struct SubagentSupervisor {
    stop: CancellationToken,
    handle: Mutex<Option<JoinHandle<()>>>,
    active_hub: Arc<Mutex<Option<RunningHub>>>,
}

impl SubagentSupervisor {
    /// Start supervising `[subagents]` hub listeners and open remote tasks for `kernel`.
    pub fn start(kernel: Arc<Kernel>, subagents: Arc<Subagents>, clock: Arc<dyn Clock>) -> Self {
        let stop = CancellationToken::new();
        let active_hub = Arc::new(Mutex::new(None));
        let active_followers: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
        let stop_loop = stop.clone();
        let hub_slot = active_hub.clone();
        let wake = subagents.wake_handle();
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(SWEEP_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                reconcile_hub(&subagents, &hub_slot).await;
                spawn_missing_followers(&kernel, &subagents, &clock, &active_followers, &stop_loop)
                    .await;
                tokio::select! {
                    biased;
                    () = stop_loop.cancelled() => break,
                    () = wake.notified() => {}
                    _ = interval.tick() => {}
                }
            }
            stop_hub(&hub_slot).await;
        });
        Self {
            stop,
            handle: Mutex::new(Some(handle)),
            active_hub,
        }
    }

    /// Bound address of the reverse-bridge HTTP hub when active (useful when configured as `:0`).
    pub fn hub_local_addr(&self) -> Option<SocketAddr> {
        self.active_hub
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|h| h.bound_addr)
    }

    /// Stop followers and the bridge hub listener cleanly.
    pub async fn shutdown(&self) -> Result<(), String> {
        self.stop.cancel();
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(handle) = handle {
            handle
                .await
                .map_err(|e| format!("subagent supervisor panicked: {e}"))?;
        }
        Ok(())
    }
}

impl Drop for SubagentSupervisor {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn reconcile_hub(subagents: &Subagents, slot: &Arc<Mutex<Option<RunningHub>>>) {
    let desired = subagents
        .current_settings()
        .ok()
        .filter(|s| s.enabled)
        .and_then(|s| s.hub.clone());
    let unchanged = {
        let guard = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match (&*guard, &desired) {
            (None, None) => true,
            (Some(running), Some(want)) => running.settings == *want,
            _ => false,
        }
    };
    if unchanged {
        return;
    }
    stop_hub(slot).await;
    let Some(hub) = desired else { return };
    let Ok(token) = std::env::var(&hub.token_env) else {
        tracing::warn!(env = %hub.token_env, "subagents.hub token_env is unset; hub listener inactive");
        return;
    };
    if token.trim().is_empty() {
        return;
    }
    let hub_stop = CancellationToken::new();
    match start_hub_listener(
        hub.listen,
        token.trim().to_owned(),
        subagents.broker().clone(),
        hub_stop.clone(),
    )
    .await
    {
        Ok((bound_addr, handle)) => {
            tracing::info!(%bound_addr, "Taco subagent reverse-bridge hub listening");
            *slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(RunningHub {
                settings: hub,
                bound_addr,
                stop: hub_stop,
                handle,
            });
        }
        Err(err) => {
            tracing::warn!(listen = %hub.listen, %err, "failed to bind subagents.hub listener");
        }
    }
}

async fn stop_hub(slot: &Arc<Mutex<Option<RunningHub>>>) {
    let prev = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(running) = prev {
        running.stop.cancel();
        let _ = running.handle.await;
    }
}

async fn spawn_missing_followers(
    kernel: &Arc<Kernel>,
    subagents: &Arc<Subagents>,
    clock: &Arc<dyn Clock>,
    active: &Arc<Mutex<HashSet<String>>>,
    stop: &CancellationToken,
) {
    let Ok(pending) = subagents.store().list_pending_follow().await else {
        return;
    };
    for task in pending {
        let key = format!("{}:{}", task.task_id, task.run_seq);
        {
            let mut guard = active
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !guard.insert(key.clone()) {
                continue;
            }
        }
        let kernel = kernel.clone();
        let subagents = subagents.clone();
        let clock = clock.clone();
        let active = active.clone();
        let stop = stop.clone();
        tokio::spawn(async move {
            follow_one_task(&kernel, &subagents, clock.as_ref(), task, &stop).await;
            active
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&key);
        });
    }
}

async fn follow_one_task(
    kernel: &Kernel,
    subagents: &Subagents,
    clock: &dyn Clock,
    initial: SubagentTask,
    stop: &CancellationToken,
) {
    if initial.status.is_terminal() && !initial.notified {
        let _ = deliver_report(kernel, subagents, clock, &initial).await;
        return;
    }
    let mut defects: u32 = 0;
    let mut backoff = Duration::from_secs(2);
    loop {
        if stop.is_cancelled() {
            return;
        }
        let Ok(Some(current)) = subagents.store().get(&initial.task_id).await else {
            return;
        };
        if current.run_seq != initial.run_seq || current.status.is_terminal() {
            if current.run_seq == initial.run_seq && !current.notified {
                let _ = deliver_report(kernel, subagents, clock, &current).await;
            }
            return;
        }
        match poll_remote_settlement(subagents, &current, REMOTE_WAIT_CHUNK_MS).await {
            Ok(None) => {
                defects = 0;
                backoff = Duration::from_secs(2);
            }
            Ok(Some((status, summary, link))) => {
                if let Ok(Some(settled)) = subagents
                    .store()
                    .settle(
                        &current.task_id,
                        current.run_seq,
                        status,
                        summary,
                        link,
                        false,
                    )
                    .await
                {
                    let _ = deliver_report(kernel, subagents, clock, &settled).await;
                }
                return;
            }
            Err((fatal, reason)) => {
                defects += 1;
                if fatal || defects >= MAX_CONSECUTIVE_DEFECTS {
                    if let Ok(Some(settled)) = subagents
                        .store()
                        .settle(
                            &current.task_id,
                            current.run_seq,
                            TaskStatus::Failed,
                            reason,
                            None,
                            false,
                        )
                        .await
                    {
                        let _ = deliver_report(kernel, subagents, clock, &settled).await;
                    }
                    return;
                }
                tokio::select! {
                    () = stop.cancelled() => return,
                    () = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
}

/// Perform one bounded `t3_thread_wait` + `t3_thread_read` check against a remote T3 Code peer.
pub(crate) async fn poll_remote_settlement(
    subagents: &Subagents,
    task: &SubagentTask,
    timeout_ms: u64,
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
        )
        .await
        .map_err(classify_mcp_error)?;
    Ok(Some(extract_settlement(&wait_res, &read_res)))
}

fn classify_mcp_error(err: McpError) -> (bool, String) {
    match &err {
        McpError::MissingSecret(_) | McpError::Unauthorized { .. } => (true, err.to_string()),
        McpError::RemoteTool(msg) if msg.contains("thread_not_found") => (true, err.to_string()),
        McpError::Transport(_) | McpError::RemoteTool(_) => (false, err.to_string()),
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

async fn deliver_report(
    kernel: &Kernel,
    subagents: &Subagents,
    clock: &dyn Clock,
    task: &SubagentTask,
) -> Result<(), String> {
    let now = clock.now();
    let link_line = task
        .remote_link
        .as_deref()
        .map_or_else(String::new, |link| format!("Thread link: {link}\n"));
    let summary = task.summary.as_deref().unwrap_or("(no summary)");
    let text = format!(
        "<subagent_notification>\n\
         Task ID: {}\n\
         Peer: {}\n\
         Remote Thread: {}\n\
         {link_line}Title: {}\n\
         Status: {}\n\n\
         Result:\n\
         {summary}\n\
         </subagent_notification>",
        task.task_id,
        task.peer,
        task.remote_thread_id,
        task.title,
        task.status.as_str(),
    );
    let event = Event {
        id: EventId::subagent_report(task.parent_session_id, &task.task_id, task.run_seq, now),
        session: task.parent_session_id,
        source: EventSource::Scheduler,
        body: EventBody::Pulse {
            cycle: PulseKind::Subagent,
            text,
        },
        received_at: now,
    };
    let accepted = kernel
        .accept(std::slice::from_ref(&event), None)
        .await
        .map_err(|e| format!("deliver subagent report: {e}"))?;
    if matches!(
        accepted.first(),
        Some(Accepted::New | Accepted::Duplicate | Accepted::Archived)
    ) {
        subagents
            .store()
            .mark_notified(&task.task_id, task.run_seq)
            .await?;
    }
    Ok(())
}
