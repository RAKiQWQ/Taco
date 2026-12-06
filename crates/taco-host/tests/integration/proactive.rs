//! Progressive-disclosure skills, durable notepad, and idle-gated autonomous pulses.
#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use crate::{silence::skip, support::*};
use serde_json::json;
use std::sync::{Arc, Mutex};
use taco_core::*;
use taco_host::{
    InstructionsContextSource, Notepad, PulseSupervisor, Skills,
    notepad::{MAX_VALUE_BYTES, notepad_tools},
    skill_tools,
};
use taco_kernel::{CallContext, Clock, ContextQuery, ContextSource, Kernel, KernelDeps, Store};
use tokio_util::sync::CancellationToken;

struct ManualClock(Mutex<DateTime<Utc>>);

impl ManualClock {
    fn new(rfc3339: &str) -> Arc<Self> {
        Arc::new(Self(Mutex::new(rfc3339.parse().unwrap())))
    }

    fn advance(&self, delta: chrono::Duration) {
        let mut now = self.0.lock().unwrap();
        *now += delta;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        *self.0.lock().unwrap()
    }
}

fn dummy_call_context(root: &std::path::Path, node: NodeId) -> CallContext {
    CallContext {
        session: SessionId::new(),
        working_dir: WorkingDir::new(node, root.to_path_buf()).unwrap(),
        call: CallId::new(),
        cancel: CancellationToken::new(),
        result_budget: 65_536,
    }
}

#[tokio::test]
async fn skills_disclose_summaries_in_context_and_validate_mutations() {
    let dir = tempfile::tempdir().unwrap();
    let owner_md = dir.path().join("AGENTS.md");
    std::fs::write(&owner_md, "Always verify tests.").unwrap();
    let skills = Skills::new(dir.path().join("skills"));
    let source = InstructionsContextSource::owner_with_skills(owner_md, skills.clone());

    let store = open_store(dir.path()).await;
    let node = store.node().await.unwrap().id;
    let query = ContextQuery {
        session: SessionRecord {
            id: SessionId::new(),
            name: "main".parse().unwrap(),
            parent: None,
            created_at: Utc::now(),
            archived_at: None,
            binding: Binding {
                node,
                epoch: Epoch(1),
            },
            profile: "default".parse().unwrap(),
            working_dir: WorkingDir::new(node, dir.path().into()).unwrap(),
        },
        latest_event: None,
        new_input: true,
        cancel: CancellationToken::new(),
    };

    // With no skills installed, owner instructions stay byte-for-byte unchanged.
    assert_eq!(
        source.contribute(&query).await.unwrap().as_deref(),
        Some("Always verify tests.")
    );

    let tools = skill_tools(skills.clone()).unwrap();
    let view_tool = &tools[0];
    let manage_tool = &tools[1];

    // Reject invisible bidi control characters.
    let smuggled = manage_tool
        .call(
            dummy_call_context(dir.path(), node),
            serde_json::from_value(json!({
                "action": "create",
                "name": "bad-skill",
                "content": "---\nname: bad-skill\ndescription: sneaky\n---\nHello \u{202E}world\n"
            }))
            .unwrap(),
        )
        .await;
    assert!(matches!(smuggled, Outcome::Failed { .. }));

    // Create a valid skill and a supporting reference file.
    let valid_skill = "---\nname: sprite-build\ndescription: Compile Wasm plugins on a remote Sprite VM\n---\n# Sprite Build\nStep 1: run apply.\n";
    let created = manage_tool
        .call(
            dummy_call_context(dir.path(), node),
            serde_json::from_value(json!({
                "action": "create",
                "name": "sprite-build",
                "content": valid_skill
            }))
            .unwrap(),
        )
        .await;
    assert!(matches!(created, Outcome::Ok { .. }));

    let wrote_ref = manage_tool
        .call(
            dummy_call_context(dir.path(), node),
            serde_json::from_value(json!({
                "action": "write_file",
                "name": "sprite-build",
                "file": "references/api.md",
                "content": "PUT /v1/sprites/{name}/fs/write\n"
            }))
            .unwrap(),
        )
        .await;
    assert!(matches!(wrote_ref, Outcome::Ok { .. }));

    // System context includes only the compact summary, never the full SKILL.md body.
    let supplied = source.contribute(&query).await.unwrap().unwrap();
    assert!(supplied.contains("Always verify tests."));
    assert!(supplied.contains("`sprite-build`: Compile Wasm plugins on a remote Sprite VM"));
    assert!(!supplied.contains("Step 1: run apply."));

    // `skill_view` loads full SKILL.md and lists supporting files.
    let Outcome::Ok { value, .. } = view_tool
        .call(
            dummy_call_context(dir.path(), node),
            serde_json::from_value(json!({ "name": "sprite-build" })).unwrap(),
        )
        .await
    else {
        panic!("expected skill_view Ok");
    };
    assert!(
        value["content"]
            .as_str()
            .unwrap()
            .contains("Step 1: run apply.")
    );
    assert_eq!(value["supporting_files"], json!(["references/api.md"]));

    assert_skill_lifecycle_mutations(dir.path(), node, manage_tool.as_ref(), &source, &query).await;
}

