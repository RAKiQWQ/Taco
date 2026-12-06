//! Remote plugin compilation and heavy shell offload over Fly.io Sprites and SSH.
#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use crate::support::*;
use serde_json::json;
use std::{
    collections::HashMap,
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
    time::Duration,
};
use taco_core::*;
use taco_host::{
    OffloadAccess,
    development::{Development, FactorySources, Manual, Sdk},
    native_tools_with_offload,
    offload::{OffloadBackend, RemoteCommand, SshSettings},
};
use taco_kernel::{CallContext, RegistryDeps, Store};
use tokio_util::sync::CancellationToken;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers::path_regex};

const REMOTE_WASM_ARTIFACT: &[u8] = b"compiled-on-fly-sprite-wasm";

/// Stateful in-memory Sprite microVM mock speaking `api.sprites.dev/v1`.
#[derive(Default)]
struct MockSprite {
    created: Mutex<bool>,
    files: Mutex<HashMap<String, Vec<u8>>>,
    checkpoints: Mutex<Vec<String>>,
    exec_calls: Mutex<Vec<String>>,
}

#[derive(Clone)]
struct SpriteResponder(Arc<MockSprite>);

impl Respond for SpriteResponder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let this = &self.0;
        let path = request.url.path();
        let method = request.method.as_str();
        let query: HashMap<String, Vec<String>> =
            request
                .url
                .query_pairs()
                .fold(HashMap::new(), |mut acc, (k, v)| {
                    acc.entry(k.into_owned()).or_default().push(v.into_owned());
                    acc
                });

        if method == "POST" && path == "/v1/sprites" {
            *this.created.lock().unwrap() = true;
            return ResponseTemplate::new(201).set_body_json(json!({ "name": "taco-builder" }));
        }
        if method == "GET" && path == "/v1/sprites/taco-builder" {
            return if *this.created.lock().unwrap() {
                ResponseTemplate::new(200).set_body_json(json!({ "name": "taco-builder" }))
            } else {
                ResponseTemplate::new(404).set_body_string("not found")
            };
        }
        if method == "PUT" && path == "/v1/sprites/taco-builder/fs/write" {
            let file_path = query["path"][0].clone();
            this.files
                .lock()
                .unwrap()
                .insert(file_path, request.body.clone());
            return ResponseTemplate::new(200);
        }
        if method == "GET" && path == "/v1/sprites/taco-builder/fs/read" {
            let file_path = &query["path"][0];
            return match this.files.lock().unwrap().get(file_path) {
                Some(bytes) => ResponseTemplate::new(200).set_body_bytes(bytes.clone()),
                None => ResponseTemplate::new(404).set_body_string("missing"),
            };
        }
        if method == "DELETE" && path == "/v1/sprites/taco-builder/fs/delete" {
            let prefix = &query["path"][0];
            this.files
                .lock()
                .unwrap()
                .retain(|k, _| k != prefix && !k.starts_with(&format!("{prefix}/")));
            return ResponseTemplate::new(200);
        }
        if method == "POST" && path == "/v1/sprites/taco-builder/checkpoints" {
            let mut checkpoints = this.checkpoints.lock().unwrap();
            let id = format!("chk-{}", checkpoints.len() + 1);
            checkpoints.push(id.clone());
            return ResponseTemplate::new(201).set_body_json(json!({ "id": id }));
        }
        if method == "POST" && path == "/v1/sprites/taco-builder/exec" {
            let envs: HashMap<String, String> = query
                .get("env")
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|kv| {
                    let (k, v) = kv.split_once('=')?;
                    Some((k.to_owned(), v.to_owned()))
                })
                .collect();
            let scratch = &envs["TACO_SCRATCH"];
            let cwd = &envs["TACO_CWD"];
            let script = &envs["TACO_SCRIPT"];
            this.exec_calls.lock().unwrap().push(script.clone());

            let (code, stdout, stderr) = this.simulate_exec(cwd, script, &envs);
            let mut files = this.files.lock().unwrap();
            files.insert(format!("{scratch}/out"), stdout);
            files.insert(format!("{scratch}/err"), stderr);
            files.insert(format!("{scratch}/code"), code.to_string().into_bytes());
            return ResponseTemplate::new(200);
        }
        ResponseTemplate::new(404)
    }
}

