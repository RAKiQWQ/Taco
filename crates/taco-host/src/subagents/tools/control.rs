//! Wait, inspect, and cancel handlers for remote T3 Code subagent tasks.
use super::{
    require_owned_task, require_peer, sender_from,
    specs::{CancelArgs, InspectArgs, WaitArgs},
    task_json,
};
use crate::{
    subagents::{
        Subagents,
        store::{SubagentTask, TaskStatus},
        supervisor::poll_remote_settlement,
    },
    tools::failure::failure,
};
use futures_util::future::join_all;
use serde_json::{Map, Value, json};
use taco_core::{Failure, Outcome, code, parse_arguments};
use taco_kernel::CallContext;

pub(super) async fn handle_wait(
    subagents: &Subagents,
    ctx: &CallContext,
    arguments: Map<String, Value>,
) -> Result<Value, Failure> {
    let args: WaitArgs = parse_arguments(arguments)?;
    let timeout_ms = args.timeout_ms.unwrap_or(30_000).clamp(1_000, 45_000);
    let mut owned = Vec::with_capacity(args.task_ids.len());
    for id in &args.task_ids {
        owned.push(require_owned_task(subagents, ctx, id).await?);
    }
    let futures = owned
        .iter()
        .map(|task| wait_one(subagents, task, timeout_ms, true));
    let settled = join_all(futures).await;
    Ok(json!({ "tasks": settled }))
}

pub(super) async fn wait_one(
    subagents: &Subagents,
    task: &SubagentTask,
    timeout_ms: u64,
    suppress_async_notice: bool,
) -> Value {
    if task.status.is_terminal() {
        return task_json(task);
    }
    match poll_remote_settlement(subagents, task, timeout_ms).await {
        Ok(Some((status, summary, link))) => {
            if let Ok(Some(updated)) = subagents
                .store()
                .settle(
                    &task.task_id,
                    task.run_seq,
                    status,
                    summary,
                    link,
                    suppress_async_notice,
                )
                .await
            {
                return task_json(&updated);
            }
            task_json(task)
        }
        Ok(None) => json!({
            "task_id": task.task_id,
            "peer": task.peer,
            "remote_thread_id": task.remote_thread_id,
            "link": task.remote_link,
            "status": "running",
            "timed_out": true,
            "note": "Still running on the remote peer; background follower will deliver `<subagent_notification>` when complete.",
        }),
        Err((_, err)) => json!({
            "task_id": task.task_id,
            "peer": task.peer,
            "remote_thread_id": task.remote_thread_id,
            "status": "running",
            "transient_error": err,
        }),
    }
}

pub(super) async fn handle_inspect(
    subagents: &Subagents,
    ctx: &CallContext,
    arguments: Map<String, Value>,
) -> Result<Value, Failure> {
    let args: InspectArgs = parse_arguments(arguments)?;
    let limit = usize::try_from(args.limit.unwrap_or(10).clamp(1, 50)).unwrap_or(10);
    let Some(task_id) = args.task_id else {
        let tasks = subagents
            .store()
            .list_for_session(ctx.session, limit)
            .await
            .map_err(|e| failure(code::TOOL_FAILED, e))?;
        return Ok(json!({
            "tasks": tasks.iter().map(task_json).collect::<Vec<_>>()
        }));
    };
    let task = require_owned_task(subagents, ctx, &task_id).await?;
    let peer = require_peer(subagents, &task.peer)?;
    let view = args.view.unwrap_or_else(|| "messages".into());
    if !matches!(view.as_str(), "messages" | "activity") {
        return Err(failure(
            code::TOOL_INVALID_ARGUMENTS,
            format!("invalid view `{view}` (expected `messages` or `activity`)"),
        ));
    }
    let sender = sender_from(ctx);
    let thread = subagents
        .mcp()
        .call_tool(
            &peer,
            Some(&sender),
            "t3_thread_read",
            json!({
                "threadId": task.remote_thread_id,
                "view": view,
                "limit": limit,
                "maxCharsPerItem": 8000
            }),
        )
        .await
        .map_err(|e| failure(code::TOOL_FAILED, e.to_string()))?;
    Ok(json!({
        "task": task_json(&task),
        "remote_thread": thread,
    }))
}

pub(super) async fn handle_cancel(
    subagents: &Subagents,
    ctx: &CallContext,
    arguments: Map<String, Value>,
) -> Result<Value, Failure> {
    let args: CancelArgs = parse_arguments(arguments)?;
    let task = require_owned_task(subagents, ctx, &args.task_id).await?;
    if task.status.is_terminal() {
        return Ok(task_json(&task));
    }
    let peer = require_peer(subagents, &task.peer)?;
    let sender = sender_from(ctx);
    let remote = subagents
        .mcp()
        .call_tool(
            &peer,
            Some(&sender),
            "t3_thread_interrupt",
            json!({
                "threadId": task.remote_thread_id,
                "reason": args.reason.clone().unwrap_or_else(|| "cancelled by parent Taco session".into()),
                "stop": true
            }),
        )
        .await
        .unwrap_or_else(|e| json!({ "warning": e.to_string() }));
    let settled = subagents
        .store()
        .settle(
            &task.task_id,
            task.run_seq,
            TaskStatus::Cancelled,
            args.reason
                .unwrap_or_else(|| "Cancelled by parent Session.".into()),
            None,
            true,
        )
        .await
        .map_err(|e| failure(code::TOOL_FAILED, e))?
        .unwrap_or(task);
    Ok(json!({
        "task": task_json(&settled),
        "remote": remote,
    }))
}

pub(super) fn into_outcome(result: Result<Value, Failure>) -> Outcome {
    match result {
        Ok(value) => Outcome::Ok {
            value,
            images: Vec::new(),
            outgoing: None,
        },
        Err(failure) => Outcome::Failed { failure },
    }
}