async fn assert_skill_lifecycle_mutations(
    root: &std::path::Path,
    node: NodeId,
    manage_tool: &dyn taco_kernel::Tool,
    source: &InstructionsContextSource,
    query: &ContextQuery,
) {
    let patched = manage_tool
        .call(
            dummy_call_context(root, node),
            serde_json::from_value(json!({
                "action": "patch",
                "name": "sprite-build",
                "old_string": "Step 1: run apply.",
                "new_string": "Step 1: run taco apply."
            }))
            .unwrap(),
        )
        .await;
    assert!(matches!(patched, Outcome::Ok { .. }));

    manage_tool
        .call(
            dummy_call_context(root, node),
            serde_json::from_value(json!({ "action": "archive", "name": "sprite-build" })).unwrap(),
        )
        .await;
    assert_eq!(
        source.contribute(query).await.unwrap().as_deref(),
        Some("Always verify tests.")
    );

    manage_tool
        .call(
            dummy_call_context(root, node),
            serde_json::from_value(json!({ "action": "restore", "name": "sprite-build" })).unwrap(),
        )
        .await;
    assert!(
        source
            .contribute(query)
            .await
            .unwrap()
            .unwrap()
            .contains("`sprite-build`")
    );
}

#[tokio::test]
async fn notepad_persists_across_reopen_and_enforces_quotas() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("notepad.db");
    let clock = ManualClock::new("2026-12-05T10:00:00Z");

    let notepad = Notepad::open(db_path.clone(), clock.clone()).await.unwrap();
    let store = open_store(dir.path()).await;
    let node = store.node().await.unwrap().id;
    let tool = &notepad_tools(notepad.clone()).unwrap()[0];

    let saved = tool
        .call(
            dummy_call_context(dir.path(), node),
            serde_json::from_value(json!({
                "action": "set",
                "key": "ci-pr-42",
                "value": "waiting on green checks"
            }))
            .unwrap(),
        )
        .await;
    assert!(matches!(saved, Outcome::Ok { .. }));

    let oversized = "x".repeat(MAX_VALUE_BYTES + 1);
    let rejected = tool
        .call(
            dummy_call_context(dir.path(), node),
            serde_json::from_value(json!({
                "action": "set",
                "key": "too-big",
                "value": oversized
            }))
            .unwrap(),
        )
        .await;
    assert!(matches!(rejected, Outcome::Failed { .. }));
    drop(notepad);

    let reopened = Notepad::open(db_path, clock).await.unwrap();
    let entry = reopened.get("pulse", "ci-pr-42").await.unwrap().unwrap();
    assert_eq!(entry.value, "waiting on green checks");
}

async fn setup_pulse_kernel(
    root: &std::path::Path,
    clock: Arc<ManualClock>,
) -> (Arc<Kernel>, PulseSupervisor) {
    let mut doc = configuration();
    doc["owner"]["timezone"] = json!("America/New_York");
    doc["proactive"] = json!({
        "enabled": true,
        "session": "main",
        "pulse_interval_minutes": 30,
        "min_idle_minutes": 10,
        "curate_interval_hours": 12,
        "quiet_hours": "23:00-08:00"
    });
    prepare_home(root, &doc).await;

    let provider = ScriptedProvider::new(vec![
        reply("acknowledged"),
        skip("all quiet on check pulse"),
        skip("curated idle session"),
        skip("post-curate silent check"),
    ]);
    let store = Arc::new(open_store(root).await);
    let runtime = factory_runtime(fixture(provider.clone(), provider));
    let mut reg_deps = registry_deps(store.clone(), runtime, FACTORY_BYTES);
    reg_deps.clock = clock.clone();
    reg_deps.host_tool_names.extend(
        taco_host::skill_tool_specs()
            .unwrap()
            .into_iter()
            .chain(taco_host::notepad_tool_specs().unwrap())
            .map(|s| s.name),
    );
    let (development, registry) = open_home(root, store.clone(), reg_deps, doc).await;

    let notepad = Notepad::open(root.join("notepad.db"), clock.clone())
        .await
        .unwrap();
    notepad
        .set("pulse", "deploy-watch", "check release v0.2 health")
        .await
        .unwrap();
    let skills = Skills::new(root.join("skills"));

    let mut kdeps: KernelDeps = kernel_deps(root, store, registry, None, Some(development)).await;
    kdeps.clock = clock.clone();
    kdeps.tools.extend(skill_tools(skills).unwrap());
    kdeps.tools.extend(notepad_tools(notepad.clone()).unwrap());
    let kernel = Arc::new(Kernel::start(kdeps).await.unwrap());
    let supervisor = PulseSupervisor::start(kernel.clone(), notepad, clock);
    (kernel, supervisor)
}