impl MockSprite {
    fn simulate_exec(
        &self,
        cwd: &str,
        script: &str,
        envs: &HashMap<String, String>,
    ) -> (i32, Vec<u8>, Vec<u8>) {
        if script.contains("rustc -vV") {
            return (
                0,
                b"rustc 1.99.0\nrelease: 1.99.0\n/sysroot\n".to_vec(),
                Vec::new(),
            );
        }
        if script.contains("cargo clippy") {
            return (0, Vec::new(), Vec::new());
        }
        if script.contains("cargo build") {
            let target_dir = &envs["TACO_TARGET_DIR"];
            let wasm_path = format!("{target_dir}/wasm32-wasip2/release/plugin_echo.wasm");
            let manifest = format!("{cwd}/Cargo.toml");
            let mut files = self.files.lock().unwrap();
            files.insert(wasm_path.clone(), REMOTE_WASM_ARTIFACT.to_vec());
            files.insert(
                format!("{cwd}/Cargo.lock"),
                b"# generated remotely\nversion = 4\n".to_vec(),
            );
            let line = json!({
                "reason": "compiler-artifact",
                "manifest_path": manifest,
                "filenames": [wasm_path],
            });
            return (0, format!("{line}\n").into_bytes(), Vec::new());
        }
        if script.contains("cargo doc") {
            let target_dir = &envs["TACO_TARGET_DIR"];
            let doc_json = format!("{target_dir}/wasm32-wasip2/doc/plugin_echo.json");
            let manifest = format!("{cwd}/Cargo.toml");
            let rustdoc = json!({
                "root": 0,
                "crate_version": "0.1.0",
                "includes_private": true,
                "index": {},
                "paths": {},
                "external_crates": {},
                "target": { "triple": "wasm32-wasip2", "target_features": [] },
                "format_version": taco_manual::FORMAT_VERSION,
            });
            self.files
                .lock()
                .unwrap()
                .insert(doc_json, serde_json::to_vec(&rustdoc).unwrap());
            let line = json!({
                "reason": "compiler-artifact",
                "manifest_path": manifest,
                "target": { "name": "plugin-echo" },
            });
            return (0, format!("{line}\n").into_bytes(), Vec::new());
        }
        if script.contains("process-remote-job") {
            let mut files = self.files.lock().unwrap();
            let input = files
                .get(&format!("{cwd}/input.txt"))
                .cloned()
                .unwrap_or_default();
            let mut out = b"processed:".to_vec();
            out.extend_from_slice(&input);
            files.insert(format!("{cwd}/result.txt"), out);
            return (0, b"sprite-shell-ok\n".to_vec(), Vec::new());
        }
        (1, Vec::new(), b"unexpected mock script\n".to_vec())
    }
}

