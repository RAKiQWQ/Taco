//! Host tool handlers for proactive remote T3 Code subagent orchestration.
mod control;
mod specs;

pub use specs::{
    SUBAGENT_CANCEL_TOOL, SUBAGENT_INSPECT_TOOL, SUBAGENT_PEERS_TOOL, SUBAGENT_SEND_TOOL,
    SUBAGENT_SPAWN_TOOL, SUBAGENT_WAIT_TOOL, subagent_tool_specs,
};

use super::{
    Subagents,
    mcp::SenderThread,
    settings::{PeerSettings, PeerTransport},
    store::{NewSubagentTask, SubagentTask},
};
use crate::tools::failure::failure;
use async_trait::async_trait;
use control::{handle_cancel, handle_inspect, handle_wait, into_outcome, wait_one};
use serde_json::{Map, Value, json};
use specs::{PeersArgs, SendArgs, SpawnArgs};
use std::sync::Arc;
use taco_core::{Failure, NativeCode, Outcome, SchemaError, ToolSpec, code, parse_arguments};
use taco_kernel::{CallContext, Tool};

/// Construct the six native subagent orchestration tools bound to `subagents`.
pub fn subagent_tools(subagents: Arc<Subagents>) -> Result<Vec<Arc<dyn Tool>>, SchemaError> {
    let specs = subagent_tool_specs()?;
    let kinds = [
        ToolKind::Peers,
        ToolKind::Spawn,
        ToolKind::Send,
        ToolKind::Wait,
        ToolKind::Inspect,
        ToolKind::Cancel,
    ];
    Ok(specs
        .into_iter()
        .zip(kinds)
        .map(|(spec, kind)| {
            Arc::new(SubagentTool {
                spec,
                kind,
                subagents: subagents.clone(),
            }) as Arc<dyn Tool>
        })
        .collect())
}

#[derive(Clone, Copy)]
enum ToolKind {
    Peers,
    Spawn,
    Send,
    Wait,
    Inspect,
    Cancel,
}

struct SubagentTool {
    spec: ToolSpec,
    kind: ToolKind,
    subagents: Arc<Subagents>,
}