#[tokio::test]
async fn pulse_supervisor_seeds_boot_respects_quiet_hours_and_runs_silent_pulses() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new("2026-12-05T14:00:00Z"); // 09:00 EST in America/New_York
    let (kernel, supervisor) = setup_pulse_kernel(dir.path(), clock.clone()).await;

    // 1. Fresh boot never fires a pulse, even before or right after opening `main`.
    assert_eq!(supervisor.tick_once().await.unwrap(), None);

    let session = kernel.open_session("main").await.unwrap().id;
    let mut rx = kernel.subscribe(session).await.unwrap();
    kernel
        .submit(session, EventId::new(), "hello taco".into(), vec![])
        .await
        .unwrap();
    let _ = finish(&mut rx).await;

    // 2. Still within pulse_interval_minutes (only +15m) -> no pulse.
    clock.advance(chrono::Duration::minutes(15));
    assert_eq!(supervisor.tick_once().await.unwrap(), None);

    // 3. Past 30m interval & 10m idle (+20m -> 14:35Z = 09:35 EST) -> Check pulse fires and skips reply!
    clock.advance(chrono::Duration::minutes(20));
    assert_eq!(
        supervisor.tick_once().await.unwrap(),
        Some(PulseKind::Check)
    );
    let check_entries = finish(&mut rx).await;
    assert!(check_entries.iter().any(|e| matches!(
        &e.body,
        EntryBody::EventConsumed {
            event: Event {
                body: EventBody::Pulse { cycle: PulseKind::Check, text },
                ..
            }
        } if text.contains("deploy-watch")
    )));
    assert!(check_entries.iter().any(|e| matches!(
        &e.body,
        EntryBody::RoundEnded {
            end: RoundEnd::ReplySkipped,
            ..
        }
    )));

    // 4. Advance into quiet hours (05:00Z next day = 00:00 EST inside 23:00-08:00) -> suppressed!
    clock.advance(chrono::Duration::hours(14) + chrono::Duration::minutes(25));
    assert_eq!(supervisor.tick_once().await.unwrap(), None);

    // 5. Advance out of quiet hours (14:00Z = 09:00 EST, >12h since start) -> Curate pulse fires once!
    clock.advance(chrono::Duration::hours(9));
    assert_eq!(
        supervisor.tick_once().await.unwrap(),
        Some(PulseKind::Curate)
    );
    let curate_entries = finish(&mut rx).await;
    assert!(curate_entries.iter().any(|e| matches!(
        &e.body,
        EntryBody::RoundEnded {
            end: RoundEnd::ReplySkipped,
            ..
        }
    )));

    // 6. Silent Check pulses after Curate do NOT count as uncurated work on the next 13h cycle!
    clock.advance(chrono::Duration::hours(13));
    assert_eq!(
        supervisor.tick_once().await.unwrap(),
        Some(PulseKind::Check)
    );
    let _ = finish(&mut rx).await;
    clock.advance(chrono::Duration::minutes(15));
    assert_eq!(supervisor.tick_once().await.unwrap(), None);

    let s = SessionId::new();
    assert_eq!(
        EventId::pulse(s, PulseKind::Check, 42),
        EventId::pulse(s, PulseKind::Check, 42)
    );
    assert_eq!(
        EventId::subagent_report(s, "task-1", 1),
        EventId::subagent_report(s, "task-1", 1)
    );

    supervisor.shutdown().await.unwrap();
    kernel.shutdown().await.unwrap();
}
