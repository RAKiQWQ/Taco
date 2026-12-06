//! JSON Schema argument types and tool specifications for remote subagent orchestration.
use schemars::JsonSchema;
use serde::Deserialize;
use taco_core::{Effect, SchemaError, ToolSpec};

/// Tool name listing configured remote T3 Code peers and optionally probing capabilities/projects.
pub const SUBAGENT_PEERS_TOOL: &str = "subagent_peers";
/// Tool name launching a new subagent task on a remote T3 Code peer.
pub const SUBAGENT_SPAWN_TOOL: &str = "subagent_spawn";
/// Tool name sending a follow-up or steering message to an existing remote subagent task.
pub const SUBAGENT_SEND_TOOL: &str = "subagent_send";
/// Tool name waiting concurrently on one or more remote subagent tasks.
pub const SUBAGENT_WAIT_TOOL: &str = "subagent_wait";
/// Tool name inspecting local task records or live remote thread timelines.
pub const SUBAGENT_INSPECT_TOOL: &str = "subagent_inspect";
/// Tool name interrupting and cancelling a remote subagent task.
pub const SUBAGENT_CANCEL_TOOL: &str = "subagent_cancel";

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum IsolationKind {
    Root,
    Worktree,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum SendMode {
    #[default]
    Auto,
    Queue,
    Steer,
    Restart,
}

impl SendMode {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Queue => "queue",
            Self::Steer => "steer",
            Self::Restart => "restart",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum InspectView {
    #[default]
    Messages,
    Activity,
}

impl InspectView {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Messages => "messages",
            Self::Activity => "activity",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PeersArgs {
    /// Optional peer name to probe live `orchestrator_capabilities` and `t3_project_list`.
    pub peer: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SpawnArgs {
    /// Target peer name from `[subagents.peers]`.
    pub peer: String,
    /// Concise 2-8 word title for the remote T3 Code thread.
    pub title: String,
    /// Self-contained task brief (goal, files/context, constraints, verification steps).
    pub task: String,
    /// Optional specialist role (`research`, `implementation`, `review`, `test`).
    pub role: Option<String>,
    /// Remote T3 Code `projectId`. When omitted and `scratch` is false, uses peer default or scratch.
    pub project_id: Option<String>,
    /// Launch in a fresh T3 scratch workspace when no `project_id` is targeted.
    pub scratch: Option<bool>,
    /// Workspace checkout strategy on the remote project (`"root"` or `"worktree"`).
    pub isolation: Option<IsolationKind>,
    /// Optional branch name when `isolation = "worktree"`.
    pub branch: Option<String>,
    /// Optional base git ref when `isolation = "worktree"` (for example `"HEAD"` or `"origin/main"`).
    pub base_ref: Option<String>,
    /// Optional remote `providerInstanceId` override.
    pub provider: Option<String>,
    /// Optional remote `model` ID override.
    pub model: Option<String>,
    /// Wait synchronously up to `timeout_ms` before returning (`false` by default for async follow).
    pub wait: Option<bool>,
    /// Bounded wait timeout in milliseconds (`1000..=45000`, default `30000`) when `wait = true`.
    #[schemars(range(min = 1000, max = 45000))]
    pub timeout_ms: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SendArgs {
    /// Taco `task_id` returned by `subagent_spawn`.
    pub task_id: String,
    /// Follow-up task or mid-turn steering note.
    pub message: String,
    /// Delivery mode on the remote T3 thread: `"auto"` (default), `"queue"`, `"steer"`, or `"restart"`.
    pub mode: Option<SendMode>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct WaitArgs {
    /// One or more Taco `task_id` values to wait on concurrently.
    #[schemars(length(min = 1, max = 16))]
    pub task_ids: Vec<String>,
    /// Bounded wait timeout in milliseconds (`1000..=45000`, default `30000`).
    #[schemars(range(min = 1000, max = 45000))]
    pub timeout_ms: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct InspectArgs {
    /// Optional `task_id` to inspect live on its remote T3 Code peer; omit to list Session tasks.
    pub task_id: Option<String>,
    /// Timeline view when `task_id` is given: `"messages"` (default) or `"activity"`.
    pub view: Option<InspectView>,
    /// Max items to return (`1..=50`, default `10`).
    #[schemars(range(min = 1, max = 50))]
    pub limit: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CancelArgs {
    /// Taco `task_id` to interrupt and cancel.
    pub task_id: String,
    /// Optional cancellation reason recorded on the remote thread.
    pub reason: Option<String>,
}

/// Tool specifications reserved by the host for remote subagent orchestration.
pub fn subagent_tool_specs() -> Result<Vec<ToolSpec>, SchemaError> {
    Ok(vec![
        ToolSpec::of::<PeersArgs>(
            SUBAGENT_PEERS_TOOL,
            "List configured remote T3 Code peers and their connection status. Pass `peer` to live-query that machine's `orchestrator_capabilities` (providers/models) and `t3_project_list` (workspaces).",
            Effect::ReadOnly,
        )?,
        ToolSpec::of::<SpawnArgs>(
            SUBAGENT_SPAWN_TOOL,
            "Dispatch a subagent task to a remote T3 Code peer (`t3_thread_launch`). Remote subagents start with a clean context, so include full goal, constraints, and verification criteria in `task`. Use `isolation = \"worktree\"` when parallel coding children touch the same repository. Defaults to `wait = false` (returns `task_id` immediately and wakes this Session via `<subagent_notification>` when done).",
            Effect::SideEffect,
        )?,
        ToolSpec::of::<SendArgs>(
            SUBAGENT_SEND_TOOL,
            "Send a follow-up task or mid-turn `steer` / `queue` / `restart` message (`t3_thread_send`) to an existing remote subagent `task_id`. Re-arms background completion notification when a new run starts.",
            Effect::SideEffect,
        )?,
        ToolSpec::of::<WaitArgs>(
            SUBAGENT_WAIT_TOOL,
            "Wait concurrently up to `timeout_ms` (1000..=45000) for one or more remote subagent `task_ids` to settle, returning their status, summary, and thread `link`.",
            Effect::ReadOnly,
        )?,
        ToolSpec::of::<InspectArgs>(
            SUBAGENT_INSPECT_TOOL,
            "List this Session's dispatched remote subagent tasks, or pass `task_id` to read live `messages` or `activity` (`t3_thread_read`) from the remote T3 Code thread.",
            Effect::ReadOnly,
        )?,
        ToolSpec::of::<CancelArgs>(
            SUBAGENT_CANCEL_TOOL,
            "Interrupt (`t3_thread_interrupt`) a running remote subagent task and mark it cancelled.",
            Effect::SideEffect,
        )?,
    ])
}
