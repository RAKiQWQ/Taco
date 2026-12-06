//! Integration tests for proactive T3 Code `/mcp` orchestration over IPv6 and `taco bridge`.
#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use crate::support::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use taco_core::*;
use taco_host::{
    BridgeWorkerConfig, DelegationMode, InstructionsContextSource, Skills, SubagentSettings,
    SubagentSupervisor, Subagents, run_bridge_worker, subagent_tool_specs, subagent_tools,
};
use taco_kernel::{CallContext, ContextQuery, ContextSource, Kernel, KernelDeps, Store};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct MockT3State {
    sessions: Vec<String>,
    launched: Vec<Value>,
    sent: Vec<Value>,
    interrupted: Vec<Value>,
    poll_counts: HashMap<String, u32>,
}

async fn spawn_ipv6_mock_t3(
    expected_token: &str,
) -> (SocketAddr, Arc<Mutex<MockT3State>>, CancellationToken) {
    let listener = match TcpListener::bind("[::1]:0").await {
        Ok(l) => l,
        Err(_) => TcpListener::bind("127.0.0.1:0").await.unwrap(),
    };
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(MockT3State::default()));
    let stop = CancellationToken::new();
    let stop_loop = stop.clone();
    let state_loop = state.clone();
    let tok = expected_token.to_owned();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = stop_loop.cancelled() => return,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let st = state_loop.clone();
                    let t = tok.clone();
                    tokio::spawn(async move {
                        handle_mock_t3_conn(stream, &t, &st).await;
                    });
                }
            }
        }
    });
    (addr, state, stop)
}

async fn handle_mock_t3_conn(mut stream: TcpStream, token: &str, state: &Mutex<MockT3State>) {
    let mut buf = vec![0_u8; 65_536];
    let Ok(n) = stream.read(&mut buf).await else {
        return;
    };
    if n == 0 {
        return;
    }
    let raw = String::from_utf8_lossy(&buf[..n]);
    let Some((head, body)) = raw.split_once("\r\n\r\n") else {
        return;
    };
    let head_lower = head.to_ascii_lowercase();
    if !head_lower.contains(&format!(
        "authorization: bearer {}",
        token.to_ascii_lowercase()
    )) {
        let _ = stream
            .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 12\r\n\r\nunauthorized")
            .await;
        return;
    }
    let Ok(rpc) = serde_json::from_str::<Value>(body.trim_matches(char::from(0))) else {
        return;
    };
    let method = rpc.get("method").and_then(Value::as_str).unwrap_or("");
    if method == "initialize" {
        let sid = format!("mcp-sess-{}", state.lock().unwrap().sessions.len() + 1);
        state.lock().unwrap().sessions.push(sid.clone());
        let resp_body = json!({
            "jsonrpc": "2.0",
            "id": 0,
            "result": {
                "protocolVersion": "2025-06-18",
                "serverInfo": { "name": "mock-t3-code", "version": "0.1.14" },
                "capabilities": { "tools": {} }
            }
        })
        .to_string();
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{resp_body}",
            resp_body.len()
        );
        let _ = stream.write_all(reply.as_bytes()).await;
        return;
    }
    if method == "notifications/initialized" {
        let _ = stream
            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n")
            .await;
        return;
    }
    let tool = rpc
        .pointer("/params/name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let args = rpc
        .pointer("/params/arguments")
        .cloned()
        .unwrap_or_default();
    let structured = dispatch_mock_tool(tool, args, state);
    let sse = format!(
        "event: message\ndata: {}\n\n",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "content": [{ "type": "text", "text": structured.to_string() }],
                "structuredContent": structured
            }
        })
    );
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{sse}",
        sse.len()
    );
    let _ = stream.write_all(reply.as_bytes()).await;
}

fn dispatch_mock_tool(tool: &str, args: Value, state: &Mutex<MockT3State>) -> Value {
    let mut guard = state.lock().unwrap();
    match tool {
        "orchestrator_capabilities" => json!({
            "runtimeMode": "full-access",
            "providers": [{ "providerInstanceId": "codex", "models": [{ "id": "swe-2-1" }] }]
        }),
        "t3_project_list" => json!({
            "projects": [{ "id": "proj-taco", "name": "Taco", "workspaceRoot": "/work/Taco" }]
        }),
        "t3_thread_launch" => {
            let idx = guard.launched.len() + 1;
            guard.launched.push(args);
            let tid = format!("thr-{idx}");
            json!({
                "threadId": tid,
                "link": format!("t3-thread://v2/env-edge/{tid}")
            })
        }
        "t3_thread_send" => {
            guard.sent.push(args);
            json!({ "status": "queued" })
        }
        "t3_thread_wait" => {
            let tid = args
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or("thr-1")
                .to_owned();
            let count = guard.poll_counts.entry(tid).or_insert(0);
            *count += 1;
            if *count == 1 {
                json!({ "timedOut": true, "status": "running" })
            } else {
                json!({ "timedOut": false, "status": "completed" })
            }
        }
        "t3_thread_read" => {
            let tid = args
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or("thr-1");
            json!({
                "threadId": tid,
                "link": format!("t3-thread://v2/env-edge/{tid}"),
                "items": [{
                    "role": "assistant",
                    "text": format!("Implemented fix & passed cargo test on {tid}.")
                }]
            })
        }
        "t3_thread_interrupt" => {
            guard.interrupted.push(args);
            json!({ "interrupted": true })
        }
        _ => json!({}),
    }
}

