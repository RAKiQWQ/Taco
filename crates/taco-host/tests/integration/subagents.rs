//! Exercise Taco's remote orchestration against a T3 Code HTTP fixture.
#![expect(clippy::unwrap_used, reason = "test fixtures fail by panicking")]

use crate::support::*;
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use taco_core::*;
use taco_host::{
    BridgeWorkerConfig, BridgeWorkerError, InstructionsContextSource, Skills, SubagentSettings,
    SubagentSupervisor, Subagents, SystemClock, run_bridge_worker, subagent_tool_specs,
    subagent_tools,
    subagents::{BridgeBroker, T3McpClient, TaskStatus},
};
use taco_kernel::{CallContext, ContextQuery, ContextSource, Kernel, Store};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use wiremock::{
    Mock, MockServer, Request, ResponseTemplate,
    matchers::{body_partial_json, header, method, path},
};

const HUB_TOKEN_ENV: &str = "CARGO_PKG_NAME";
const EDGE_TOKEN: &str = "edge-test-token";

fn initialize_mcp(session: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("Mcp-Session-Id", session)
        .set_body_json(json!({
            "jsonrpc": "2.0",
            "id": 0,
            "result": {
                "protocolVersion": "2025-06-18",
                "serverInfo": { "name": "T3 Code fixture", "version": "0.1.14" },
                "capabilities": { "tools": {} }
            }
        }))
}

fn rpc_result(request: &Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": request["id"],
        "result": { "structuredContent": result }
    })
}

async fn t3_peer(direct_token: &str) -> MockServer {
    let listener = TcpListener::bind("[::1]:0").unwrap();
    let server = MockServer::builder().listener(listener).start().await;
    Mock::given(path("/mcp"))
        .and(header("authorization", format!("Bearer {EDGE_TOKEN}")))
        .and(body_partial_json(json!({
            "method": "tools/call",
            "params": { "name": "t3_thread_wait" }
        })))
        .respond_with(|request: &Request| {
            let rpc = request.body_json::<Value>().unwrap();
            ResponseTemplate::new(200).set_body_json(rpc_result(
                &rpc,
                json!({"timedOut": true, "status": "running"}),
            ))
        })
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&server)
        .await;
    for (token, session) in [(direct_token, "direct"), (EDGE_TOKEN, "bridge")] {
        Mock::given(method("POST"))
            .and(path("/mcp"))
            .and(header("authorization", format!("Bearer {token}")))
            .respond_with(move |request: &Request| {
                let rpc: Value = request.body_json().unwrap();
                match rpc["method"].as_str() {
                    Some("initialize") => initialize_mcp(session),
                    Some("notifications/initialized") => ResponseTemplate::new(202),
                    Some("tools/call") => respond_to_tool(&rpc),
                    _ => ResponseTemplate::new(400),
                }
            })
            .mount(&server)
            .await;
    }
    server
}

fn respond_to_tool(rpc: &Value) -> ResponseTemplate {
    let result = match rpc.pointer("/params/name").and_then(Value::as_str) {
        Some("orchestrator_capabilities") => json!({
            "providers": [{ "providerInstanceId": "opencode" }]
        }),
        Some("t3_project_list") => json!({
            "projects": [{ "id": "project-taco", "name": "Taco" }]
        }),
        Some("t3_thread_launch") => json!({
            "threadId": "thread-code",
            "link": "t3-thread://v2/edge/thread-code"
        }),
        Some("t3_thread_wait") => json!({ "timedOut": false, "status": "completed" }),
        Some("t3_thread_read") => json!({
            "link": "t3-thread://v2/edge/thread-code",
            "items": [{ "role": "assistant", "text": "Implemented the fix and passed cargo test." }]
        }),
        _ => return ResponseTemplate::new(400),
    };
    let event = rpc_result(rpc, result);
    ResponseTemplate::new(200).set_body_raw(
        format!("event: message\ndata: {event}\n\n"),
        "text/event-stream",
    )
}

