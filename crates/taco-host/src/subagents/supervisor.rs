//! Background supervisor for `[subagents.hub]` and `RemoteDelegation`-style task followers.
mod poll;

pub(crate) use poll::poll_remote_settlement;

use super::{
    SubagentError, Subagents,
    bridge::start_hub_listener,
    settings::HubSettings,
    store::{SubagentTask, TaskStatus},
};
use std::{
    collections::HashSet,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use taco_core::{Event, EventBody, EventId, EventSource, PulseKind};
use taco_kernel::{Accepted, Clock, Kernel};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;

const SWEEP_INTERVAL: Duration = Duration::from_secs(3);
const REMOTE_WAIT_CHUNK_MS: u64 = 25_000;
const MAX_CONSECUTIVE_DEFECTS: u32 = 4;

struct RunningHub {
    settings: HubSettings,
    stop: CancellationToken,
    handle: JoinHandle<()>,
}

/// Background actor maintaining the reverse-bridge hub and following open remote subagent tasks.
pub struct SubagentSupervisor {
    stop: CancellationToken,
    handle: Mutex<Option<JoinHandle<()>>>,
    subagents: Arc<Subagents>,
}

impl SubagentSupervisor {
    /// Start supervising `[subagents]` hub listeners and open remote tasks for `kernel`.
    pub fn start(kernel: Arc<Kernel>, subagents: Arc<Subagents>, clock: Arc<dyn Clock>) -> Self {
        let stop = CancellationToken::new();
        let stop_loop = stop.clone();
        let subagents_loop = subagents.clone();
        let wake = subagents.wake_handle();
        let handle = tokio::spawn(async move {
            let mut active_hub: Option<RunningHub> = None;
            let active_keys: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
            let mut followers = JoinSet::new();
            let mut interval = tokio::time::interval(SWEEP_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                reconcile_hub(&subagents_loop, &mut active_hub).await;
                spawn_missing_followers(
                    &kernel,
                    &subagents_loop,
                    &clock,
                    &active_keys,
                    &mut followers,
                    &stop_loop,
                )
                .await;
                tokio::select! {
                    biased;
                    () = stop_loop.cancelled() => break,
                    Some(_) = followers.join_next(), if !followers.is_empty() => {}
                    () = wake.notified() => {}
                    _ = interval.tick() => {}
                }
            }
            stop_hub(&subagents_loop, &mut active_hub).await;
            while followers.join_next().await.is_some() {}
        });
        Self {
            stop,
            handle: Mutex::new(Some(handle)),
            subagents,
        }
    }

    /// Bound address of the reverse-bridge HTTP hub when active (useful when configured as `:0`).
    pub fn hub_local_addr(&self) -> Option<SocketAddr> {
        self.subagents.hub_state().0
    }

    /// Latest diagnostic reason when `[subagents.hub]` is configured yet inactive.
    pub fn hub_problem(&self) -> Option<String> {
        self.subagents.hub_state().1
    }

    /// Stop all followers and the bridge hub listener cleanly.
    pub async fn shutdown(&self) -> Result<(), SubagentError> {
        self.stop.cancel();
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(handle) = handle {
            handle
                .await
                .map_err(|e| SubagentError::Supervisor(e.to_string()))?;
        }
        Ok(())
    }
}

impl Drop for SubagentSupervisor {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn reconcile_hub(subagents: &Subagents, active: &mut Option<RunningHub>) {
    let desired = subagents
        .current_settings()
        .ok()
        .filter(|s| s.enabled)
        .and_then(|s| s.hub.clone());
    let unchanged = match (active.as_ref(), &desired) {
        (None, None) => true,
        (Some(running), Some(want)) => running.settings == *want,
        _ => false,
    };
    if unchanged {
        return;
    }
    stop_hub(subagents, active).await;
    let Some(hub) = desired else { return };
    let Ok(token) = std::env::var(&hub.token_env) else {
        let msg = format!(
            "subagents.hub token_env `{}` is unset; hub listener inactive",
            hub.token_env
        );
        tracing::warn!(%msg);
        subagents.set_hub_state(None, Some(msg));
        return;
    };
    if token.trim().is_empty() {
        let msg = format!(
            "subagents.hub token_env `{}` is empty; hub listener inactive",
            hub.token_env
        );
        tracing::warn!(%msg);
        subagents.set_hub_state(None, Some(msg));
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
            subagents.set_hub_state(Some(bound_addr), None);
            *active = Some(RunningHub {
                settings: hub,
                stop: hub_stop,
                handle,
            });
        }
        Err(err) => {
            let msg = format!("failed to bind subagents.hub at {}: {err}", hub.listen);
            tracing::warn!(%msg);
            subagents.set_hub_state(None, Some(msg));
        }
    }
}

async fn stop_hub(subagents: &Subagents, active: &mut Option<RunningHub>) {
    subagents.set_hub_state(None, None);
    if let Some(running) = active.take() {
        running.stop.cancel();
        let _ = running.handle.await;
    }
}

async fn spawn_missing_followers(
    kernel: &Arc<Kernel>,
    subagents: &Arc<Subagents>,
    clock: &Arc<dyn Clock>,
    active: &Arc<Mutex<HashSet<String>>>,
    followers: &mut JoinSet<()>,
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
        let (kernel, subagents, clock, active, stop) = (
            kernel.clone(),
            subagents.clone(),
            clock.clone(),
            active.clone(),
            stop.clone(),
        );
        followers.spawn(async move {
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
        match poll_remote_settlement(subagents, &current, REMOTE_WAIT_CHUNK_MS, stop).await {
            Ok(None) => {
                defects = 0;
                backoff = Duration::from_secs(2);
            }
            Ok(Some((status, summary, link))) => {
                if let Ok((Some(settled), true)) = subagents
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
                if stop.is_cancelled() {
                    return;
                }
                defects += 1;
                if fatal || defects >= MAX_CONSECUTIVE_DEFECTS {
                    if let Ok((Some(settled), true)) = subagents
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

async fn deliver_report(
    kernel: &Kernel,
    subagents: &Subagents,
    clock: &dyn Clock,
    task: &SubagentTask,
) -> Result<(), SubagentError> {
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
        id: EventId::subagent_report(task.parent_session_id, &task.task_id, task.run_seq),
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
        .map_err(|e| SubagentError::Supervisor(format!("deliver subagent report: {e}")))?;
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