fn unwrap_ok(outcome: Outcome) -> Value {
    match outcome {
        Outcome::Ok { value, .. } => value,
        other => Option::<Value>::None
            .ok_or_else(|| format!("{other:?}"))
            .unwrap(),
    }
}

#[test]
fn parses_ipv6_direct_and_bridge_subagent_settings() {
    let doc = json!({
        "subagents": {
            "mode": "proactive",
            "max_concurrent": 6,
            "hub": {
                "listen": "[::1]:0",
                "token_env": "CARGO_PKG_NAME"
            },
            "peers": {
                "ipv6-box": {
                    "kind": "t3-mcp",
                    "url": "http://[2001:db8::42]:3773",
                    "token_env": "CARGO_PKG_NAME",
                    "default_project_id": "proj-1",
                    "runtime_mode": "full-access"
                },
                "laptop-bridge": {
                    "kind": "t3-bridge"
                }
            }
        }
    });
    let parsed = SubagentSettings::from_document(&doc).unwrap();
    assert!(parsed.enabled);
    assert_eq!(parsed.mode, DelegationMode::Proactive);
    assert_eq!(parsed.max_concurrent, 6);
    assert_eq!(parsed.peers.len(), 2);
}

#[tokio::test]
async fn ipv6_direct_and_reverse_bridge_dispatch_and_wake_parent_session() {
    let token_val = env!("CARGO_PKG_NAME");
    let (t3_addr, t3_state, stop_t3) = spawn_ipv6_mock_t3(token_val).await;
    let t3_url = if t3_addr.is_ipv6() {
        format!("http://[::1]:{}", t3_addr.port())
    } else {
        format!("http://127.0.0.1:{}", t3_addr.port())
    };
    run_end_to_end_orchestration(&t3_url, "CARGO_PKG_NAME", token_val, &t3_state).await;
    stop_t3.cancel();
}