#[async_trait]
impl Tool for SubagentTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn code(&self) -> NativeCode {
        NativeCode {
            name: "host-subagents".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    async fn call(&self, ctx: CallContext, arguments: Map<String, Value>) -> Outcome {
        let result = match self.kind {
            ToolKind::Peers => handle_peers(&self.subagents, &ctx, arguments).await,
            ToolKind::Spawn => handle_spawn(&self.subagents, &ctx, arguments).await,
            ToolKind::Send => handle_send(&self.subagents, &ctx, arguments).await,
            ToolKind::Wait => handle_wait(&self.subagents, &ctx, arguments).await,
            ToolKind::Inspect => handle_inspect(&self.subagents, &ctx, arguments).await,
            ToolKind::Cancel => handle_cancel(&self.subagents, &ctx, arguments).await,
        };
        into_outcome(result)
    }
}

pub(super) fn sender_from(ctx: &CallContext) -> SenderThread {
    SenderThread {
        session_id: ctx.session.to_string(),
        session_name: ctx.session.to_string(),
    }
}

pub(super) fn require_peer(subagents: &Subagents, name: &str) -> Result<PeerSettings, Failure> {
    let settings = subagents
        .current_settings()
        .map_err(|e| failure(code::PLUGIN_REJECTED, e.to_string()))?;
    if !settings.enabled {
        return Err(failure(
            code::TOOL_REFUSED,
            "`[subagents]` is not enabled in `config.toml`",
        ));
    }
    settings.peers.get(name).cloned().ok_or_else(|| {
        failure(
            code::TOOL_INVALID_ARGUMENTS,
            format!("unknown peer `{name}` (call `subagent_peers` to list configured peers)"),
        )
    })
}

pub(super) async fn require_owned_task(
    subagents: &Subagents,
    ctx: &CallContext,
    task_id: &str,
) -> Result<SubagentTask, Failure> {
    let task = subagents
        .store()
        .get(task_id)
        .await
        .map_err(|e| failure(code::TOOL_FAILED, e))?
        .ok_or_else(|| {
            failure(
                code::TOOL_INVALID_ARGUMENTS,
                format!("unknown subagent task `{task_id}`"),
            )
        })?;
    if task.parent_session_id != ctx.session {
        return Err(failure(
            code::TOOL_REFUSED,
            format!("subagent task `{task_id}` belongs to another Session"),
        ));
    }
    Ok(task)
}

async fn handle_peers(
    subagents: &Subagents,
    ctx: &CallContext,
    arguments: Map<String, Value>,
) -> Result<Value, Failure> {
    let args: PeersArgs = parse_arguments(arguments)?;
    let settings = subagents
        .current_settings()
        .map_err(|e| failure(code::PLUGIN_REJECTED, e.to_string()))?;
    if let Some(name) = args.peer {
        let peer = require_peer(subagents, &name)?;
        let sender = sender_from(ctx);
        let caps = subagents
            .mcp()
            .call_tool(&peer, Some(&sender), "orchestrator_capabilities", json!({}))
            .await
            .map_err(|e| failure(code::TOOL_FAILED, e.to_string()))?;
        let projects = subagents
            .mcp()
            .call_tool(
                &peer,
                Some(&sender),
                "t3_project_list",
                json!({ "limit": 25 }),
            )
            .await
            .unwrap_or_else(|e| json!({ "error": e.to_string() }));
        return Ok(json!({
            "peer": peer_descriptor(subagents, &peer),
            "capabilities": caps,
            "projects": projects,
        }));
    }
    let peers: Vec<Value> = settings
        .peers
        .values()
        .map(|p| peer_descriptor(subagents, p))
        .collect();
    Ok(json!({
        "enabled": settings.enabled,
        "mode": settings.mode,
        "max_concurrent": settings.max_concurrent,
        "peers": peers,
    }))
}

fn peer_descriptor(subagents: &Subagents, peer: &PeerSettings) -> Value {
    match &peer.transport {
        PeerTransport::Direct { url, .. } => json!({
            "name": peer.name,
            "kind": "t3-mcp",
            "url": url.url().as_str(),
            "default_project_id": peer.default_project_id,
            "default_provider": peer.default_provider,
            "default_model": peer.default_model,
            "runtime_mode": peer.runtime_mode,
            "interaction_mode": peer.interaction_mode,
        }),
        PeerTransport::Bridge => json!({
            "name": peer.name,
            "kind": "t3-bridge",
            "online": subagents.broker().is_peer_online(&peer.name),
            "default_project_id": peer.default_project_id,
            "default_provider": peer.default_provider,
            "default_model": peer.default_model,
            "runtime_mode": peer.runtime_mode,
            "interaction_mode": peer.interaction_mode,
        }),
    }
}

async fn handle_spawn(
    subagents: &Subagents,
    ctx: &CallContext,
    arguments: Map<String, Value>,
) -> Result<Value, Failure> {
    let args: SpawnArgs = parse_arguments(arguments)?;
    let settings = subagents
        .current_settings()
        .map_err(|e| failure(code::PLUGIN_REJECTED, e.to_string()))?;
    let peer = require_peer(subagents, &args.peer)?;
    let running = subagents
        .store()
        .count_running()
        .await
        .map_err(|e| failure(code::TOOL_FAILED, e))?;
    if running >= settings.max_concurrent {
        return Err(failure(
            code::TOOL_REFUSED,
            format!(
                "max_concurrent ({}) remote subagents reached; wait or cancel an open task first",
                settings.max_concurrent
            ),
        ));
    }
    let task_id = ulid::Ulid::generate().to_string();
    let launch_payload = build_launch_payload(&peer, &args, &task_id, ctx)?;
    let sender = sender_from(ctx);
    let launched = subagents
        .mcp()
        .call_tool(&peer, Some(&sender), "t3_thread_launch", launch_payload)
        .await
        .map_err(|e| failure(code::TOOL_FAILED, e.to_string()))?;
    let remote_thread_id = launched
        .get("threadId")
        .or_else(|| launched.pointer("/thread/id"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            failure(
                code::TOOL_FAILED,
                format!("`t3_thread_launch` omitted `threadId`: {launched}"),
            )
        })?
        .to_owned();
    let remote_link = launched
        .get("link")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let stored = subagents
        .store()
        .insert(NewSubagentTask {
            task_id: task_id.clone(),
            parent_session_id: ctx.session,
            parent_session_name: ctx.session.to_string(),
            peer: peer.name.clone(),
            remote_thread_id,
            remote_link,
            title: args.title,
            role: args.role,
        })
        .await
        .map_err(|e| failure(code::TOOL_FAILED, e))?;

    if args.wait.unwrap_or(false) {
        let timeout_ms = args.timeout_ms.unwrap_or(30_000).clamp(1_000, 45_000);
        let settled = wait_one(subagents, &stored, timeout_ms, true).await;
        subagents.notify_supervisor();
        return Ok(settled);
    }
    subagents.notify_supervisor();
    Ok(task_json(&stored))
}

fn build_launch_payload(
    peer: &PeerSettings,
    args: &SpawnArgs,
    task_id: &str,
    ctx: &CallContext,
) -> Result<Value, Failure> {
    let framed_message = match args
        .role
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
    {
        Some(role) => format!("[Subagent Role: {role}]\n\n{}", args.task),
        None => args.task.clone(),
    };
    let mut payload = Map::new();
    payload.insert("title".into(), Value::String(args.title.clone()));
    payload.insert("message".into(), Value::String(framed_message));
    payload.insert(
        "runtimeMode".into(),
        Value::String(peer.runtime_mode.clone()),
    );
    payload.insert(
        "interactionMode".into(),
        Value::String(peer.interaction_mode.clone()),
    );
    payload.insert(
        "clientRequestId".into(),
        Value::String(format!("taco:{}:{task_id}", ctx.session)),
    );
    let project_id = args
        .project_id
        .clone()
        .or_else(|| peer.default_project_id.clone());
    if let Some(pid) = project_id {
        payload.insert("projectId".into(), Value::String(pid));
        if let Some(iso) = args.isolation.as_deref() {
            let ws = match iso {
                "root" => json!({ "type": "root" }),
                "worktree" => {
                    let mut w = Map::new();
                    w.insert("type".into(), Value::String("worktree".into()));
                    if let Some(br) = &args.branch {
                        w.insert("branch".into(), Value::String(br.clone()));
                    }
                    if let Some(base) = &args.base_ref {
                        w.insert("baseRef".into(), Value::String(base.clone()));
                        w.insert("startFromOrigin".into(), Value::Bool(base.contains('/')));
                    }
                    Value::Object(w)
                }
                other => {
                    return Err(failure(
                        code::TOOL_INVALID_ARGUMENTS,
                        format!("invalid isolation `{other}` (expected `root` or `worktree`)"),
                    ));
                }
            };
            payload.insert("workspaceStrategy".into(), ws);
        }
    } else if args.scratch.unwrap_or(true) {
        payload.insert("scratch".into(), Value::Bool(true));
    }
    let provider = args
        .provider
        .clone()
        .or_else(|| peer.default_provider.clone());
    let model = args.model.clone().or_else(|| peer.default_model.clone());
    if let Some(m) = model {
        let mut sel = Map::new();
        sel.insert("model".into(), Value::String(m));
        if let Some(p) = provider {
            sel.insert("instanceId".into(), Value::String(p));
        }
        payload.insert("modelSelection".into(), Value::Object(sel));
    }
    Ok(Value::Object(payload))
}

async fn handle_send(
    subagents: &Subagents,
    ctx: &CallContext,
    arguments: Map<String, Value>,
) -> Result<Value, Failure> {
    let args: SendArgs = parse_arguments(arguments)?;
    let task = require_owned_task(subagents, ctx, &args.task_id).await?;
    let peer = require_peer(subagents, &task.peer)?;
    let mode = args.mode.unwrap_or_else(|| "auto".into());
    if !matches!(mode.as_str(), "auto" | "queue" | "steer" | "restart") {
        return Err(failure(
            code::TOOL_INVALID_ARGUMENTS,
            format!("invalid send mode `{mode}`"),
        ));
    }
    let sender = sender_from(ctx);
    let sent = subagents
        .mcp()
        .call_tool(
            &peer,
            Some(&sender),
            "t3_thread_send",
            json!({
                "threadId": task.remote_thread_id,
                "message": args.message,
                "mode": mode,
                "clientRequestId": format!("taco-send:{}:{}", task.task_id, ulid::Ulid::generate()),
            }),
        )
        .await
        .map_err(|e| failure(code::TOOL_FAILED, e.to_string()))?;
    let updated = subagents
        .store()
        .mark_followup_running(&task.task_id)
        .await
        .map_err(|e| failure(code::TOOL_FAILED, e))?
        .unwrap_or(task);
    subagents.notify_supervisor();
    Ok(json!({
        "task": task_json(&updated),
        "remote": sent,
    }))
}

pub(super) fn task_json(task: &SubagentTask) -> Value {
    json!({
        "task_id": task.task_id,
        "peer": task.peer,
        "remote_thread_id": task.remote_thread_id,
        "link": task.remote_link,
        "title": task.title,
        "role": task.role,
        "status": task.status,
        "run_seq": task.run_seq,
        "summary": task.summary,
        "updated_at": task.updated_at,
    })
}