#[tokio::test]
async fn ipv6_discovery_and_open_code_worktree_dispatch_wake_the_parent_session() {
    // xtask runs the test harness with its own Cargo package environment.
    let hub_token = std::env::var(HUB_TOKEN_ENV).unwrap();
    let server = t3_peer(&hub_token).await;
    let dir = tempfile::tempdir().unwrap();
    let mut doc = configuration();
    doc["subagents"] = json!({
        "mode": "proactive",
        "hub": { "listen": "[::1]:0", "token_env": HUB_TOKEN_ENV },
        "peers": {
            "direct": {
                "kind": "t3-mcp",
                "url": server.uri(),
                "token_env": HUB_TOKEN_ENV
            },
            "workstation": {
                "kind": "t3-bridge",
                "default_project_id": "project-taco",
                "default_provider": "opencode",
                "default_model": "opencode/deepseek-v4.1-flash-free"
            }
        }
    });
    prepare_home(dir.path(), &doc).await;

    let provider = ScriptedProvider::new(vec![
        calls(vec![call("subagent_peers", r#"{"peer":"direct"}"#)]),
        calls(vec![call(
            "subagent_spawn",
            r#"{"peer":"workstation","title":"Fix parser","task":"Fix parser and run cargo test.","isolation":"worktree","branch":"fix/parser"}"#,
        )]),
        reply("Dispatched the fix."),
        reply("The remote tests passed."),
    ]);
    let store = Arc::new(open_store(dir.path()).await);
    let runtime = factory_runtime(fixture(provider.clone(), provider));
    let mut reg_deps = registry_deps(store.clone(), runtime, FACTORY_BYTES);
    reg_deps
        .host_tool_names
        .extend(subagent_tool_specs().unwrap().into_iter().map(|s| s.name));
    let (development, registry) = open_home(dir.path(), store.clone(), reg_deps, doc).await;
    let clock = Arc::new(SystemClock);
    let subagents = Subagents::open(
        dir.path().join("subagents.db"),
        registry.clone(),
        store.clone(),
        clock.clone(),
    )
    .await
    .unwrap();
    let owner = Arc::new(InstructionsContextSource::owner_with_skills_and_subagents(
        dir.path().join("AGENTS.md"),
        Skills::new(dir.path().join("skills")),
        subagents.clone(),
    ));
    let policy_offline = subagents.policy_markdown().unwrap();
    let mut deps = kernel_deps(dir.path(), store, registry, None, Some(development)).await;
    deps.owner_instructions = owner.clone();
    deps.tools
        .extend(subagent_tools(subagents.clone()).unwrap());
    let kernel = Arc::new(Kernel::start(deps).await.unwrap());
    let supervisor = SubagentSupervisor::start(kernel.clone(), subagents.clone(), clock);
    let (stop, worker) =
        start_bridge_worker(&supervisor, subagents.broker(), hub_token, server.uri()).await;

    let parent = kernel.open_session("main").await.unwrap();
    let policy_online = owner
        .contribute(&ContextQuery {
            session: parent.clone(),
            latest_event: None,
            new_input: true,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(policy_offline, policy_online);
    assert!(policy_online.contains("`workstation` (reverse-bridge"));
    let mut rx = kernel.subscribe(parent.id).await.unwrap();
    kernel
        .submit(
            parent.id,
            EventId::new(),
            "Coordinate the parser fix.".into(),
            vec![],
        )
        .await
        .unwrap();
    let entries = finish(&mut rx).await;
    // A fast peer can finish before Taco closes the Run that launched it.
    if !entries.iter().any(is_subagent_report) {
        assert!(finish(&mut rx).await.iter().any(is_subagent_report));
    }
    assert_dispatch(&entries, &server, parent.id).await;

    stop.cancel();
    worker.await.unwrap().unwrap();
    supervisor.shutdown().await.unwrap();
    kernel.shutdown().await.unwrap();
}

async fn start_bridge_worker(
    supervisor: &SubagentSupervisor,
    broker: &BridgeBroker,
    hub_token: String,
    target_url: String,
) -> (CancellationToken, JoinHandle<Result<(), BridgeWorkerError>>) {
    let hub_addr = wait_for(|| supervisor.hub_local_addr()).await;
    let stop = CancellationToken::new();
    let worker = tokio::spawn(run_bridge_worker(
        BridgeWorkerConfig {
            hub_url: format!("http://{hub_addr}"),
            peer: "workstation".into(),
            bridge_token: hub_token,
            target_url,
            target_token: Some(EDGE_TOKEN.into()),
        },
        stop.clone(),
    ));
    wait_for(|| broker.is_peer_online("workstation").then_some(())).await;
    (stop, worker)
}

fn is_subagent_report(entry: &Entry) -> bool {
    matches!(
        &entry.body,
        EntryBody::EventConsumed { event: Event {
            body: EventBody::Pulse { cycle: PulseKind::Subagent, text },
            ..
        } } if text.contains("t3-thread://v2/edge/thread-code")
            && text.contains("Implemented the fix and passed cargo test.")
    )
}

async fn assert_dispatch(entries: &[Entry], server: &MockServer, parent: SessionId) {
    let results: Vec<Value> = entries
        .iter()
        .filter_map(|entry| match &entry.body {
            EntryBody::ToolCallSettled {
                outcome: Settlement::Ok,
                content,
                ..
            } => serde_json::from_str(content).ok(),
            _ => None,
        })
        .collect();
    assert!(
        results
            .iter()
            .any(|result| result["projects"]["projects"][0]["id"] == "project-taco")
    );
    assert!(
        results
            .iter()
            .any(|result| result["remote_thread_id"] == "thread-code")
    );

    let requests = server.received_requests().await.unwrap();
    let waits = requests
        .iter()
        .filter(|request| {
            request.body_json::<Value>().unwrap()["params"]["name"] == "t3_thread_wait"
        })
        .count();
    assert_eq!(
        waits, 2,
        "the follower must wait again after the first timeout"
    );
    let launch = requests
        .iter()
        .find(|request| {
            request
                .body_json::<Value>()
                .unwrap()
                .pointer("/params/name")
                == Some(&json!("t3_thread_launch"))
        })
        .unwrap();
    assert_eq!(
        launch.body_json::<Value>().unwrap()["params"]["arguments"]["workspaceStrategy"],
        json!({"type": "worktree", "branch": "fix/parser"})
    );
    assert_eq!(
        launch.body_json::<Value>().unwrap()["params"]["arguments"]["modelSelection"],
        json!({"instanceId": "opencode", "model": "opencode/deepseek-v4.1-flash-free"})
    );
    assert_eq!(
        launch.headers["authorization"],
        format!("Bearer {EDGE_TOKEN}")
    );
    assert_eq!(
        launch.headers["t3-sender-thread"],
        format!("taco/{parent}/main")
    );
}

async fn wait_for<T>(mut read: impl FnMut() -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(value) = read() {
                return value;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn mcp_reopens_an_expired_session_before_repeating_the_call() {
    let server = MockServer::start().await;
    let sessions = AtomicUsize::new(0);
    Mock::given(path("/mcp"))
        .and(body_partial_json(json!({"method": "initialize"})))
        .respond_with(move |_: &Request| {
            let index = sessions.fetch_add(1, Ordering::Relaxed);
            initialize_mcp(if index == 0 { "expired" } else { "fresh" })
        })
        .expect(2)
        .mount(&server)
        .await;
    for session in ["expired", "fresh"] {
        Mock::given(path("/mcp"))
            .and(header("mcp-session-id", session))
            .and(body_partial_json(
                json!({"method": "notifications/initialized"}),
            ))
            .respond_with(ResponseTemplate::new(202))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/mcp"))
            .and(header("mcp-session-id", session))
            .and(body_partial_json(json!({
                "method": "tools/call",
                "params": {"name": "t3_project_list"}
            })))
            .respond_with(move |request: &Request| {
                if session == "expired" {
                    ResponseTemplate::new(404)
                } else {
                    respond_to_tool(&request.body_json::<Value>().unwrap())
                }
            })
            .expect(1)
            .mount(&server)
            .await;
    }

    let settings = SubagentSettings::from_document(&json!({
        "subagents": { "peers": { "peer": { "url": server.uri() } } }
    }))
    .unwrap();
    let mcp = T3McpClient::new(BridgeBroker::new()).unwrap();
    let result = mcp
        .call_tool(
            &settings.peers["peer"],
            None,
            "t3_project_list",
            json!({}),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(result["projects"][0]["id"], "project-taco");
}

#[tokio::test]
async fn oauth_pairing_code_exchanges_once_under_concurrent_calls() {
    let server = MockServer::start().await;
    let minted = "minted-mcp-oauth-token";
    Mock::given(path("/oauth/mcp/register"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "client_id": "taco-c1" })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/oauth/mcp/decision"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "redirectTo": "http://127.0.0.1:19876/callback?code=auth-code-1&state=taco"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/oauth/mcp/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "access_token": minted })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/mcp"))
        .respond_with(move |req: &Request| {
            let auth = req
                .headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if auth != format!("Bearer {minted}") {
                return ResponseTemplate::new(401)
                    .set_body_json(json!({ "error": "invalid_mcp_credential" }));
            }
            let rpc: Value = req.body_json().unwrap();
            match rpc["method"].as_str() {
                Some("initialize") => initialize_mcp("oauth-sess"),
                Some("notifications/initialized") => ResponseTemplate::new(202),
                Some("tools/call") => respond_to_tool(&rpc),
                _ => ResponseTemplate::new(400),
            }
        })
        .mount(&server)
        .await;

    let settings = SubagentSettings::from_document(&json!({
        "subagents": { "peers": { "edge": { "url": server.uri(), "token_env": HUB_TOKEN_ENV } } }
    }))
    .unwrap();
    let peer = settings.peers["edge"].clone();
    let mcp = T3McpClient::new(BridgeBroker::new()).unwrap();
    let mut joins = Vec::new();
    for _ in 0..4 {
        let (mcp, peer) = (mcp.clone(), peer.clone());
        joins.push(tokio::spawn(async move {
            mcp.call_tool(
                &peer,
                None,
                "t3_project_list",
                json!({}),
                &CancellationToken::new(),
            )
            .await
            .unwrap()
        }));
    }
    for j in joins {
        assert_eq!(j.await.unwrap()["projects"][0]["id"], "project-taco");
    }
}

async fn mount_interrupt_peer() -> (MockServer, Arc<std::sync::atomic::AtomicBool>) {
    let server = MockServer::start().await;
    let allow_interrupt = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = allow_interrupt.clone();
    Mock::given(path("/mcp"))
        .respond_with(move |req: &Request| {
            let rpc: Value = req.body_json().unwrap();
            match rpc["method"].as_str() {
                Some("initialize") => initialize_mcp("quota-sess"),
                Some("notifications/initialized") => ResponseTemplate::new(202),
                Some("tools/call") => {
                    if rpc.pointer("/params/name") == Some(&json!("t3_thread_interrupt")) {
                        if flag.load(Ordering::SeqCst) {
                            ResponseTemplate::new(200)
                                .set_body_json(rpc_result(&rpc, json!({"stopped": true})))
                        } else {
                            ResponseTemplate::new(502).set_body_string("gateway error")
                        }
                    } else {
                        respond_to_tool(&rpc)
                    }
                }
                _ => ResponseTemplate::new(400),
            }
        })
        .mount(&server)
        .await;
    (server, allow_interrupt)
}

#[tokio::test]
async fn quota_reservation_failed_cancel_and_settlement_fencing_preserve_task_truth() {
    let (server, allow_interrupt) = mount_interrupt_peer().await;

    let dir = tempfile::tempdir().unwrap();
    let mut doc = configuration();
    doc["subagents"] = json!({
        "max_concurrent": 1,
        "peers": { "box": { "url": server.uri() } }
    });
    prepare_home(dir.path(), &doc).await;
    let store = Arc::new(open_store(dir.path()).await);
    let node = store.node().await.unwrap().id;
    let provider = ScriptedProvider::new(vec![]);
    let runtime = factory_runtime(fixture(provider.clone(), provider));
    let mut reg_deps = registry_deps(store.clone(), runtime, FACTORY_BYTES);
    reg_deps
        .host_tool_names
        .extend(subagent_tool_specs().unwrap().into_iter().map(|s| s.name));
    let (_dev, registry) = open_home(dir.path(), store.clone(), reg_deps, doc).await;
    let subagents = Subagents::open(
        dir.path().join("subagents.db"),
        registry,
        store,
        Arc::new(SystemClock),
    )
    .await
    .unwrap();
    let tools = subagent_tools(subagents.clone()).unwrap();
    let spawn_tool = tools
        .iter()
        .find(|t| t.spec().name == "subagent_spawn")
        .unwrap();
    let cancel_tool = tools
        .iter()
        .find(|t| t.spec().name == "subagent_cancel")
        .unwrap();
    let session = SessionId::new();
    let ctx = || CallContext {
        session,
        working_dir: WorkingDir::new(node, dir.path().to_path_buf()).unwrap(),
        call: CallId::new(),
        cancel: CancellationToken::new(),
        result_budget: 65_536,
    };

    let Outcome::Ok { value: first, .. } = spawn_tool
        .call(
            ctx(),
            serde_json::from_value(json!({"peer":"box","title":"t1","task":"run 1"})).unwrap(),
        )
        .await
    else {
        panic!("expected first spawn Ok");
    };
    let task_id = first["task_id"].as_str().unwrap().to_owned();

    // Second spawn hits max_concurrent = 1 and is refused cleanly.
    let second = spawn_tool
        .call(
            ctx(),
            serde_json::from_value(json!({"peer":"box","title":"t2","task":"run 2"})).unwrap(),
        )
        .await;
    assert!(matches!(second, Outcome::Failed { failure } if failure.code == code::TOOL_REFUSED));

    // Failed remote interrupt leaves the task Running instead of falsely marking it Cancelled.
    let failed_cancel = cancel_tool
        .call(
            ctx(),
            serde_json::from_value(json!({"task_id": task_id})).unwrap(),
        )
        .await;
    assert!(matches!(failed_cancel, Outcome::Failed { .. }));
    assert_eq!(
        subagents
            .store()
            .get(&task_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        TaskStatus::Running
    );

    // Successful cancel transitions to Cancelled, and a late follower settle is fenced out.
    allow_interrupt.store(true, Ordering::SeqCst);
    let ok_cancel = cancel_tool
        .call(
            ctx(),
            serde_json::from_value(json!({"task_id": task_id})).unwrap(),
        )
        .await;
    assert!(matches!(ok_cancel, Outcome::Ok { .. }));
    let (after_late, transitioned) = subagents
        .store()
        .settle(
            &task_id,
            1,
            TaskStatus::Completed,
            "late".into(),
            None,
            false,
        )
        .await
        .unwrap();
    assert!(!transitioned);
    assert_eq!(after_late.unwrap().status, TaskStatus::Cancelled);
}