async fn run_end_to_end_orchestration(
    t3_url: &str,
    env_key: &str,
    token_val: &str,
    t3_state: &Arc<Mutex<MockT3State>>,
) {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = configuration();
    doc["subagents"] = json!({
        "mode": "proactive",
        "max_concurrent": 4,
        "hub": {
            "listen": "[::1]:0",
            "token_env": env_key
        },
        "peers": {
            "ipv6-direct": {
                "kind": "t3-mcp",
                "url": t3_url,
                "token_env": env_key,
                "default_project_id": "proj-taco"
            },
            "nat-laptop": {
                "kind": "t3-bridge",
                "default_project_id": "proj-taco"
            }
        }
    });
    prepare_home(dir.path(), &doc).await;

    let provider = ScriptedProvider::new(vec![
        reply("ready"),
        reply("Synthesized remote subagent report!"),
    ]);
    let store = Arc::new(open_store(dir.path()).await);
    let node = store.node().await.unwrap().id;
    let runtime = factory_runtime(fixture(provider.clone(), provider.clone()));
    let mut reg_deps = registry_deps(store.clone(), runtime, FACTORY_BYTES);
    reg_deps
        .host_tool_names
        .extend(subagent_tool_specs().unwrap().into_iter().map(|s| s.name));
    let (development, registry) = open_home(dir.path(), store.clone(), reg_deps, doc).await;

    let clock = Arc::new(taco_host::SystemClock);
    let subagents = Subagents::open(
        dir.path().join("subagents.db"),
        registry.clone(),
        clock.clone(),
    )
    .await
    .unwrap();
    let skills = Skills::new(dir.path().join("skills"));
    let ctx_source = InstructionsContextSource::owner_with_skills_and_subagents(
        dir.path().join("AGENTS.md"),
        skills,
        subagents.clone(),
    );

    let mut kdeps: KernelDeps =
        kernel_deps(dir.path(), store.clone(), registry, None, Some(development)).await;
    kdeps
        .tools
        .extend(subagent_tools(subagents.clone()).unwrap());
    let kernel = Arc::new(Kernel::start(kdeps).await.unwrap());
    let supervisor = SubagentSupervisor::start(kernel.clone(), subagents.clone(), clock);

    let stop_bridge = attach_bridge_worker(&supervisor, t3_url, token_val).await;

    let main_rec = kernel.open_session("main").await.unwrap();
    let mut rx = kernel.subscribe(main_rec.id).await.unwrap();
    kernel
        .submit(main_rec.id, EventId::new(), "boot session".into(), vec![])
        .await
        .unwrap();
    let _ = finish(&mut rx).await;

    let contributed = ctx_source
        .contribute(&ContextQuery {
            session: main_rec.clone(),
            latest_event: None,
            new_input: true,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap()
        .unwrap();
    assert!(contributed.contains("Proactive multi-agent delegation is **active**"));
    assert!(contributed.contains("`nat-laptop` (reverse-bridge `online`"));

    assert_peer_probe_and_async_wakeup(
        &subagents,
        main_rec.id,
        node,
        dir.path(),
        t3_state,
        &mut rx,
    )
    .await;

    stop_bridge.cancel();
    supervisor.shutdown().await.unwrap();
}

async fn assert_peer_probe_and_async_wakeup(
    subagents: &Arc<Subagents>,
    session_id: SessionId,
    node: NodeId,
    root: &std::path::Path,
    t3_state: &Arc<Mutex<MockT3State>>,
    rx: &mut tokio::sync::broadcast::Receiver<Entry>,
) {
    let tools = subagent_tools(subagents.clone()).unwrap();
    let call_ctx = || CallContext {
        session: session_id,
        working_dir: WorkingDir::new(node, root.to_path_buf()).unwrap(),
        call: CallId::new(),
        cancel: CancellationToken::new(),
        result_budget: 65_536,
    };

    let peers_val = unwrap_ok(
        tools[0]
            .call(
                call_ctx(),
                serde_json::from_value(json!({ "peer": "ipv6-direct" })).unwrap(),
            )
            .await,
    );
    assert_eq!(peers_val["projects"]["projects"][0]["id"], "proj-taco");

    let spawn_val = unwrap_ok(
        tools[1]
            .call(
                call_ctx(),
                serde_json::from_value(json!({
                    "peer": "nat-laptop",
                    "title": "Fix parser bug in worktree",
                    "role": "implementation",
                    "isolation": "worktree",
                    "branch": "fix/parser",
                    "base_ref": "HEAD",
                    "task": "Fix parser bug and run cargo test.",
                    "wait": false
                }))
                .unwrap(),
            )
            .await,
    );
    assert_eq!(spawn_val["status"], "running");
    assert_eq!(
        t3_state.lock().unwrap().launched[0]["workspaceStrategy"]["type"],
        "worktree"
    );

    let entries = tokio::time::timeout(Duration::from_secs(10), finish(rx))
        .await
        .unwrap();
    assert!(entries.iter().any(|e| matches!(
        &e.body,
        EntryBody::EventConsumed {
            event: Event {
                body: EventBody::Pulse { cycle: PulseKind::Subagent, text },
                ..
            }
        } if text.contains("t3-thread://v2/env-edge/thr-1")
            && text.contains("Implemented fix & passed cargo test")
    )));
}

async fn attach_bridge_worker(
    supervisor: &SubagentSupervisor,
    t3_url: &str,
    token_val: &str,
) -> CancellationToken {
    let hub_addr = wait_for_hub(supervisor).await;
    let hub_url = if hub_addr.is_ipv6() {
        format!("http://[::1]:{}", hub_addr.port())
    } else {
        format!("http://127.0.0.1:{}", hub_addr.port())
    };
    let stop_bridge = CancellationToken::new();
    let stop_bridge_bg = stop_bridge.clone();
    let t3_target = t3_url.to_owned();
    let tok_owned = token_val.to_owned();
    tokio::spawn(async move {
        let _ = run_bridge_worker(
            BridgeWorkerConfig {
                hub_url,
                peer: "nat-laptop".into(),
                bridge_token: tok_owned.clone(),
                target_url: t3_target,
                target_token: Some(tok_owned),
            },
            stop_bridge_bg,
        )
        .await;
    });
    tokio::time::sleep(Duration::from_millis(120)).await;
    stop_bridge
}

async fn wait_for_hub(supervisor: &SubagentSupervisor) -> SocketAddr {
    for _ in 0..50 {
        if let Some(addr) = supervisor.hub_local_addr() {
            return addr;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    supervisor.hub_local_addr().unwrap()
}