#[tokio::test]
async fn registry_admission_rejects_invalid_offload_tables() {
    let dir = tempfile::tempdir().unwrap();
    let doc = configuration();
    prepare_home(dir.path(), &doc).await;
    let store = Arc::new(open_store(dir.path()).await);
    let provider = ScriptedProvider::new(vec![]);
    let runtime = factory_runtime(fixture(provider.clone(), provider));
    let reg_deps = registry_deps(store.clone(), runtime, FACTORY_BYTES);
    let (_dev, registry) = open_home(dir.path(), store, reg_deps, doc).await;

    let mut missing_backend = configuration();
    missing_backend["offload"] = json!({ "build": "remote" });
    assert!(
        submit(&registry, configuration_request(missing_backend))
            .await
            .is_err()
    );

    let mut relative_dir = configuration();
    relative_dir["offload"] = json!({
        "backend": {
            "kind": "sprites",
            "sprite": "taco-builder",
            "work_dir": "relative/path"
        }
    });
    assert!(
        submit(&registry, configuration_request(relative_dir))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn sprites_backend_compiles_plugins_remotely_and_runs_checkpointed_remote_shell() {
    let server = MockServer::start().await;
    let sprite = Arc::new(MockSprite::default());
    Mock::given(path_regex("^/v1/sprites.*"))
        .respond_with(SpriteResponder(sprite.clone()))
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let mut doc = configuration();
    doc["offload"] = json!({
        "build": "remote",
        "shell": true,
        "backend": {
            "kind": "sprites",
            "sprite": "taco-builder",
            "token_env": "PATH",
            "api_url": server.uri(),
            "work_dir": "/var/tmp/taco-offload",
            "auto_create": true,
            "auto_bootstrap_toolchain": false
        }
    });
    prepare_home(root.path(), &doc).await;

    let store = Arc::new(open_store(root.path()).await);
    let runtime = Arc::new(ScriptedRuntime::default());
    let provider = ScriptedProvider::new(vec![reply("ok")]);
    runtime.insert(FACTORY_BYTES, fixture(provider.clone(), provider.clone()));
    runtime.insert(REMOTE_WASM_ARTIFACT, fixture(provider.clone(), provider));

    let sdk = Sdk::new(&[
        ("rust-toolchain.toml", b"[toolchain]\nchannel = \"1.99.0\"\n"),
        (
            "Cargo.toml",
            b"[package]\nname = \"taco-sdk\"\nversion = \"0.1.0\"\n[dependencies]\nschemars = \"1\"\nserde = \"1\"\nserde_json = \"1\"\n[lints.rust]\nunsafe_code = \"deny\"\n",
        ),
        ("Cargo.lock", b"# seed lock\n"),
    ])
    .unwrap();
    let manual = Manual::new(root.path(), &[], Vec::new(), store.clone()).unwrap();
    let development = Development::new(
        root.path().into(),
        sdk,
        FactorySources::default(),
        manual,
        store.clone(),
        runtime.clone(),
    );
    let offload = OffloadAccess::new();
    let node_id = store.node().await.unwrap().id;
    let tools = native_tools_with_offload(node_id, offload.clone()).unwrap();
    let mut deps: RegistryDeps = registry_deps(store.clone(), runtime, FACTORY_BYTES);
    deps.host_tool_names.extend(
        taco_host::development_tool_specs()
            .unwrap()
            .into_iter()
            .map(|s| s.name),
    );
    let registry = development.open(deps).await.unwrap();
    offload.bind(registry.clone());

    let plugin_name: PluginName = "echo".parse().unwrap();
    development.scaffold(&registry, &plugin_name).await.unwrap();
    let applied = development
        .apply(
            &registry,
            Initiator::Owner { reason: None },
            &CancellationToken::new(),
        )
        .await
        .unwrap();

    assert!(*sprite.created.lock().unwrap());
    assert_eq!(applied.builds.len(), 1);
    assert!(!applied.builds[0].reused);
    assert!(applied.builds[0].code_changed);
    let lock_on_disk =
        std::fs::read_to_string(root.path().join("plugins/echo/Cargo.lock")).unwrap();
    assert!(lock_on_disk.contains("generated remotely"));

    // Second apply with identical source reuses the local SQLite build cache without remote exec.
    let calls_before = sprite.exec_calls.lock().unwrap().len();
    let second = development
        .apply(
            &registry,
            Initiator::Owner { reason: None },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(second.builds.is_empty());
    assert_eq!(sprite.exec_calls.lock().unwrap().len(), calls_before);

    assert_checkpointed_remote_shell(root.path(), node_id, &tools).await;
}

async fn assert_checkpointed_remote_shell(
    root: &std::path::Path,
    node_id: taco_core::NodeId,
    tools: &[Arc<dyn taco_kernel::Tool>],
) {
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("input.txt"), b"payload-42").unwrap();
    let shell_tool = tools
        .iter()
        .find(|t| t.spec().name == "shell_exec")
        .unwrap();
    let outcome = shell_tool
        .call(
            CallContext {
                session: SessionId::new(),
                working_dir: WorkingDir::new(node_id, workspace.clone()).unwrap(),
                call: CallId::new(),
                cancel: CancellationToken::new(),
                result_budget: 65_536,
            },
            serde_json::from_value(json!({
                "command": "process-remote-job",
                "target": "remote",
                "upload": ["input.txt"],
                "download": ["result.txt"],
                "checkpoint": "before-heavy-job"
            }))
            .unwrap(),
        )
        .await;
    let value = match outcome {
        Outcome::Ok { value, .. } => Some(value),
        _ => None,
    }
    .unwrap();
    assert_eq!(value["exit_code"], 0);
    assert_eq!(value["target"], "remote");
    assert_eq!(value["checkpoint_id"], "chk-1");
    assert_eq!(value["stdout"], "sprite-shell-ok\n");
    assert_eq!(
        std::fs::read_to_string(workspace.join("result.txt")).unwrap(),
        "processed:payload-42"
    );

    // Post-exec download failure settles as Outcome::Unknown because remote execution already ran.
    let ambiguous = shell_tool
        .call(
            CallContext {
                session: SessionId::new(),
                working_dir: WorkingDir::new(node_id, workspace).unwrap(),
                call: CallId::new(),
                cancel: CancellationToken::new(),
                result_budget: 65_536,
            },
            serde_json::from_value(json!({
                "command": "process-remote-job",
                "target": "remote",
                "download": ["nonexistent-artifact.bin"]
            }))
            .unwrap(),
        )
        .await;
    assert!(matches!(ambiguous, Outcome::Unknown { .. }));
}

#[tokio::test]
async fn ssh_backend_stages_files_executes_commands_and_reads_artifacts() {
    let temp = tempfile::tempdir().unwrap();
    let remote_fs = temp.path().join("remote");
    std::fs::create_dir_all(&remote_fs).unwrap();
    let mock_ssh = temp.path().join("mock-ssh.sh");
    // Strip ssh options up to `-- <destination>`, then execute the remote command locally.
    std::fs::write(
        &mock_ssh,
        "#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = \"--\" ]; then shift 2; break; fi\n  shift\ndone\nexec sh -c \"$*\"\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(&mock_ssh).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&mock_ssh, perms).unwrap();

    let work_dir = remote_fs.to_str().unwrap().to_owned();
    let backend = OffloadBackend::ssh_with_program(
        SshSettings {
            destination: "builder@example.internal".into(),
            port: Some(2222),
            identity_file: None,
            work_dir: work_dir.clone(),
            auto_bootstrap_toolchain: false,
        },
        mock_ssh,
    );
    let cancel = CancellationToken::new();
    let stage_dir = format!("{work_dir}/proj");
    backend
        .write_files(
            &stage_dir,
            &[("src/hello.txt", b"hello from 1c1g")],
            true,
            &cancel,
        )
        .await
        .unwrap();
    let out = backend
        .exec(
            &RemoteCommand {
                script: "tr 'a-z' 'A-Z' < src/hello.txt > out.bin && printf 'done'".into(),
                cwd: stage_dir.clone(),
                env: vec![("MODE".into(), "release".into())],
                timeout: Duration::from_secs(10),
            },
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(out.exit_code, Some(0));
    assert_eq!(out.stdout, b"done");
    let read_back = backend
        .read_file(&format!("{stage_dir}/out.bin"), &cancel)
        .await
        .unwrap();
    assert_eq!(read_back, b"HELLO FROM 1C1G");
}
