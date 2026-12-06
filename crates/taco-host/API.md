<!-- Generated from rustdoc by `cargo xtask docs`. Do not edit. -->
# crate `taco_host`

`src/lib.rs`

Native storage, tools and context policies.

- module `channel` — Connections between a messaging protocol and Sessions.
- module `development` — Turns the plugin sources and `config.toml` in a home into registrations, and registered versions back into files.
- module `memory` — The owner's memories: a SQLite database holds them, and a derived vector index finds them.
- module `notepad` — Durable topic-scoped key-value scratchpad for tracking watermarks, cursors and watch items.
- module `offload` — Offloading plugin builds and heavy shell commands to an external Linux VM.
- module `proactive` — Idle-gated autonomous background pulse and self-curation supervisor (`[proactive]`).
- module `skills` — Progressive-disclosure skills stored under `<home>/skills/<name>/SKILL.md`.
- module `status` — Taco's state as `self_status` reports it, and what in it needs attention.
- module `subagents` — Proactive multi-agent & cross-machine T3 Code orchestration (`[subagents]`).
- struct `BridgeWorkerConfig` — Configuration for running an edge `taco bridge` worker process or task.
- enum `BridgeWorkerError` — Failure while running the outbound `taco bridge` worker loop.
- enum `DelegationMode` — Multi-agent delegation policy, modeled after Codex's `MultiAgentMode`.
- struct `InstructionsContextSource` — Supplies either the owner instructions (plus active skill summaries and subagent policy) or profile instructions.
- struct `Memories` — Sole entry point for memory writes and recall. The index never owns memory content.
- struct `MemoryContextSource` — Offers the pinned memories, and the memories recalled for a new message, to each Round.
- enum `MemoryError` — Why a memory operation failed.
- struct `MemoryList` — Every memory, and which of them the index does not cover yet.
- struct `MemoryPaths` — Where the memory database and its vector index live; `Memories` owns both.
- struct `Notepad` — SQLite-backed operational scratchpad (`<home>/.data/notepad.db`).
- enum `NotepadError` — Failure while opening or mutating `notepad.db`.
- struct `OffloadAccess` — Shared runtime reader for the active `[offload]` settings, bound once `Registry` opens.
- enum `ProactiveError` — Failure reported when stopping or ticking the proactive supervisor.
- struct `ProactiveSettings` — Validated `[proactive]` settings parsed from `config.toml`.
- struct `ProfileInstructionFile` — A `.md` file in `profiles`.
- enum `ProfileInstructionFiles` — The profile-instructions files in the home, as status reports them.
- struct `PulseSupervisor` — Background actor that evaluates `[proactive]` idle pulses until daemon shutdown.
- struct `QuietHours` — Civil time window (`HH:MM-HH:MM`) during which background pulses stay silent.
- struct `Recall` — The memories recalled for a query: those the index found, and recent ones it does not cover yet.
- enum `SkillError` — Failure while reading, validating or mutating a skill directory.
- struct `SkillSummary` — Compact metadata extracted from a skill's YAML frontmatter for the system-prompt index.
- struct `SkillView` — Full text of one skill file together with the skill's supporting file paths.
- struct `Skills` — Owner of `<home>/skills`, providing synchronous and async access to procedural skills.
- struct `SqliteSnapshotError` — Failure while snapshotting or checking a SQLite database file during migration.
- struct `SqliteStore` — Taco's store: the SQLite database, with the content files and node identity that go with it.
- struct `StorePaths` — Files owned by the persistence adapter.
- enum `SubagentError` — Errors raised when opening or supervising the `[subagents]` subsystem.
- struct `SubagentSettings` — Validated `[subagents]` settings parsed from `config.toml`.
- enum `SubagentStoreError` — Errors raised by `SubagentStore`.
- struct `SubagentSupervisor` — Background actor maintaining the reverse-bridge hub and following open remote subagent tasks.
- struct `Subagents` — Shared coordinator owning the remote subagent store, T3 MCP client, and reverse-bridge broker.
- struct `SystemClock` — Host wall clock; Log order is assigned independently by the Session.
- fn `blob_path` — Address a blob without opening the store.
- fn `development_tool_specs` — The development tools' declarations, available before their handlers exist.
- fn `development_tools` — The development tools, running the same operations as the CLI.
- fn `memory_tool_specs` — The memory tools' declarations, available before their handlers exist.
- fn `memory_tools` — The memory tools, `memory_save`, `memory_update`, `memory_forget` and `memory_search`, acting on `memories`.
- fn `native_tools` — The native tools: the file tools, `message_send` and `shell_exec`, with paths resolved against each Round's working directory.
- fn `native_tools_with_offload` — The native tools bound to `offload` so `shell_exec` can dispatch `target = "remote"` calls.
- fn `notepad_tool_specs` — Tool specification of `notepad` for host reservation.
- fn `notepad_tools` — Construct the `notepad` tool bound to `notepad`.
- fn `profile_instruction_files` — List the files in this `profiles` directory, each with the profile it would serve.
- fn `run_bridge_worker` — Run the outbound `taco bridge` loop until `stop` is cancelled and in-flight calls complete.
- fn `self_status_spec` — The declaration of `self_status`, whose handler belongs to the application.
- fn `skill_tool_specs` — Declarations of `skill_view` and `skill_manage` for host tool reservation.
- fn `skill_tools` — Construct the host's `skill_view` and `skill_manage` tools bound to `skills`.
- fn `snapshot_database` — Produce a consistent, WAL-free snapshot of `source` at `destination` via `VACUUM INTO`.
- fn `subagent_tool_specs` — Tool specifications reserved by the host for remote subagent orchestration.
- fn `subagent_tools` — Construct the six native subagent orchestration tools bound to `subagents`.
- fn `verify_database` — Verify that `path` opens cleanly as a non-corrupt SQLite database.
- const `LIFELINE` — The repair tools that every reply must offer, unless its profile sets `requires_lifeline = false`.
- const `TABLE_OWNERS` — Configuration ownership for the host components assembled by the application.

## struct `BridgeWorkerConfig`

`src/subagents/bridge.rs`

```rust
pub struct BridgeWorkerConfig {
    pub hub_url: String,
    pub peer: String,
    pub bridge_token: String,
    pub target_url: String,
    pub target_token: Option<String>,
}
```

Configuration for running an edge `taco bridge` worker process or task.

- `hub_url` — Base URL of Taco's `[subagents.hub]` (for example `http://[2a09:...]:8080`).
- `peer` — Peer name matching `[subagents.peers.<name>]` on the Taco hub.
- `bridge_token` — Shared hub Bearer secret.
- `target_url` — Local T3 Code base URL (for example `http://127.0.0.1:3773`).
- `target_token` — Optional Bearer credential injected locally when calling `<target_url>/mcp`.

Implements:

```rust
impl Clone for BridgeWorkerConfig
impl Debug for BridgeWorkerConfig
```

## enum `BridgeWorkerError`

`src/subagents/bridge/worker.rs`

```rust
pub enum BridgeWorkerError {
    HttpClient(reqwest::Error),
    Unauthorized,
}
```

Failure while running the outbound `taco bridge` worker loop.

- `HttpClient` — Failed to construct the local HTTP client.
- `Unauthorized` — Remote hub rejected `bridge_token`.

Implements:

```rust
impl Debug for BridgeWorkerError
impl Display for BridgeWorkerError
impl Error for BridgeWorkerError
impl From<Error> for BridgeWorkerError
```

## enum `DelegationMode`

`src/subagents/settings.rs`

```rust
pub enum DelegationMode {
    Proactive,
    Explicit,
}
```

Multi-agent delegation policy, modeled after Codex's `MultiAgentMode`.

- `Proactive` — Proactively parallelize independent exploration, implementation, review, or verification
  work across subagents without waiting for an explicit owner prompt.
- `Explicit` — Only spawn subagents when the owner or standing instructions explicitly request delegation.

Implements:

```rust
impl Clone for DelegationMode
impl Copy for DelegationMode
impl Debug for DelegationMode
impl Default for DelegationMode
impl<'de> Deserialize<'de> for DelegationMode
impl Eq for DelegationMode
impl PartialEq for DelegationMode
impl Serialize for DelegationMode
```

## struct `InstructionsContextSource`

`src/context.rs`

```rust
pub struct InstructionsContextSource {
    /* private fields */
}
```

Supplies either the owner instructions (plus active skill summaries and subagent policy) or profile instructions.

### `InstructionsContextSource::owner`

```rust
pub fn owner(path: PathBuf) -> Self
```

Read the owner instructions from this file.

### `InstructionsContextSource::owner_with_skills`

```rust
pub fn owner_with_skills(path: PathBuf, skills: Arc<Skills>) -> Self
```

Read the owner instructions and append the progressive-disclosure index of `skills`.

### `InstructionsContextSource::owner_with_skills_and_subagents`

```rust
pub fn owner_with_skills_and_subagents(path: PathBuf, skills: Arc<Skills>, subagents: Arc<Subagents>) -> Self
```

Read the owner instructions and append both active skill summaries and `[subagents]` policy.

### `InstructionsContextSource::profile`

```rust
pub fn profile(directory: PathBuf) -> Self
```

Read the file this `profiles` directory lists for the Session's profile, if any.

Implements:

```rust
impl ContextSource for InstructionsContextSource
```

## struct `Memories`

`src/memory.rs`

```rust
pub struct Memories {
    /* private fields */
}
```

Sole entry point for memory writes and recall. The index never owns memory content.

### `Memories::open`

```rust
pub async fn open(paths: MemoryPaths, registry: Arc<Registry>, clock: Arc<dyn Clock>) -> Result<Arc<Self>, MemoryError>
```

Open the database and the index at `paths`, then index the memories the index lacks, as far
as the embedding service allows.

### `Memories::save`

```rust
pub async fn save(&self, text: String, pinned: bool) -> Result<Memory, MemoryError>
```

Store a new memory and return it with its ID.

### `Memories::update`

```rust
pub async fn update(&self, id: MemoryId, text: Option<String>, pinned: Option<bool>) -> Result<Option<Memory>, MemoryError>
```

Replace a memory's text, its pin, or both; `None` when no memory has this ID.

### `Memories::forget`

```rust
pub async fn forget(&self, id: MemoryId) -> Result<bool, MemoryError>
```

Delete a memory for good; `false` when no memory has this ID.

### `Memories::pinned`

```rust
pub async fn pinned(&self) -> Result<Vec<Memory>, MemoryError>
```

Every pinned memory, oldest first.

### `Memories::list`

```rust
pub async fn list(&self) -> Result<MemoryList, MemoryError>
```

Inspect the authority and index revisions without contacting the embedding service.

### `Memories::recall`

```rust
pub async fn recall(&self, query: &str, limit: usize, cancel: &CancellationToken) -> Result<Recall, MemoryError>
```

Synchronize and search under one index lock, then resolve IDs against the authority.

## struct `MemoryContextSource`

`src/memory/context.rs`

```rust
pub struct MemoryContextSource {
    /* private fields */
}
```

Offers the pinned memories, and the memories recalled for a new message, to each Round.

### `MemoryContextSource::new`

```rust
pub fn new(memories: Arc<Memories>) -> Self
```

Offer what `memories` holds.

Implements:

```rust
impl ContextSource for MemoryContextSource
```

## enum `MemoryError`

`src/memory.rs`

```rust
pub enum MemoryError {
    Registry(taco_kernel::RegistryError),
    Authority(String),
    SchemaVersion {
        found: u32,
        expected: u32,
    },
    Index(String),
    Cancelled,
}
```

Why a memory operation failed.

- `Registry` — The registry failed while the embedding plugin's result was reported to it.
- `Authority` — The memory database failed; the text is its message.
- `SchemaVersion` — Another version of Taco wrote the memory database.
  - `found` — The version the database records.
  - `expected` — The version this Taco reads and writes.
- `Index` — The vector index cannot be read or written; deleting it while Taco is stopped rebuilds it.
- `Cancelled` — The caller cancelled the operation.

Implements:

```rust
impl Debug for MemoryError
impl Display for MemoryError
impl Error for MemoryError
impl From<RegistryError> for MemoryError
```

## struct `MemoryList`

`src/memory.rs`

```rust
pub struct MemoryList {
    pub memories: Vec<Memory>,
    pub unindexed: Vec<MemoryId>,
}
```

Every memory, and which of them the index does not cover yet.

- `memories` — Every memory, as the database holds it.
- `unindexed` — The memories the index does not cover yet.

Implements:

```rust
impl<'de> Deserialize<'de> for MemoryList
impl Serialize for MemoryList
```

## struct `MemoryPaths`

`src/memory.rs`

```rust
pub struct MemoryPaths {
    pub db: std::path::PathBuf,
    pub index: std::path::PathBuf,
}
```

Where the memory database and its vector index live; `Memories` owns both.

- `db` — The memory database, which holds every memory.
- `index` — The vector index, derived from the database.

## struct `Notepad`

`src/notepad.rs`

```rust
pub struct Notepad {
    /* private fields */
}
```

SQLite-backed operational scratchpad (`<home>/.data/notepad.db`).

### `Notepad::open`

```rust
pub async fn open(path: PathBuf, clock: Arc<dyn Clock>) -> Result<Arc<Self>, NotepadError>
```

Open or initialize `notepad.db` at `path`.

### `Notepad::get`

```rust
pub async fn get(&self, topic: &str, key: &str) -> Result<Option<NotepadEntry>, NotepadError>
```

Read one key from `topic`.

### `Notepad::set`

```rust
pub async fn set(&self, topic: &str, key: &str, value: &str) -> Result<NotepadEntry, NotepadError>
```

Insert or update `key` in `topic`, enforcing per-entry and per-topic byte limits.

### `Notepad::delete`

```rust
pub async fn delete(&self, topic: &str, key: &str) -> Result<bool, NotepadError>
```

Delete `key` from `topic`, returning whether an entry existed.

### `Notepad::list`

```rust
pub async fn list(&self, topic: Option<&str>) -> Result<Vec<NotepadSummary>, NotepadError>
```

List summaries in `topic`, or across all topics when `topic` is `None`.

### `Notepad::pulse_digest`

```rust
pub async fn pulse_digest(&self) -> Result<Option<String>, NotepadError>
```

Compact Markdown snapshot of the `pulse` topic for autonomous background wake-ups.

## enum `NotepadError`

`src/notepad.rs`

```rust
pub enum NotepadError {
    InvalidIdentifier {
        kind: &'static str,
        value: String,
    },
    QuotaExceeded(String),
    Sqlite(rusqlite::Error),
    Task(String),
}
```

Failure while opening or mutating `notepad.db`.

- `InvalidIdentifier` — Topic or key name is empty or exceeds 128 characters.
  - `kind` — Whether `topic` or `key` failed validation.
  - `value` — Rejected identifier.
- `QuotaExceeded` — Value or topic byte quota would be exceeded.
- `Sqlite` — SQLite storage error.
- `Task` — Blocking worker task panicked.

Implements:

```rust
impl Debug for NotepadError
impl Display for NotepadError
impl Error for NotepadError
impl From<Error> for NotepadError
impl From<NotepadError> for ProactiveError
```

## struct `OffloadAccess`

`src/offload.rs`

```rust
pub struct OffloadAccess {
    /* private fields */
}
```

Shared runtime reader for the active `[offload]` settings, bound once `Registry` opens.

### `OffloadAccess::new`

```rust
pub fn new() -> Self
```

Construct an unbound handle before the registry is opened.

### `OffloadAccess::bind`

```rust
pub fn bind(&self, registry: Arc<Registry>)
```

Bind the live registry so tools sample the active generation's `[offload]` table.

### `OffloadAccess::active`

```rust
pub fn active(&self) -> Result<Arc<OffloadSettings>, SettingsError>
```

Read the active `[offload]` settings, returning defaults when unbound or unconfigured.

Implements:

```rust
impl Clone for OffloadAccess
impl Default for OffloadAccess
```

## enum `ProactiveError`

`src/proactive.rs`

```rust
pub enum ProactiveError {
    Kernel(taco_kernel::KernelError),
    Notepad(crate::notepad::NotepadError),
    Settings(taco_kernel::SettingsError),
    Unjoined(tokio::task::JoinError),
}
```

Failure reported when stopping or ticking the proactive supervisor.

- `Kernel` — Kernel query or Inbox acceptance failed.
- `Notepad` — Notepad query failed.
- `Settings` — Invalid `[proactive]` table in active configuration.
- `Unjoined` — Background task panicked before shutdown completed.

Implements:

```rust
impl Debug for ProactiveError
impl Display for ProactiveError
impl Error for ProactiveError
impl From<KernelError> for ProactiveError
impl From<NotepadError> for ProactiveError
impl From<SettingsError> for ProactiveError
```

## struct `ProactiveSettings`

`src/proactive/settings.rs`

```rust
pub struct ProactiveSettings {
    pub enabled: bool,
    pub session: String,
    pub pulse_interval_minutes: u32,
    pub min_idle_minutes: u32,
    pub curate_interval_hours: u32,
    pub quiet_hours: Option<QuietHours>,
}
```

Validated `[proactive]` settings parsed from `config.toml`.

- `enabled` — Whether autonomous background pulses are active.
- `session` — Unarchived Session name that receives background pulses (`main` by default).
- `pulse_interval_minutes` — Minutes between `PulseKind::Check` evaluations (`0` disables check pulses).
- `min_idle_minutes` — Minimum idle duration before a pulse may wake the target Session.
- `curate_interval_hours` — Hours between `PulseKind::Curate` self-maintenance cycles (`0` disables curation).
- `quiet_hours` — Optional quiet window in the owner's timezone.

### `ProactiveSettings::from_document`

```rust
pub fn from_document(document: &Value) -> Result<Self, SettingsError>
```

Parse and validate `[proactive]` from a configuration document; disabled when absent.

Implements:

```rust
impl Clone for ProactiveSettings
impl Debug for ProactiveSettings
impl Default for ProactiveSettings
impl Eq for ProactiveSettings
impl PartialEq for ProactiveSettings
```

## struct `ProfileInstructionFile`

`src/context.rs`

```rust
pub struct ProfileInstructionFile {
    pub path: std::path::PathBuf,
    pub profile: Option<taco_core::ProfileName>,
}
```

A `.md` file in `profiles`.

- `path` — Where the file is.
- `profile` — The profile it holds instructions for; absent when its name is not a valid profile name.

Implements:

```rust
impl Debug for ProfileInstructionFile
impl Serialize for ProfileInstructionFile
```

## enum `ProfileInstructionFiles`

`src/context.rs`

```rust
pub enum ProfileInstructionFiles {
    Listed(Vec<ProfileInstructionFile>),
    Unreadable(crate::development::EntryError),
}
```

The profile-instructions files in the home, as status reports them.

- `Listed` — The files in `profiles`, sorted; none when the directory is missing.
- `Unreadable` — Why `profiles` cannot be listed.

Implements:

```rust
impl Debug for ProfileInstructionFiles
impl Serialize for ProfileInstructionFiles
```

## struct `PulseSupervisor`

`src/proactive.rs`

```rust
pub struct PulseSupervisor {
    /* private fields */
}
```

Background actor that evaluates `[proactive]` idle pulses until daemon shutdown.

### `PulseSupervisor::start`

```rust
pub fn start(kernel: Arc<Kernel>, notepad: Arc<Notepad>, clock: Arc<dyn Clock>) -> Self
```

Spawn the background pulse loop; seeds initial timestamps so boot never fires immediately.

### `PulseSupervisor::tick_once`

```rust
pub async fn tick_once(&self) -> Result<Option<PulseKind>, ProactiveError>
```

Evaluate one supervisor cycle immediately (used by the background loop and tests).

### `PulseSupervisor::shutdown`

```rust
pub async fn shutdown(&self) -> Result<(), ProactiveError>
```

Cancel the background loop and wait for it to finish cleanly.

Implements:

```rust
impl Drop for PulseSupervisor
```

## struct `QuietHours`

`src/proactive/settings.rs`

```rust
pub struct QuietHours {
    pub start_minute: u16,
    pub end_minute: u16,
}
```

Civil time window (`HH:MM-HH:MM`) during which background pulses stay silent.

- `start_minute` — Start minute from midnight (`0..1440`).
- `end_minute` — End minute from midnight (`0..1440`).

### `QuietHours::parse`

```rust
pub fn parse(raw: &str) -> Result<Self, String>
```

Parse a civil window such as `"23:00-08:00"` or `"01:30-06:00"`.

### `QuietHours::contains`

```rust
pub fn contains(self, instant: DateTime<Utc>, timezone: Tz) -> bool
```

Whether `instant` in `timezone` falls inside this quiet window.

Implements:

```rust
impl Clone for QuietHours
impl Copy for QuietHours
impl Debug for QuietHours
impl Eq for QuietHours
impl PartialEq for QuietHours
```

## struct `Recall`

`src/memory.rs`

```rust
pub struct Recall {
    pub memories: Vec<Memory>,
    pub unindexed: Vec<Memory>,
    pub lexical_only: Option<Failure>,
}
```

The memories recalled for a query: those the index found, and recent ones it does not cover yet.

- `memories` — The memories the index found, as the database holds them now.
- `unindexed` — Recent memories the index does not cover yet, offered without ranking.
- `lexical_only` — Present when embedding failed; callers must disclose keyword-only recall.

Implements:

```rust
impl<'de> Deserialize<'de> for Recall
impl Serialize for Recall
```

## enum `SkillError`

`src/skills.rs`

```rust
pub enum SkillError {
    InvalidName(String),
    InvalidFile(String),
    InvalidFrontmatter(String),
    FileTooLarge {
        bytes: usize,
        max: usize,
    },
    ForbiddenCharacters,
    NotFound(String),
    AlreadyExists(String),
    Patch(String),
    Io {
        path: std::path::PathBuf,
        source: std::io::Error,
    },
}
```

Failure while reading, validating or mutating a skill directory.

- `InvalidName` — Skill name violates the lowercase ASCII hyphenated identifier rules.
- `InvalidFile` — Supporting file path is empty, absolute, escapes the skill directory, or targets `SKILL.md`.
- `InvalidFrontmatter` — `SKILL.md` lacks valid YAML frontmatter or breaks length/matching rules.
- `FileTooLarge` — File exceeds `MAX_SKILL_FILE_BYTES`.
  - `bytes` — Actual byte length.
  - `max` — Maximum allowed byte length.
- `ForbiddenCharacters` — Content contains invisible bidirectional or zero-width characters that could smuggle instructions.
- `NotFound` — Requested skill or supporting file does not exist.
- `AlreadyExists` — Creating or restoring a skill collided with an existing directory.
- `Patch` — Patch target text was missing or ambiguous in `SKILL.md`.
- `Io` — Filesystem read or write failed.
  - `path` — Path that failed.
  - `source` — Underlying OS error.

Implements:

```rust
impl Debug for SkillError
impl Display for SkillError
impl Error for SkillError
```

## struct `SkillSummary`

`src/skills.rs`

```rust
pub struct SkillSummary {
    pub name: String,
    pub description: String,
}
```

Compact metadata extracted from a skill's YAML frontmatter for the system-prompt index.

- `name` — Hyphenated lowercase identifier matching the directory name.
- `description` — One-line summary shown in the progressive-disclosure index.

Implements:

```rust
impl Clone for SkillSummary
impl Debug for SkillSummary
impl Eq for SkillSummary
impl PartialEq for SkillSummary
impl Serialize for SkillSummary
```

## struct `SkillView`

`src/skills.rs`

```rust
pub struct SkillView {
    pub name: String,
    pub file: String,
    pub content: String,
    pub supporting_files: Vec<String>,
}
```

Full text of one skill file together with the skill's supporting file paths.

- `name` — Skill identifier.
- `file` — Relative file path that was read, such as `SKILL.md` or `references/api.md`.
- `content` — UTF-8 file contents.
- `supporting_files` — Relative paths of additional files inside the skill directory.

Implements:

```rust
impl Clone for SkillView
impl Debug for SkillView
impl Eq for SkillView
impl PartialEq for SkillView
impl Serialize for SkillView
```

## struct `Skills`

`src/skills.rs`

```rust
pub struct Skills {
    /* private fields */
}
```

Owner of `<home>/skills`, providing synchronous and async access to procedural skills.

### `Skills::new`

```rust
pub fn new(root: PathBuf) -> Arc<Self>
```

Bind to `<home>/skills`; the directory is created lazily when a skill is written.

### `Skills::root`

```rust
pub fn root(&self) -> &Path
```

Root directory where active skills live.

### `Skills::list`

```rust
pub async fn list(&self, include_archived: bool) -> Result<(Vec<SkillSummary>, Vec<SkillSummary>), SkillError>
```

Active skills (and archived ones when `include_archived` is true), sorted by name.

### `Skills::index_markdown`

```rust
pub async fn index_markdown(&self) -> Result<Option<String>, SkillError>
```

Render the progressive-disclosure index block, or `None` when no active skills exist.

### `Skills::view`

```rust
pub async fn view(&self, name: &str, file: Option<&str>) -> Result<SkillView, SkillError>
```

Read `SKILL.md` or a supporting file from an active skill.

### `Skills::write_skill`

```rust
pub async fn write_skill(&self, name: &str, content: &str, create_only: bool) -> Result<SkillSummary, SkillError>
```

Create or overwrite `SKILL.md` for `name`; when `create_only` is true, refuses existing skills.

### `Skills::patch_skill`

```rust
pub async fn patch_skill(&self, name: &str, old_string: &str, new_string: &str) -> Result<SkillSummary, SkillError>
```

Replace one exact substring in an active skill's `SKILL.md` and re-validate its frontmatter.

### `Skills::write_supporting_file`

```rust
pub async fn write_supporting_file(&self, name: &str, file: &str, content: &str) -> Result<(), SkillError>
```

Write a supporting file inside an active skill directory.

### `Skills::set_archived`

```rust
pub async fn set_archived(&self, name: &str, archive: bool) -> Result<(), SkillError>
```

Move an active skill to `.archived/<name>` (or back when `archive` is false).

Implements:

```rust
impl Clone for Skills
```

## struct `SqliteSnapshotError`

`src/sqlite.rs`

```rust
pub struct SqliteSnapshotError {
    pub path: std::path::PathBuf,
    pub message: String,
}
```

Failure while snapshotting or checking a SQLite database file during migration.

- `path` — Database file path that failed.
- `message` — Underlying SQLite or path-encoding failure.

Implements:

```rust
impl Debug for SqliteSnapshotError
impl Display for SqliteSnapshotError
impl Error for SqliteSnapshotError
```

## struct `SqliteStore`

`src/store.rs`

```rust
pub struct SqliteStore {
    /* private fields */
}
```

Taco's store: the SQLite database, with the content files and node identity that go with it.

### `SqliteStore::open`

```rust
pub async fn open(paths: StorePaths, workspace: PathBuf) -> Result<Self, StoreError>
```

Open the authority, initializing the schema and node identity on first use.

A Session created through this store starts in `workspace` on this node.

Implements:

```rust
impl Store for SqliteStore
```

## struct `StorePaths`

`src/store.rs`

```rust
pub struct StorePaths {
    pub db: std::path::PathBuf,
    pub blobs: std::path::PathBuf,
    pub artifacts: std::path::PathBuf,
}
```

Files owned by the persistence adapter.

- `db` — SQLite authority.
- `blobs` — Content-addressed files the Agent and the owner read by path; removable history.
- `artifacts` — Retained content-addressed components.

## enum `SubagentError`

`src/subagents.rs`

```rust
pub enum SubagentError {
    Store(SubagentStoreError),
    Mcp(McpError),
    Supervisor(String),
}
```

Errors raised when opening or supervising the `[subagents]` subsystem.

- `Store` — Durable task store failed.
- `Mcp` — MCP client initialization failed.
- `Supervisor` — Background supervisor failed to shut down cleanly.

Implements:

```rust
impl Debug for SubagentError
impl Display for SubagentError
impl Error for SubagentError
impl From<McpError> for SubagentError
impl From<SubagentStoreError> for SubagentError
```

## struct `SubagentSettings`

`src/subagents/settings.rs`

```rust
pub struct SubagentSettings {
    pub enabled: bool,
    pub mode: DelegationMode,
    pub max_concurrent: usize,
    pub hub: Option<HubSettings>,
    pub peers: std::collections::BTreeMap<String, PeerSettings>,
}
```

Validated `[subagents]` settings parsed from `config.toml`.

- `enabled` — Whether `[subagents]` was configured and enabled.
- `mode` — Proactive vs explicit-only delegation policy.
- `max_concurrent` — Maximum concurrent open remote subagent tasks tracked by the follower.
- `hub` — Optional reverse-bridge listener configuration.
- `peers` — Configured remote T3 Code peers keyed by short name.

### `SubagentSettings::from_document`

```rust
pub fn from_document(document: &Value) -> Result<Self, SettingsError>
```

Parse and validate `[subagents]` from a configuration document.

Implements:

```rust
impl Clone for SubagentSettings
impl Debug for SubagentSettings
impl Default for SubagentSettings
impl Eq for SubagentSettings
impl PartialEq for SubagentSettings
```

## enum `SubagentStoreError`

`src/subagents/store.rs`

```rust
pub enum SubagentStoreError {
    QuotaExceeded(usize),
    Io(std::io::Error),
    Sqlite(rusqlite::Error),
    Join(String),
    Corrupt(String),
}
```

Errors raised by `SubagentStore`.

- `QuotaExceeded` — Active plus starting tasks reached `max_concurrent`.
- `Io` — Filesystem failure while creating parent directory.
- `Sqlite` — SQLite engine or schema error.
- `Join` — Blocking worker task panicked or was aborted.
- `Corrupt` — Schema mismatch or missing row invariant violation.

Implements:

```rust
impl Debug for SubagentStoreError
impl Display for SubagentStoreError
impl Error for SubagentStoreError
impl From<Error> for SubagentStoreError
impl From<Error> for SubagentStoreError
impl From<SubagentStoreError> for SubagentError
```

## struct `SubagentSupervisor`

`src/subagents/supervisor.rs`

```rust
pub struct SubagentSupervisor {
    /* private fields */
}
```

Background actor maintaining the reverse-bridge hub and following open remote subagent tasks.

### `SubagentSupervisor::start`

```rust
pub fn start(kernel: Arc<Kernel>, subagents: Arc<Subagents>, clock: Arc<dyn Clock>) -> Self
```

Start supervising `[subagents]` hub listeners and open remote tasks for `kernel`.

### `SubagentSupervisor::hub_local_addr`

```rust
pub fn hub_local_addr(&self) -> Option<SocketAddr>
```

Bound address of the reverse-bridge HTTP hub when active (useful when configured as `:0`).

### `SubagentSupervisor::hub_problem`

```rust
pub fn hub_problem(&self) -> Option<String>
```

Latest diagnostic reason when `[subagents.hub]` is configured yet inactive.

### `SubagentSupervisor::shutdown`

```rust
pub async fn shutdown(&self) -> Result<(), SubagentError>
```

Stop all followers and the bridge hub listener cleanly.

Implements:

```rust
impl Drop for SubagentSupervisor
```

## struct `Subagents`

`src/subagents.rs`

```rust
pub struct Subagents {
    /* private fields */
}
```

Shared coordinator owning the remote subagent store, T3 MCP client, and reverse-bridge broker.

### `Subagents::open`

```rust
pub async fn open(db_path: PathBuf, registry: Arc<Registry>, session_store: Arc<dyn Store>, clock: Arc<dyn Clock>) -> Result<Arc<Self>, SubagentError>
```

Open `subagents.db` and bind to `registry` and `session_store`.

### `Subagents::store`

```rust
pub fn store(&self) -> &Arc<SubagentStore>
```

Durable SQLite task store.

### `Subagents::broker`

```rust
pub fn broker(&self) -> &Arc<BridgeBroker>
```

Reverse-bridge broker.

### `Subagents::mcp`

```rust
pub fn mcp(&self) -> &Arc<T3McpClient>
```

T3 Code `/mcp` HTTP client.

### `Subagents::notify_supervisor`

```rust
pub fn notify_supervisor(&self)
```

Wake the background supervisor immediately after launching, following up, or reconfiguring.

### `Subagents::current_settings`

```rust
pub fn current_settings(&self) -> Result<Arc<SubagentSettings>, SettingsError>
```

Read and cache `[subagents]` settings for the current registry view.

### `Subagents::policy_markdown`

```rust
pub fn policy_markdown(&self) -> Option<String>
```

Render the stable delegation policy and configured peer roster for owner context.

Live connectivity (`online`/`offline`) is intentionally omitted here so the prompt head
stays deterministic across rounds for provider prefix caching; `subagent_peers` reports
live bridge status on demand.

## struct `SystemClock`

`src/clock.rs`

```rust
pub struct SystemClock;
```

Host wall clock; Log order is assigned independently by the Session.

Implements:

```rust
impl Clock for SystemClock
```

## fn `blob_path`

`src/store/blob.rs`

```rust
pub fn blob_path(blobs: &std::path::Path, hash: &taco_core::ContentHash) -> std::path::PathBuf
```

Address a blob without opening the store.

## fn `development_tool_specs`

`src/tools/development.rs`

```rust
pub fn development_tool_specs() -> Result<Vec<ToolSpec>, SchemaError>
```

The development tools' declarations, available before their handlers exist.

The registry needs the names before it binds the handlers.

## fn `development_tools`

`src/tools/development.rs`

```rust
pub fn development_tools(development: std::sync::Arc<crate::development::Development>, registry: std::sync::Arc<taco_kernel::Registry>) -> Result<Vec<std::sync::Arc<dyn Tool>>, SchemaError>
```

The development tools, running the same operations as the CLI.

## fn `memory_tool_specs`

`src/memory/tools.rs`

```rust
pub fn memory_tool_specs() -> Result<Vec<ToolSpec>, SchemaError>
```

The memory tools' declarations, available before their handlers exist.

## fn `memory_tools`

`src/memory/tools.rs`

```rust
pub fn memory_tools(memories: std::sync::Arc<super::Memories>) -> Result<Vec<std::sync::Arc<dyn Tool>>, SchemaError>
```

The memory tools, `memory_save`, `memory_update`, `memory_forget` and `memory_search`, acting
on `memories`.

## fn `native_tools`

`src/tools.rs`

```rust
pub fn native_tools(node: taco_core::NodeId) -> Result<Vec<std::sync::Arc<dyn Tool>>, taco_core::SchemaError>
```

The native tools: the file tools, `message_send` and `shell_exec`, with paths resolved against
each Round's working directory.

They share the working-directory checks and ordinary Tool dispatch.

## fn `native_tools_with_offload`

`src/tools.rs`

```rust
pub fn native_tools_with_offload(node: taco_core::NodeId, offload: crate::offload::OffloadAccess) -> Result<Vec<std::sync::Arc<dyn Tool>>, taco_core::SchemaError>
```

The native tools bound to `offload` so `shell_exec` can dispatch `target = "remote"` calls.

## fn `notepad_tool_specs`

`src/notepad.rs`

```rust
pub fn notepad_tool_specs() -> Result<Vec<taco_core::ToolSpec>, taco_core::SchemaError>
```

Tool specification of `notepad` for host reservation.

## fn `notepad_tools`

`src/notepad.rs`

```rust
pub fn notepad_tools(notepad: std::sync::Arc<Notepad>) -> Result<Vec<std::sync::Arc<dyn Tool>>, taco_core::SchemaError>
```

Construct the `notepad` tool bound to `notepad`.

## fn `profile_instruction_files`

`src/context.rs`

```rust
pub async fn profile_instruction_files(directory: &std::path::Path) -> ProfileInstructionFiles
```

List the files in this `profiles` directory, each with the profile it would serve.

## fn `run_bridge_worker`

`src/subagents/bridge/worker.rs`

```rust
pub async fn run_bridge_worker(config: super::BridgeWorkerConfig, stop: tokio_util::sync::CancellationToken) -> Result<(), BridgeWorkerError>
```

Run the outbound `taco bridge` loop until `stop` is cancelled and in-flight calls complete.

## fn `self_status_spec`

`src/development/call.rs`

```rust
pub fn self_status_spec() -> taco_core::ToolSpec
```

The declaration of `self_status`, whose handler belongs to the application.

## fn `skill_tool_specs`

`src/skills/tools.rs`

```rust
pub fn skill_tool_specs() -> Result<Vec<taco_core::ToolSpec>, taco_core::SchemaError>
```

Declarations of `skill_view` and `skill_manage` for host tool reservation.

## fn `skill_tools`

`src/skills/tools.rs`

```rust
pub fn skill_tools(skills: std::sync::Arc<super::Skills>) -> Result<Vec<std::sync::Arc<dyn Tool>>, taco_core::SchemaError>
```

Construct the host's `skill_view` and `skill_manage` tools bound to `skills`.

## fn `snapshot_database`

`src/sqlite.rs`

```rust
pub fn snapshot_database(source: &std::path::Path, destination: &std::path::Path) -> Result<(), SqliteSnapshotError>
```

Produce a consistent, WAL-free snapshot of `source` at `destination` via `VACUUM INTO`.

## fn `subagent_tool_specs`

`src/subagents/tools/specs.rs`

```rust
pub fn subagent_tool_specs() -> Result<Vec<taco_core::ToolSpec>, taco_core::SchemaError>
```

Tool specifications reserved by the host for remote subagent orchestration.

## fn `subagent_tools`

`src/subagents/tools.rs`

```rust
pub fn subagent_tools(subagents: std::sync::Arc<super::Subagents>) -> Result<Vec<std::sync::Arc<dyn Tool>>, taco_core::SchemaError>
```

Construct the six native subagent orchestration tools bound to `subagents`.

## fn `verify_database`

`src/sqlite.rs`

```rust
pub fn verify_database(path: &std::path::Path) -> Result<(), SqliteSnapshotError>
```

Verify that `path` opens cleanly as a non-corrupt SQLite database.

## const `LIFELINE`

`src/tools.rs`

```rust
pub const LIFELINE: [&str; 8] = _;
```

The repair tools that every reply must offer, unless its profile sets
`requires_lifeline = false`.

They are the minimum the Agent needs to repair Taco, in safe mode and in ordinary operation.

## const `TABLE_OWNERS`

`src/lib.rs`

```rust
pub const TABLE_OWNERS: [taco_kernel::TableOwner; 5] = _;
```

Configuration ownership for the host components assembled by the application.

# module `taco_host::channel`

`src/channel.rs`

Connections between a messaging protocol and Sessions.

A connection owns its routing state; adapters own only protocol interpretation.

- struct `channel::Channel` — A running connection.
- enum `channel::ChannelError` — Why a connection stopped or could not start.
- struct `channel::ChannelFailure` — Why a connection failed, and the recorded mapper call responsible, when one exists.
- enum `channel::ChannelState` — Where a configured connection is in its life.
- struct `channel::ChannelStatus` — A connection's state, and the deliveries that failed for good.
- struct `channel::ChannelSupervisor` — Maintains the configured connections and joins each old owner before replacing it.
- struct `channel::ConnectionSettings` — One configured account and its host routing policy.
- const `channel::TABLE_OWNER` — Named connection tables, interpreted by the host and admitted by the registry.

## struct `channel::Channel`

`src/channel.rs`

```rust
pub struct Channel {
    /* private fields */
}
```

A running connection.

Shutdown signals the connection actor and all its helpers, then waits for them.

### `channel::Channel::start`

```rust
pub fn start(kernel: Arc<Kernel>, adapter: Arc<dyn Adapter>, settings: ConnectionSettings, code: CodeRef, clock: Arc<dyn Clock>, build: crate::status::HostBuild) -> Self
```

Start the connection; it carries addressed messages to Sessions and their replies back
until shutdown.

### `channel::Channel::status`

```rust
pub async fn status(&self) -> Result<ChannelStatus, KernelError>
```

The connection's state and its latest failed deliveries.

### `channel::Channel::shutdown`

```rust
pub async fn shutdown(&self) -> Result<(), ChannelError>
```

Stop the connection and wait until it and its helpers have stopped.

Implements:

```rust
impl Drop for Channel
```

## enum `channel::ChannelError`

`src/channel.rs`

```rust
pub enum ChannelError {
    Kernel(taco_kernel::KernelError),
    State(serde_json::Error),
    Protocol(taco_kernel::ChannelCallError),
    Task(String),
    Unjoined(tokio::task::JoinError),
    Config(String),
}
```

Why a connection stopped or could not start.

- `Kernel` — The kernel failed to accept input or report Session facts.
- `State` — The stored connection state cannot be read.
- `Protocol` — The protocol failed in a way that stops the connection.
- `Task` — A task of the connection stopped unexpectedly.
- `Unjoined` — The owner did not complete cleanup, so its helpers may still be running.
- `Config` — The channel's configuration is invalid, such as a malformed bot token.

Implements:

```rust
impl Debug for ChannelError
impl Display for ChannelError
impl Error for ChannelError
impl From<&ChannelError> for ChannelFailure
impl From<ChannelCallError> for ChannelError
impl From<Error> for ChannelError
impl From<KernelError> for ChannelError
```

## struct `channel::ChannelFailure`

`src/channel.rs`

```rust
pub struct ChannelFailure {
    pub reason: String,
    pub origin: Option<MappingOrigin>,
}
```

Why a connection failed, and the recorded mapper call responsible, when one exists.

- `reason` — The failure as the owner reads it.
- `origin` — The recorded mapper call responsible, when one exists.

Implements:

```rust
impl Clone for ChannelFailure
impl From<&ChannelError> for ChannelFailure
impl Serialize for ChannelFailure
```

## enum `channel::ChannelState`

`src/channel.rs`

```rust
pub enum ChannelState {
    Opening {
        retrying: Option<ChannelFailure>,
    },
    Running,
    Stopped {
        failure: Option<ChannelFailure>,
    },
    Duplicate {
        owner: String,
    },
}
```

Where a configured connection is in its life.

- `Opening` — Identifying the account; while it retries, the latest retryable failure.
  - `retrying` — The failure the next attempt follows, absent before any failed.
- `Running` — Receiving and delivering.
- `Stopped` — Stopped by shutdown or a change, or on a failure that needs the owner.
  - `failure` — Why it stopped, when it stopped on a failure.
- `Duplicate` — Not started, because another connection already owns the account.
  - `owner` — The connection that owns the account.

Implements:

```rust
impl Clone for ChannelState
impl Serialize for ChannelState
```

## struct `channel::ChannelStatus`

`src/channel.rs`

```rust
pub struct ChannelStatus {
    pub name: String,
    pub key: Option<String>,
    pub state: ChannelState,
    pub menu_failure: Option<String>,
    pub recent_failures: Vec<taco_kernel::DeliveryStatus>,
}
```

A connection's state, and the deliveries that failed for good.

- `name` — The connection's name in the `channel` table.
- `key` — The account's state key, `<protocol>:<account>`, once the mapper identified it.
- `state` — Where the connection is in its life.
- `menu_failure` — Why publishing the protocol command menu failed; the connection continues running.
- `recent_failures` — The latest deliveries that failed for good.

Implements:

```rust
impl Serialize for ChannelStatus
```

## struct `channel::ChannelSupervisor`

`src/channel/supervisor.rs`

```rust
pub struct ChannelSupervisor {
    /* private fields */
}
```

Maintains the configured connections and joins each old owner before replacing it.

### `channel::ChannelSupervisor::start`

```rust
pub fn start(kernel: Arc<Kernel>, store: Arc<dyn Store>, clock: Arc<dyn Clock>, build: crate::status::HostBuild) -> Self
```

Follow the registry's active view, opening accounts through their fixed mapper code.

### `channel::ChannelSupervisor::status`

```rust
pub async fn status(&self) -> Result<Vec<ChannelStatus>, KernelError>
```

Status for every configured connection, including account and menu failures.

### `channel::ChannelSupervisor::shutdown`

```rust
pub async fn shutdown(&self) -> Result<(), ChannelError>
```

Signal stop and wait until every connection and its helpers have stopped.

Implements:

```rust
impl Drop for ChannelSupervisor
```

## struct `channel::ConnectionSettings`

`src/channel/settings.rs`

```rust
pub struct ConnectionSettings {
    pub plugin: taco_core::PluginName,
    pub base_url: taco_core::BaseUrl,
    pub owner: String,
    pub secrets: std::collections::BTreeMap<String, String>,
    pub context: usize,
    pub group_profile: Option<taco_core::ProfileName>,
    pub private_realms: std::collections::BTreeSet<String>,
    pub show_children: bool,
    pub name: String,
}
```

One configured account and its host routing policy.

- `plugin` — Registered mapper plugin.
- `base_url` — Service origin, with an optional base path.
- `owner` — Protocol ID of the owner.
- `secrets` — Credential names mapped to environment variable names.
- `context` — Maximum number of earlier group messages quoted with the next input.
- `group_profile` — Profile for the Sessions this connection creates for groups; absent, it serves private
  conversations only.
- `private_realms` — IDs of the realms private to the owner, such as Discord server IDs; each conversation in
  them is private and gets its own root Session.

  IDs are nonblank and matched exactly; an empty set leaves privacy to the protocol.
- `show_children` — Whether to open a conversation for a child Session that works for its parent while the
  parent shows here; defaults to true.

  Disabling this leaves conversations already opened in use until their child is archived.
- `name` — The connection's name in the `channel` table; a Session it creates without a name of the
  conversation's own is named after it and the conversation.

Implements:

```rust
impl Clone for ConnectionSettings
impl<'de> Deserialize<'de> for ConnectionSettings
impl Eq for ConnectionSettings
impl PartialEq for ConnectionSettings
impl Serialize for ConnectionSettings
```

## const `channel::TABLE_OWNER`

`src/channel/settings.rs`

```rust
pub const TABLE_OWNER: taco_kernel::TableOwner = _;
```

Named connection tables, interpreted by the host and admitted by the registry.

# module `taco_host::development`

`src/development.rs`

Turns the plugin sources and `config.toml` in a home into registrations, and registered versions
back into files.

The owner and the Agent edit those files; what is registered and what runs live in Taco's store,
and only the registry changes them.

- module `development::tree` — A directory as an exact value: file bytes by canonical relative path.
- struct `development::AgentReason` — A suggested call's reason, which the Agent writes.
- struct `development::Applied` — The result of an apply: what was registered, and what each build did.
- struct `development::ApplyArguments` — The arguments of `self_apply`.
- enum `development::BuildFailure` — Why one plugin's source did not build.
- struct `development::BuildResult` — What happened to one plugin source during an apply.
- struct `development::Comparison` — How the files of two sides differ, and what to do about it.
- enum `development::ComparisonMode` — Which pair of sides a comparison has.
- struct `development::ConfigurationUnit` — The three layers of `config.toml`.
- enum `development::ContentFailure` — Why content cannot be read; other failures stop the comparison.
- struct `development::ContentUnavailable` — One side's content that cannot be read, and why.
- struct `development::Development` — Entry point for the plugin development tools in one home.
- enum `development::DevelopmentCall` — One parsed call of a development tool.
- enum `development::DevelopmentError` — Why a development operation failed.
- struct `development::DevelopmentStatus` — The three layers of every plugin and of `config.toml`, observed once.
- enum `development::DevelopmentTool` — A development tool that this crate implements; `self_status` belongs to the application.
- struct `development::EntryError` — A file or directory in the home that cannot be used as it is.
- enum `development::EntryProblem` — What is wrong with a file or directory in the home.
- struct `development::FactorySources` — The source of each factory plugin, as the host ships it.
- struct `development::Failed` — A failed development operation; its message says what failed, what was left behind, and what to do next.
- struct `development::FileDiff` — One file that differs.
- enum `development::FileDifference` — How a file differs between the two sides.
- struct `development::Following` — Keeps a manual in step with the registry until shutdown.
- struct `development::History` — The answer to a history request.
- enum `development::HistoryPoint` — One side of a comparison: what a registration accepted, or what the home holds now.
- enum `development::HistoryQuery` — What a history request asks for: a page of registrations, or a comparison of two sides.
- enum `development::HomeComparison` — How `config.toml` or a plugin directory in the home compares with what is registered.
- struct `development::HomePlugin` — How a plugin in the home compares with what is registered.
- struct `development::Invocation` — A suggested call, serialized only where a document or JSON result is written.
- struct `development::Manual` — Writes the manual of one home.
- enum `development::Operation` — The development operation that failed; it decides what a failure left behind and how to repeat the operation.
- struct `development::PluginUnit` — The three layers of one plugin; a layer is absent when the plugin is not in it.
- struct `development::RegisteredUnit` — What the latest registration holds for one plugin.
- struct `development::RenameArguments` — The arguments of `plugin_rename`.
- struct `development::RewindArguments` — The arguments of `self_rewind`.
- struct `development::RewindConflict` — What keeps a rewind from writing one path.
- struct `development::Rewound` — What a rewind wrote back into the home.
- struct `development::ScaffoldArguments` — The arguments of `plugin_scaffold`.
- struct `development::Sdk` — The plugin SDK sources embedded in the host binary, written to `sdk/` in each home.
- enum `development::SettingsComparison` — How a plugin's table in `config.toml` compares with the registered settings.
- struct `development::StatusArguments` — The arguments of `self_status`, which takes none.
- enum `development::SuggestedArguments` — The arguments of a suggested call.
- enum `development::ToolchainProblem` — Why the SDK's toolchain cannot build plugins on this machine.
- struct `development::UnitDiff` — How one unit differs between the two sides: `config.toml` or a plugin directory.
- fn `development::registration_document` — A registration as the Markdown document a tool result shows.
- fn `development::self_status_spec` — same as `self_status_spec`
- type `development::FactoryFiles` — One factory plugin's shipped files, as paths relative to its directory and their bytes.
- const `development::APPLY` — Name of the tool that registers every change in the home.
- const `development::HISTORY` — Name of the tool that lists registrations and compares versions of the home's files.
- const `development::HISTORY_PAGE_SIZE` — How many registrations one page of the history lists.
- const `development::MANUAL_DIRECTORY` — The directory under the home that holds the manual.
- const `development::RENAME` — Name of the tool that renames a plugin together with its directory.
- const `development::REWIND` — Name of the tool that writes an earlier registration's files back into the home.
- const `development::SCAFFOLD` — Name of the tool that creates a plugin directory in the home.
- const `development::STATUS` — Name of the tool that shows Taco's state and what needs attention.

## struct `development::AgentReason`

`src/development/arguments.rs`

```rust
pub struct AgentReason;
```

A suggested call's reason, which the Agent writes.

It serializes as the placeholder that reason parsing rejects, so a suggestion copied unchanged
cannot register.

Implements:

```rust
impl Clone for AgentReason
impl Copy for AgentReason
impl Debug for AgentReason
impl Eq for AgentReason
impl PartialEq for AgentReason
impl Serialize for super::AgentReason
```

## struct `development::Applied`

`src/development.rs`

```rust
pub struct Applied {
    pub registered: Option<taco_kernel::Registered>,
    pub builds: Vec<BuildResult>,
    pub text_only: Vec<taco_core::IntentPath>,
}
```

The result of an apply: what was registered, and what each build did.

- `registered` — The registration; absent when nothing differs from what is registered and no factory plugin
  has newer host code to follow.
- `builds` — One result for each plugin source that differs from what is registered or was built with an
  earlier SDK; unchanged sources are skipped.
- `text_only` — Plugin directories or `config.toml` whose bytes changed but whose meaning did not, as when
  only a comment was edited; they stay unregistered.

### `development::Applied::document`

`src/development/render/actions.rs`

```rust
pub fn document(&self) -> String
```

The apply as the Markdown document a tool result shows.

Implements:

```rust
impl Serialize for Applied
```

## struct `development::ApplyArguments`

`src/development/arguments.rs`

```rust
pub struct ApplyArguments<R = taco_core::Reason> {
    pub reason: R,
}
```

The arguments of `self_apply`.

- `reason` — Why this change is registered, in one sentence; history shows it.

Implements:

```rust
impl<R: Clone> Clone for ApplyArguments<R>
impl<R: Debug> Debug for ApplyArguments<R>
impl<'de, R> Deserialize<'de> for ApplyArguments<R> where R: Deserialize<'de>
impl<R: Eq> Eq for ApplyArguments<R>
impl<R> JsonSchema for ApplyArguments<R> where R: schemars::JsonSchema
impl<R: PartialEq> PartialEq for ApplyArguments<R>
impl<R> Serialize for ApplyArguments<R> where R: Serialize
```

## enum `development::BuildFailure`

`src/development/error.rs`

```rust
pub enum BuildFailure {
    Cargo {
        stage: &'static str,
        diagnostics: Vec<String>,
        log: std::path::PathBuf,
    },
    NoArtifact(std::path::PathBuf),
    EmptySettings(taco_kernel::LoadError),
    SourceChanged,
    Toolchain {
        channel: String,
        problem: ToolchainProblem,
    },
    Offload(String),
}
```

Why one plugin's source did not build.

- `Cargo` — A Cargo command failed.
  - `stage` — The command: `clippy`, `build` or `doc`.
  - `diagnostics` — Diagnostic excerpts, or the error output when Cargo reported none.
  - `log` — Where Cargo's complete output is stored.
- `NoArtifact` — Cargo succeeded but produced no Wasm component for the plugin; the path is the stored log.
- `EmptySettings` — The component does not load with an empty configuration, which every plugin must accept.
- `SourceChanged` — Files in the source directory changed while the build was reading them.
- `Toolchain` — The pinned Rust toolchain cannot build plugins on this machine.

  This is checked before Cargo runs. Installing a toolchain downloads it, so the owner repairs
  this.
  - `channel` — The toolchain the SDK pins, as rustup names it.
  - `problem` — What is missing or wrong.
- `Offload` — Offloading compilation to the configured remote VM failed.

Implements:

```rust
impl Debug for BuildFailure
impl Display for BuildFailure
impl Error for BuildFailure
```

## struct `development::BuildResult`

`src/development/build.rs`

```rust
pub struct BuildResult {
    pub name: taco_core::PluginName,
    pub reused: bool,
    pub code_changed: bool,
    pub diagnostics: Vec<String>,
    pub log: Option<std::path::PathBuf>,
}
```

What happened to one plugin source during an apply.

- `name` — Plugin whose source was built or reused.
- `reused` — Whether a stored build of the same source and SDK was used, so Cargo did not run.
- `code_changed` — Whether the component differs from the registered one, or none is registered; only then is
  the new code registered.
- `diagnostics` — At most `BUILD_DIAGNOSTICS` distinct compiler messages, errors first; empty when the build
  was reused.
- `log` — Path to Cargo's complete output, retained until the build directory is cleaned; absent on reuse.

Implements:

```rust
impl Serialize for BuildResult
```

## struct `development::Comparison`

`src/development/history.rs`

```rust
pub struct Comparison {
    pub from: Option<HistoryPoint>,
    pub to: HistoryPoint,
    pub mode: ComparisonMode,
    pub units: Vec<UnitDiff>,
    pub conflicting_paths: Vec<IntentPath>,
    pub next: Option<crate::status::Steps>,
}
```

How the files of two sides differ, and what to do about it.

- `from` — The side the comparison starts from; absent only before the first registration.
- `to` — The side the comparison ends at.
- `mode` — Which pair of sides this is, which decides the suggested steps.
- `units` — One entry for each unit that differs: `config.toml` or a plugin directory.
- `conflicting_paths` — Directories that two plugins would both need, so no rewind can write them.
- `next` — What to do about the differences, if anything.

  Actions include only paths addressable by the rewind tool.

Implements:

```rust
impl Serialize for Comparison
```

## enum `development::ComparisonMode`

`src/development/history.rs`

```rust
pub enum ComparisonMode {
    HomeChanges,
    RewindPreview,
    Registrations,
}
```

Which pair of sides a comparison has.

- `HomeChanges` — The latest registration against the home: the edits not yet registered.
- `RewindPreview` — The home against a registration: what a rewind to that registration would write.
- `Registrations` — Any other pair, such as two registrations.

Implements:

```rust
impl Eq for ComparisonMode
impl PartialEq for ComparisonMode
impl Serialize for ComparisonMode
```

## struct `development::ConfigurationUnit`

`src/development/status.rs`

```rust
pub struct ConfigurationUnit {
    pub running: taco_core::RegistrationId,
    pub registered: taco_core::RegistrationId,
    pub home: super::HomeComparison,
    pub invalid: Vec<taco_kernel::SettingsError>,
    pub unavailable_uses: Vec<taco_kernel::UnservedUse>,
}
```

The three layers of `config.toml`.

- `running` — Registration of the configuration in use; it differs from the registered one after a
  rollback.
- `registered` — Registration of the configuration the latest registrations selected.
- `home` — How `config.toml` in the home compares with the registered configuration.
- `invalid` — Tables in the running configuration that this host cannot interpret.
- `unavailable_uses` — Configured uses that no running plugin can serve now.

Implements:

```rust
impl Serialize for ConfigurationUnit
```

## enum `development::ContentFailure`

`src/development/history/content.rs`

```rust
pub enum ContentFailure {
    Missing {
        hash: ContentHash,
    },
    Corrupt {
        reason: String,
    },
    Unreadable(crate::development::EntryError),
}
```

Why content cannot be read; other failures stop the comparison.

- `Missing` — Taco's store no longer has the content; stored blobs are removable history.
  - `hash` — The address of the missing content.
- `Corrupt` — The stored content cannot be read back.
  - `reason` — What is malformed.
- `Unreadable` — The files in the home cannot be read.

Implements:

```rust
impl Debug for ContentFailure
impl Serialize for ContentFailure
```

## struct `development::ContentUnavailable`

`src/development/history/content.rs`

```rust
pub struct ContentUnavailable {
    pub point: super::HistoryPoint,
    pub cause: ContentFailure,
}
```

One side's content that cannot be read, and why.

- `point` — The side whose content cannot be read.
- `cause` — Why it cannot be read.

Implements:

```rust
impl Debug for ContentUnavailable
impl Serialize for ContentUnavailable
```

## struct `development::Development`

`src/development.rs`

```rust
pub struct Development {
    /* private fields */
}
```

Entry point for the plugin development tools in one home.

Operations that write files or register run one at a time; status and history do not wait for
them.

### `development::Development::history`

`src/development/history.rs`

```rust
pub async fn history(&self, registry: &Registry, query: HistoryQuery) -> Result<History, Failed>
```

Compare file values by plugin identity; names only locate their current paths.

### `development::Development::open`

`src/development/registration.rs`

```rust
pub async fn open(&self, deps: RegistryDeps) -> Result<Arc<Registry>, Failed>
```

Restore accepted behavior, then offer host changes through ordinary registration.

### `development::Development::apply`

`src/development/registration.rs`

```rust
pub async fn apply(&self, registry: &Registry, initiator: Initiator, cancel: &CancellationToken) -> Result<Applied, Failed>
```

Capture source and configuration once, then offer the complete change to the registry.

### `development::Development::rename`

`src/development/rename.rs`

```rust
pub async fn rename(&self, registry: &Registry, name: &PluginName, to: &PluginName, initiator: Initiator, cancel: &CancellationToken) -> Result<Registered, Failed>
```

Move `plugins/<name>` to `plugins/<to>` and register the new name in one operation.

### `development::Development::rewind`

`src/development/rewind.rs`

```rust
pub async fn rewind(&self, registry: &Registry, arguments: RewindArguments, cancel: &CancellationToken) -> Result<Rewound, Failed>
```

Write the files of `arguments.registration` back to the selected paths; nothing is
registered.

### `development::Development::scaffold`

`src/development/scaffold.rs`

```rust
pub async fn scaffold(&self, registry: &Registry, name: &PluginName) -> Result<Vec<PathBuf>, Failed>
```

Write a plugin directory without registering an identity or changing running code.

A factory plugin that follows the host starts from its shipped source: from the next
registration it is ordinary source and no longer follows. Any other free name starts from
the tool template.

### `development::Development::status`

`src/development/status.rs`

```rust
pub async fn status(&self, registry: &Registry) -> Result<DevelopmentStatus, Failed>
```

Inspect source and registry facts without building or changing either of them.

### `development::Development::new`

```rust
pub fn new(home: PathBuf, sdk: Sdk, factory: FactorySources, manual: Manual, store: Arc<SqliteStore>, runtime: Arc<dyn Runtime>) -> Arc<Self>
```

Bind development to `home`; nothing is read or written until an operation runs.

### `development::Development::manual`

```rust
pub fn manual(&self) -> &Arc<Manual>
```

The manual of this home, which every registration made here rewrites before it returns.

### `development::Development::initialize`

```rust
pub async fn initialize(home: &Path) -> Result<(), EntryError>
```

Create `plugins/` in a new home; an existing directory is left as it is.

## enum `development::DevelopmentCall`

`src/development/call.rs`

```rust
pub enum DevelopmentCall<R = taco_core::Reason> {
    Apply(super::ApplyArguments<R>),
    History(super::HistoryQuery),
    Rewind(super::RewindArguments),
    Rename(super::RenameArguments<R>),
    Scaffold(super::ScaffoldArguments),
}
```

One parsed call of a development tool.

Suggestions use `AgentReason` where the Agent writes.

- `Apply` — A call of `self_apply`.
- `History` — A call of `self_history`.
- `Rewind` — A call of `self_rewind`.
- `Rename` — A call of `plugin_rename`.
- `Scaffold` — A call of `plugin_scaffold`.

### `development::DevelopmentCall::tool`

```rust
pub fn tool(&self) -> DevelopmentTool
```

The tool this call is for.

Implements:

```rust
impl<R: Clone> Clone for DevelopmentCall<R>
impl<R: Debug> Debug for DevelopmentCall<R>
impl<R: Eq> Eq for DevelopmentCall<R>
impl<R: PartialEq> PartialEq for DevelopmentCall<R>
impl<R> Serialize for DevelopmentCall<R> where R: Serialize
```

## enum `development::DevelopmentError`

`src/development/error.rs`

```rust
pub enum DevelopmentError {
    Entry(EntryError),
    Build {
        name: taco_core::PluginName,
        failure: BuildFailure,
    },
    Registry(taco_kernel::RegistryError),
    Store(taco_kernel::StoreError),
    Corrupt(String),
    Host(String),
    NameTaken {
        name: taco_core::PluginName,
    },
    DirectoryExists {
        name: taco_core::PluginName,
    },
    NoSource {
        name: taco_core::PluginName,
    },
    AmbiguousRename {
        missing: Vec<taco_core::PluginName>,
        added: Vec<taco_core::PluginName>,
        latest: taco_core::RegistrationId,
    },
    Preparation(Vec<DevelopmentError>),
    Moved(Box<DevelopmentError>),
    Partial {
        written: Vec<std::path::PathBuf>,
        source: Box<DevelopmentError>,
    },
    RewindRefused {
        conflicts: Vec<super::RewindConflict>,
        selected: Vec<taco_core::IntentPath>,
    },
    RewindPath {
        path: taco_core::IntentPath,
    },
    RewindCollision {
        path: taco_core::IntentPath,
    },
    RewindContent {
        path: taco_core::IntentPath,
        unavailable: super::ContentUnavailable,
    },
    WriteConflicts {
        path: std::path::PathBuf,
        conflicts: Vec<super::tree::WriteConflict>,
    },
    Cancelled,
}
```

Why a development operation failed.

- `Entry` — A file or directory in the home cannot be used as it is.
- `Build` — A plugin's source did not build.
  - `name` — The plugin whose source did not build.
  - `failure` — How the build failed.
- `Registry` — The registry rejected the change or could not complete it.
- `Store` — Taco's store could not read or write.
- `Corrupt` — Content in Taco's store cannot be read back, such as a malformed file manifest.
- `Host` — The host's own machinery failed, such as starting a process or reading its embedded files.
- `NameTaken` — A new plugin was asked for under a name that is already registered or reserved.
  - `name` — The name asked for.
- `DirectoryExists` — The directory that a new or renamed plugin would take already exists.
  - `name` — The name whose directory exists.
- `NoSource` — A rename was asked for a plugin with no registered source directory to move, such as one
  that follows factory code.
  - `name` — The plugin asked to be renamed.
- `AmbiguousRename` — Registered sources disappeared while new directories appeared; a rename is ambiguous.
  - `missing` — Registered plugins whose directories are gone.
  - `added` — Directories under `plugins/` that no registration has.
  - `latest` — The latest registration, from which the missing directories can be restored.
- `Preparation` — Some sources or `config.toml` could not be prepared; each failure names its subject.
- `Moved` — The rename failed after its directory moved.
- `Partial` — The operation stopped after these file operations completed.
  - `written` — The files and directories written before it stopped.
  - `source` — Why it stopped.
- `RewindRefused` — A rewind would overwrite or remove something no registration holds; nothing was written.
  - `conflicts` — What stands in the way, for each path.
  - `selected` — Every path the rewind selected.
- `RewindPath` — A rewind named a plugin that neither the latest nor the target registration has.
  - `path` — The path as the rewind named it.
- `RewindCollision` — A rewind would write two plugins to the same directory.
  - `path` — The directory both would be written to.
- `RewindContent` — A rewind needs registered content that can no longer be read from Taco's store.
  - `path` — The path the content was to be written to.
  - `unavailable` — Why the content cannot be read.
- `WriteConflicts` — Writing a directory would destroy something the write does not own, such as an ignored file.
  - `path` — The directory being written.
  - `conflicts` — What stands in the way.
- `Cancelled` — The caller cancelled the operation before it finished.

### `development::DevelopmentError::code`

```rust
pub fn code(&self) -> &'static str
```

The stable classification of the failure, decided where each variant is added.

Implements:

```rust
impl Debug for DevelopmentError
impl Display for DevelopmentError
impl Error for DevelopmentError
impl From<EntryError> for DevelopmentError
impl From<InvalidSourcePath> for DevelopmentError
impl From<RegistryError> for DevelopmentError
impl From<StoreError> for DevelopmentError
```

## struct `development::DevelopmentStatus`

`src/development/status.rs`

```rust
pub struct DevelopmentStatus {
    pub registration: taco_core::RegistrationId,
    pub plugins: std::collections::BTreeMap<taco_core::PluginName, PluginUnit>,
    pub configuration: ConfigurationUnit,
    pub recent_registrations: Vec<taco_kernel::RegistrationDetails>,
    pub plugins_unreadable: Option<super::EntryError>,
}
```

The three layers of every plugin and of `config.toml`, observed once.

- `registration` — The latest registration, which the registered layer reflects.
- `plugins` — Every plugin that runs, is registered, or has a directory.
- `configuration` — The three layers of `config.toml`.
- `recent_registrations` — The latest registrations, newest first.
- `plugins_unreadable` — Why the `plugins` directory cannot be listed; the home facts of plugins are then absent.

Implements:

```rust
impl Serialize for DevelopmentStatus
```

## enum `development::DevelopmentTool`

`src/development/call.rs`

```rust
pub enum DevelopmentTool {
    Apply,
    History,
    Rewind,
    Rename,
    Scaffold,
}
```

A development tool that this crate implements; `self_status` belongs to the application.

- `Apply` — `self_apply`.
- `History` — `self_history`.
- `Rewind` — `self_rewind`.
- `Rename` — `plugin_rename`.
- `Scaffold` — `plugin_scaffold`.

### `development::DevelopmentTool::ALL`

```rust
const ALL: [Self; 5] = _;
```

Every development tool.

### `development::DevelopmentTool::name`

```rust
pub const fn name(self) -> &'static str
```

The name the model calls the tool by.

### `development::DevelopmentTool::named`

```rust
pub fn named(name: &str) -> Option<Self>
```

The tool called `name`, if there is one.

### `development::DevelopmentTool::parse`

```rust
pub fn parse(self, arguments: Map<String, Value>) -> Result<DevelopmentCall, Failure>
```

Parse the arguments of a call to this tool.

Execution uses this parser and no other.

### `development::DevelopmentTool::spec`

```rust
pub fn spec(self) -> Result<ToolSpec, SchemaError>
```

The tool's declaration: its name, description, argument schema and effect.

Implements:

```rust
impl Clone for DevelopmentTool
impl Copy for DevelopmentTool
impl Debug for DevelopmentTool
impl Eq for DevelopmentTool
impl PartialEq for DevelopmentTool
```

## struct `development::EntryError`

`src/development/error.rs`

```rust
pub struct EntryError {
    pub path: std::path::PathBuf,
    pub problem: EntryProblem,
}
```

A file or directory in the home that cannot be used as it is.

- `path` — The file or directory.
- `problem` — What is wrong with it.

Implements:

```rust
impl Clone for EntryError
impl Debug for EntryError
impl Display for EntryError
impl Eq for EntryError
impl Error for EntryError
impl From<EntryError> for DevelopmentError
impl PartialEq for EntryError
impl Serialize for EntryError
```

## enum `development::EntryProblem`

`src/development/error.rs`

```rust
pub enum EntryProblem {
    Io(String),
    NotDirectory,
    NotRegular,
    NotUtf8,
    UnsupportedName,
    NotText,
    IgnoreRule(String),
    NotPluginName,
    Toml(String),
    ReadmeMarkers,
}
```

What is wrong with a file or directory in the home.

- `Io` — The operating system refused to read or write it; the text is its message.
- `NotDirectory` — A plugin's source is a file or a symbolic link where a directory must be.
- `NotRegular` — A source directory holds something other than files and directories, such as a symbolic
  link.
- `NotUtf8` — Its name is not valid UTF-8.
- `UnsupportedName` — Its name cannot be part of a source path.

  Source paths use `/` as their only separator, so names cannot contain `\\`.
- `NotText` — Its content is not UTF-8 text.
- `IgnoreRule` — A `.gitignore` rule cannot be parsed; the text is the parser's message.
- `NotPluginName` — A directory under `plugins/` whose name is not a valid plugin name.
- `Toml` — `config.toml` cannot be parsed; the text is the parser's message.
- `ReadmeMarkers` — A plugin's README has only one marker of its generated section, or both in the wrong order.

Implements:

```rust
impl Clone for EntryProblem
impl Debug for EntryProblem
impl Display for EntryProblem
impl Eq for EntryProblem
impl Error for EntryProblem
impl PartialEq for EntryProblem
impl Serialize for EntryProblem
```

## struct `development::FactorySources`

`src/development/scaffold.rs`

```rust
pub struct FactorySources(/* private field */);
```

The source of each factory plugin, as the host ships it.

### `development::FactorySources::new`

```rust
pub fn new(sources: &[(&str, &FactoryFiles)]) -> Result<Self, DevelopmentError>
```

Read the embedded sources, keyed by the factory plugin's name.

Implements:

```rust
impl Default for FactorySources
```

## struct `development::Failed`

`src/development/error.rs`

```rust
pub struct Failed {
    pub operation: Operation,
    pub error: Box<DevelopmentError>,
}
```

A failed development operation; its message says what failed, what was left behind, and what
to do next.

- `operation` — The operation that failed, which decides how to repeat it.
- `error` — Why it failed.

### `development::Failed::next`

`src/development/error/next.rs`

```rust
pub fn next(&self) -> Steps
```

What to do about the failure: repair what it left behind, then repeat the operation.

### `development::Failed::code`

```rust
pub fn code(&self) -> &'static str
```

The stable classification of the error that failed the operation.

Implements:

```rust
impl Debug for Failed
impl Display for Failed
impl Error for Failed
```

## struct `development::FileDiff`

`src/development/history.rs`

```rust
pub struct FileDiff {
    pub path: String,
    pub change: FileDifference,
}
```

One file that differs.

- `path` — The file's path in the home, such as `config.toml` or `plugins/web/src/lib.rs`.
- `change` — How it differs.

Implements:

```rust
impl Serialize for FileDiff
```

## enum `development::FileDifference`

`src/development/history.rs`

```rust
pub enum FileDifference {
    Text {
        diff: String,
    },
    AddedEmpty,
    RemovedEmpty,
    Binary,
}
```

How a file differs between the two sides.

- `Text` — The file is text on both sides.
  - `diff` — The change as a unified diff.
- `AddedEmpty` — An empty file was added.
- `RemovedEmpty` — An empty file was removed.
- `Binary` — One side is not text, so the change is not shown line by line.

Implements:

```rust
impl Serialize for FileDifference
```

## struct `development::Following`

`src/development/manual.rs`

```rust
pub struct Following {
    /* private fields */
}
```

Keeps a manual in step with the registry until shutdown.

### `development::Following::shutdown`

```rust
pub async fn shutdown(&self) -> Result<(), tokio::task::JoinError>
```

Stop following, after any write in progress finishes.

Implements:

```rust
impl Drop for Following
```

## struct `development::History`

`src/development/history.rs`

```rust
pub struct History {
    pub registrations: Vec<taco_kernel::RegistrationDetails>,
    pub before: Option<RegistrationId>,
    pub comparison: Option<Comparison>,
    pub timezone: Tz,
}
```

The answer to a history request.

- `registrations` — A page of registrations, newest first, or the registration compared with the one before it.
- `before` — The cursor for older registrations, when more exist.
- `comparison` — The comparison, when one was asked for.
- `timezone` — The owner's time zone, in which registration times are shown.

### `development::History::document`

`src/development/render/history.rs`

```rust
pub fn document(&self) -> String
```

The history as the Markdown document a tool result shows.

Implements:

```rust
impl Serialize for History
```

## enum `development::HistoryPoint`

`src/development/history.rs`

```rust
pub enum HistoryPoint {
    Registration(RegistrationId),
    Home,
}
```

One side of a comparison: what a registration accepted, or what the home holds now.

- `Registration` — The intent a registration accepted.
- `Home` — The files in the home now.

Implements:

```rust
impl Clone for HistoryPoint
impl Copy for HistoryPoint
impl Debug for HistoryPoint
impl<'de> Deserialize<'de> for HistoryPoint
impl Eq for HistoryPoint
impl FromStr for HistoryPoint
impl JsonSchema for HistoryPoint
impl PartialEq for HistoryPoint
impl Serialize for HistoryPoint
```

## enum `development::HistoryQuery`

`src/development/history.rs`

```rust
pub enum HistoryQuery {
    List {
        before: Option<RegistrationId>,
    },
    Compare {
        from: Option<HistoryPoint>,
        to: HistoryPoint,
    },
}
```

What a history request asks for: a page of registrations, or a comparison of two sides.

- `List` — A page of registrations, newest first.
  - `before` — Only registrations older than this one; the newest page when absent.
- `Compare` — The differences between the files of two sides.

  Without `from`, the home is compared with the latest registration, and a registration with
  the one before it.
  - `from` — The side the comparison starts from.
  - `to` — The side the comparison ends at.

### `development::HistoryQuery::new`

```rust
pub fn new(from: Option<HistoryPoint>, to: Option<HistoryPoint>, before: Option<RegistrationId>) -> Result<Self, &'static str>
```

The one rule for the tool's and the CLI's arguments: a cursor lists, and a side compares.

Implements:

```rust
impl Clone for HistoryQuery
impl Debug for HistoryQuery
impl<'de> Deserialize<'de> for HistoryQuery
impl Eq for HistoryQuery
impl JsonSchema for HistoryQuery
impl PartialEq for HistoryQuery
impl Serialize for HistoryQuery
```

## enum `development::HomeComparison`

`src/development/home.rs`

```rust
pub enum HomeComparison {
    Same,
    TextOnly,
    Changed,
    Unbuilt,
    Removed,
    Absent,
    Unreadable(super::EntryError),
}
```

How `config.toml` or a plugin directory in the home compares with what is registered.

Byte equality and meaning are distinct facts; reading a comparison never builds source.

- `Same` — The bytes are the registered ones.
- `TextOnly` — The bytes differ but mean the same, as when only a comment changed; registering them
  registers nothing.
- `Changed` — The bytes differ, and so does what they mean.
- `Unbuilt` — The bytes differ, and no build tells yet whether the code does.
- `Removed` — The registered directory is gone from the home.
- `Absent` — There is no directory and no registered source.
- `Unreadable` — The directory or file cannot be read.

Implements:

```rust
impl Clone for HomeComparison
impl Debug for HomeComparison
impl Eq for HomeComparison
impl PartialEq for HomeComparison
impl Serialize for HomeComparison
```

## struct `development::HomePlugin`

`src/development/home.rs`

```rust
pub struct HomePlugin {
    pub code: HomeComparison,
    pub settings: SettingsComparison,
}
```

How a plugin in the home compares with what is registered.

- `code` — Its source directory against the registered source.
- `settings` — Its table in `config.toml` against the registered settings.

Implements:

```rust
impl Serialize for HomePlugin
```

## struct `development::Invocation`

`src/development/call.rs`

```rust
pub struct Invocation {
    pub tool: &'static str,
    pub arguments: SuggestedArguments,
    pub agent_supplies: Vec<&'static str>,
}
```

A suggested call, serialized only where a document or JSON result is written.

- `tool` — The name of the tool to call.
- `arguments` — The arguments to call it with.
- `agent_supplies` — Arguments the Agent writes itself, such as `reason`; the suggestion holds placeholders.

### `development::Invocation::new`

```rust
pub fn new(call: DevelopmentCall<AgentReason>) -> Self
```

Suggest this call, naming the arguments the Agent writes itself.

### `development::Invocation::status`

```rust
pub fn status() -> Self
```

Suggest reading `self_status`.

Implements:

```rust
impl Clone for Invocation
impl Debug for Invocation
impl Serialize for Invocation
```

## struct `development::Manual`

`src/development/manual.rs`

```rust
pub struct Manual {
    /* private fields */
}
```

Writes the manual of one home.

### `development::Manual::new`

```rust
pub fn new(home: &Path, host: &[(&str, &[u8])], limits: Vec<(String, String)>, store: Arc<SqliteStore>) -> Result<Self, DevelopmentError>
```

Bind the manual of `home` to the documents the host ships, keyed by their path under
`manual/`, and to the limits plugins run within.

### `development::Manual::write`

```rust
pub async fn write(&self, registry: &Registry) -> Result<(), DevelopmentError>
```

Rewrite the manual for what the registry runs now.

### `development::Manual::follow`

```rust
pub fn follow(self: Arc<Self>, registry: Arc<Registry>) -> Following
```

Rewrite the manual after every view the registry publishes, until shutdown.

## enum `development::Operation`

`src/development/error.rs`

```rust
pub enum Operation {
    Apply,
    Startup,
    Rename {
        name: taco_core::PluginName,
        to: taco_core::PluginName,
    },
    Rewind(super::RewindArguments),
    Scaffold,
    History,
    Status,
}
```

The development operation that failed; it decides what a failure left behind and how to
repeat the operation.

- `Apply` — Registering the home as it is now, after building the plugins whose source changed.
- `Startup` — Restoring registered behavior as Taco starts, and registering a new home the first time.
- `Rename` — Renaming a plugin together with its directory.
  - `name` — The plugin's current name.
  - `to` — The name it was to take.
- `Rewind` — Writing parts of the home back to what an earlier registration registered.
- `Scaffold` — Creating a plugin directory from the template.
- `History` — Reading the registration history or comparing two points in it.
- `Status` — Reading how the home, the registrations and what runs compare.

Implements:

```rust
impl Clone for Operation
impl Debug for Operation
```

## struct `development::PluginUnit`

`src/development/status.rs`

```rust
pub struct PluginUnit {
    pub running: Option<taco_kernel::PluginStatus>,
    pub registered: Option<RegisteredUnit>,
    pub home: Option<super::HomePlugin>,
}
```

The three layers of one plugin; a layer is absent when the plugin is not in it.

- `running` — What runs under this name.
- `registered` — What the latest registration holds for this name.
- `home` — How the plugin's directory in the home compares with what is registered.

Implements:

```rust
impl Default for PluginUnit
impl Serialize for PluginUnit
```

## struct `development::RegisteredUnit`

`src/development/status.rs`

```rust
pub struct RegisteredUnit {
    pub plugin: taco_kernel::RegisteredPlugin,
    pub earlier_sdk: bool,
    pub follow_rejection: Option<Vec<taco_kernel::Cause>>,
}
```

What the latest registration holds for one plugin.

- `plugin` — The registered name, identity and code choice.
- `earlier_sdk` — No build of this host's SDK produced the registered code; the next registration rebuilds it.
- `follow_rejection` — Why registering this host's factory code was rejected; every registration retries it.

Implements:

```rust
impl Serialize for RegisteredUnit
```

## struct `development::RenameArguments`

`src/development/arguments.rs`

```rust
pub struct RenameArguments<R = taco_core::Reason> {
    pub name: taco_core::PluginName,
    pub to: taco_core::PluginName,
    pub reason: R,
}
```

The arguments of `plugin_rename`.

- `name` — The plugin's current name.
- `to` — The new name.
- `reason` — Why the plugin is renamed, in one sentence; history shows it.

Implements:

```rust
impl<R: Clone> Clone for RenameArguments<R>
impl<R: Debug> Debug for RenameArguments<R>
impl<'de, R> Deserialize<'de> for RenameArguments<R> where R: Deserialize<'de>
impl<R: Eq> Eq for RenameArguments<R>
impl<R> JsonSchema for RenameArguments<R> where R: schemars::JsonSchema
impl<R: PartialEq> PartialEq for RenameArguments<R>
impl<R> Serialize for RenameArguments<R> where R: Serialize
```

## struct `development::RewindArguments`

`src/development/arguments.rs`

```rust
pub struct RewindArguments {
    pub registration: taco_core::RegistrationId,
    pub paths: Option<Vec<taco_core::IntentPath>>,
}
```

The arguments of `self_rewind`.

- `registration` — The registration whose versions are written back.
- `paths` — The paths to rewind, each `config.toml` or `plugins/<name>` with the plugin's current name.

Implements:

```rust
impl Clone for RewindArguments
impl Debug for RewindArguments
impl<'de> Deserialize<'de> for RewindArguments
impl Eq for RewindArguments
impl JsonSchema for RewindArguments
impl PartialEq for RewindArguments
impl Serialize for RewindArguments
```

## struct `development::RewindConflict`

`src/development/rewind.rs`

```rust
pub struct RewindConflict {
    pub path: taco_core::IntentPath,
    pub conflicts: Vec<super::tree::WriteConflict>,
}
```

What keeps a rewind from writing one path.

- `path` — The path the rewind would write.
- `conflicts` — What stands in the way there.

Implements:

```rust
impl Debug for RewindConflict
impl Serialize for RewindConflict
```

## struct `development::Rewound`

`src/development/rewind.rs`

```rust
pub struct Rewound {
    pub registration: taco_core::RegistrationId,
    pub written: Vec<taco_core::IntentPath>,
    pub removed: Vec<taco_core::IntentPath>,
    pub unchanged: Vec<taco_core::IntentPath>,
}
```

What a rewind wrote back into the home.

- `registration` — The registration whose files were written back.
- `written` — The paths whose files were written.
- `removed` — The plugin directories removed, because the registration had no plugin there.
- `unchanged` — The selected paths that already matched the registration.

### `development::Rewound::document`

`src/development/render/actions.rs`

```rust
pub fn document(&self) -> String
```

The rewind as the Markdown document a tool result shows.

Implements:

```rust
impl Serialize for Rewound
```

## struct `development::ScaffoldArguments`

`src/development/arguments.rs`

```rust
pub struct ScaffoldArguments {
    pub name: taco_core::PluginName,
}
```

The arguments of `plugin_scaffold`.

- `name` — The new plugin's name, or the name of a factory plugin whose source to take.

Implements:

```rust
impl Clone for ScaffoldArguments
impl Debug for ScaffoldArguments
impl<'de> Deserialize<'de> for ScaffoldArguments
impl Eq for ScaffoldArguments
impl JsonSchema for ScaffoldArguments
impl PartialEq for ScaffoldArguments
impl Serialize for ScaffoldArguments
```

## struct `development::Sdk`

`src/development/sdk.rs`

```rust
pub struct Sdk {
    /* private fields */
}
```

The plugin SDK sources embedded in the host binary, written to `sdk/` in each home.

### `development::Sdk::new`

```rust
pub fn new(files: &[(&str, &[u8])]) -> Result<Self, DevelopmentError>
```

Wrap the embedded files, rejecting a path that is not canonical and relative, or a bundle
whose `rust-toolchain.toml` names no channel.

### `development::Sdk::hash`

```rust
pub fn hash(&self) -> ContentHash
```

Content hash of the sources that can change a plugin build, the toolchain included; the
SDK's own `Cargo.lock` is left out.

### `development::Sdk::toolchain`

```rust
pub fn toolchain(&self) -> &str
```

The Rust toolchain every plugin build in a home uses, as rustup names it.

### `development::Sdk::file`

```rust
pub fn file(&self, path: &str) -> Option<&[u8]>
```

One bundled file, such as the manifest or the lock a new plugin starts from.

### `development::Sdk::lock`

```rust
pub fn lock(&self) -> Option<&[u8]>
```

The tested dependency versions a new plugin starts from.

### `development::Sdk::write`

```rust
pub async fn write(&self, home: &Path) -> Result<(), DevelopmentError>
```

Write the SDK to `sdk/` in `home`, replacing whatever is there, edits included.

Implements:

```rust
impl Clone for Sdk
```

## enum `development::SettingsComparison`

`src/development/home.rs`

```rust
pub enum SettingsComparison {
    Same,
    Changed,
    Unknown,
}
```

How a plugin's table in `config.toml` compares with the registered settings.

- `Same` — The table is the registered one.
- `Changed` — The table differs from the registered one.
- `Unknown` — `config.toml` or its plugin tables cannot be read; the reason is reported for `config.toml`.

Implements:

```rust
impl Clone for SettingsComparison
impl Copy for SettingsComparison
impl Debug for SettingsComparison
impl Eq for SettingsComparison
impl PartialEq for SettingsComparison
impl Serialize for SettingsComparison
```

## struct `development::StatusArguments`

`src/development/call.rs`

```rust
pub struct StatusArguments {
}
```

The arguments of `self_status`, which takes none.

Implements:

```rust
impl Clone for StatusArguments
impl Debug for StatusArguments
impl Eq for StatusArguments
impl PartialEq for StatusArguments
impl Serialize for StatusArguments
```

## enum `development::SuggestedArguments`

`src/development/call.rs`

```rust
pub enum SuggestedArguments {
    Development(DevelopmentCall<super::AgentReason>),
    Status(StatusArguments),
}
```

The arguments of a suggested call.

- `Development` — The arguments of a development tool, with placeholders where the Agent writes.
- `Status` — The arguments of `self_status`.

Implements:

```rust
impl Clone for SuggestedArguments
impl Debug for SuggestedArguments
impl Serialize for SuggestedArguments
```

## enum `development::ToolchainProblem`

`src/development/error.rs`

```rust
pub enum ToolchainProblem {
    Missing,
    Target,
    Release {
        found: String,
    },
}
```

Why the SDK's toolchain cannot build plugins on this machine.

- `Missing` — `rustc` fails under the pinned toolchain.
- `Target` — The toolchain has no standard library for `wasm32-wasip2`.
- `Release` — The `rustc` Cargo would use does not go through rustup, so it ignores the pinned toolchain.
  - `found` — The release that `rustc -vV` reports.

Implements:

```rust
impl Debug for ToolchainProblem
impl Display for ToolchainProblem
impl Error for ToolchainProblem
```

## struct `development::UnitDiff`

`src/development/history.rs`

```rust
pub struct UnitDiff {
    pub path: IntentPath,
    pub plugin: Option<PluginId>,
    pub files: Vec<FileDiff>,
    pub unavailable: Option<ContentUnavailable>,
}
```

How one unit differs between the two sides: `config.toml` or a plugin directory.

- `path` — Where the unit is in the home.
- `plugin` — The plugin's identity, which stays the same across renames; absent for `config.toml` and
  for a directory no registration has.
- `files` — The files that differ; empty when one side cannot be read.
- `unavailable` — Why one side cannot be read, if it cannot.

Implements:

```rust
impl Serialize for UnitDiff
```

## fn `development::registration_document`

`src/development/render/actions.rs`

```rust
pub fn registration_document(registered: &taco_kernel::Registered) -> String
```

A registration as the Markdown document a tool result shows.

## type `development::FactoryFiles`

`src/development/scaffold.rs`

```rust
pub type FactoryFiles = [(&'static str, &'static [u8])];
```

One factory plugin's shipped files, as paths relative to its directory and their bytes.

## const `development::APPLY`

`src/development/call.rs`

```rust
pub const APPLY: &str = "self_apply";
```

Name of the tool that registers every change in the home.

## const `development::HISTORY`

`src/development/call.rs`

```rust
pub const HISTORY: &str = "self_history";
```

Name of the tool that lists registrations and compares versions of the home's files.

## const `development::HISTORY_PAGE_SIZE`

`src/development/history.rs`

```rust
pub const HISTORY_PAGE_SIZE: usize = 20;
```

How many registrations one page of the history lists.

## const `development::MANUAL_DIRECTORY`

`src/development/manual.rs`

```rust
pub const DIRECTORY: &str = "manual";
```

The directory under the home that holds the manual.

## const `development::RENAME`

`src/development/call.rs`

```rust
pub const RENAME: &str = "plugin_rename";
```

Name of the tool that renames a plugin together with its directory.

## const `development::REWIND`

`src/development/call.rs`

```rust
pub const REWIND: &str = "self_rewind";
```

Name of the tool that writes an earlier registration's files back into the home.

## const `development::SCAFFOLD`

`src/development/call.rs`

```rust
pub const SCAFFOLD: &str = "plugin_scaffold";
```

Name of the tool that creates a plugin directory in the home.

## const `development::STATUS`

`src/development/call.rs`

```rust
pub const STATUS: &str = "self_status";
```

Name of the tool that shows Taco's state and what needs attention.

# module `taco_host::memory`

`src/memory.rs`

The owner's memories: a SQLite database holds them, and a derived vector index finds them.

The index never owns memory content, so deleting it loses nothing; it is rebuilt from the
database.

- struct `memory::Memories` — same as `Memories`
- struct `memory::MemoryContextSource` — same as `MemoryContextSource`
- enum `memory::MemoryError` — same as `MemoryError`
- struct `memory::MemoryList` — same as `MemoryList`
- struct `memory::MemoryPaths` — same as `MemoryPaths`
- struct `memory::Recall` — same as `Recall`
- fn `memory::memory_tool_specs` — same as `memory_tool_specs`
- fn `memory::memory_tools` — same as `memory_tools`
- const `memory::TABLE_OWNER` — The owner of the `[memory]` table, which declares the endpoints that memory uses.

## const `memory::TABLE_OWNER`

`src/memory/settings.rs`

```rust
pub const TABLE_OWNER: taco_kernel::TableOwner = _;
```

The owner of the `[memory]` table, which declares the endpoints that memory uses.

# module `taco_host::notepad`

`src/notepad.rs`

Durable topic-scoped key-value scratchpad for tracking watermarks, cursors and watch items.

Unlike owner memories (which store facts about the person), the notepad holds operational
state across scheduled reminders and autonomous background pulses, bounded by per-key and
per-topic byte quotas.

- struct `notepad::Notepad` — same as `Notepad`
- struct `notepad::NotepadEntry` — One stored scratchpad entry.
- enum `notepad::NotepadError` — same as `NotepadError`
- struct `notepad::NotepadSummary` — Compact summary of one scratchpad entry returned by `list`.
- fn `notepad::notepad_tool_specs` — same as `notepad_tool_specs`
- fn `notepad::notepad_tools` — same as `notepad_tools`
- const `notepad::DEFAULT_TOPIC` — Default topic shared with autonomous background pulses when a call omits `topic`.
- const `notepad::MAX_TOPIC_BYTES` — Maximum aggregate UTF-8 bytes stored across all keys in a single topic (64 KiB).
- const `notepad::MAX_VALUE_BYTES` — Maximum UTF-8 byte length of one notepad value (16 KiB).
- const `notepad::NOTEPAD_TOOL` — Tool name exposed to Sessions for reading and updating scratchpad state.

## struct `notepad::NotepadEntry`

`src/notepad.rs`

```rust
pub struct NotepadEntry {
    pub topic: String,
    pub key: String,
    pub value: String,
    pub updated_at: String,
}
```

One stored scratchpad entry.

- `topic` — Logical namespace, such as `pulse` or a project name.
- `key` — Entry identifier within `topic`.
- `value` — Stored UTF-8 value.
- `updated_at` — RFC 3339 UTC timestamp when this key was last written.

Implements:

```rust
impl Clone for NotepadEntry
impl Debug for NotepadEntry
impl Eq for NotepadEntry
impl PartialEq for NotepadEntry
impl Serialize for NotepadEntry
```

## struct `notepad::NotepadSummary`

`src/notepad.rs`

```rust
pub struct NotepadSummary {
    pub topic: String,
    pub key: String,
    pub bytes: usize,
    pub preview: String,
    pub updated_at: String,
}
```

Compact summary of one scratchpad entry returned by `list`.

- `topic` — Logical namespace.
- `key` — Entry identifier within `topic`.
- `bytes` — Size of `value` in bytes.
- `preview` — First 120 characters of `value`, single-line normalized.
- `updated_at` — RFC 3339 UTC timestamp when this key was last written.

Implements:

```rust
impl Clone for NotepadSummary
impl Debug for NotepadSummary
impl Eq for NotepadSummary
impl PartialEq for NotepadSummary
impl Serialize for NotepadSummary
```

## const `notepad::DEFAULT_TOPIC`

`src/notepad.rs`

```rust
pub const DEFAULT_TOPIC: &str = "pulse";
```

Default topic shared with autonomous background pulses when a call omits `topic`.

## const `notepad::MAX_TOPIC_BYTES`

`src/notepad.rs`

```rust
pub const MAX_TOPIC_BYTES: usize = _;
```

Maximum aggregate UTF-8 bytes stored across all keys in a single topic (64 KiB).

## const `notepad::MAX_VALUE_BYTES`

`src/notepad.rs`

```rust
pub const MAX_VALUE_BYTES: usize = _;
```

Maximum UTF-8 byte length of one notepad value (16 KiB).

## const `notepad::NOTEPAD_TOOL`

`src/notepad.rs`

```rust
pub const NOTEPAD_TOOL: &str = "notepad";
```

Tool name exposed to Sessions for reading and updating scratchpad state.

# module `taco_host::offload`

`src/offload.rs`

Offloading plugin builds and heavy shell commands to an external Linux VM.

A constrained 1c1g host keeps Taco's SQLite log, Wasmtime runtime and channels locally while
delegating Cargo builds and opt-in shell workloads to Fly.io Sprites or an SSH host.

- enum `offload::BackendSettings` — External VM driver configured under `[offload.backend]`.
- enum `offload::BuildTarget` — Where plugin compilation runs during `apply` and startup preparation.
- struct `offload::OffloadAccess` — same as `OffloadAccess`
- enum `offload::OffloadBackend` — Executable handle to a configured remote VM backend.
- enum `offload::OffloadError` — Failure while communicating with or executing on an offload VM.
- struct `offload::OffloadSettings` — Parsed `[offload]` configuration from `config.toml`.
- struct `offload::RemoteCommand` — One non-interactive command execution request sent to a remote VM.
- struct `offload::RemoteOutput` — Exit status and captured streams returned by a completed remote command.
- struct `offload::SpritesSettings` — Connection and lifecycle parameters for a Fly.io Sprite VM.
- struct `offload::SshSettings` — Connection parameters for an external Linux machine over OpenSSH.
- const `offload::DEFAULT_SPRITES_API_URL` — Default Fly.io Sprites control-plane base URL.
- const `offload::DEFAULT_SPRITES_TOKEN_ENV` — Default environment variable holding the Sprites Bearer token.
- const `offload::DEFAULT_WORK_DIR` — Default remote scratch root where Taco stages SDK projections, plugin sources and caches.
- const `offload::TABLE_OWNER` — Configuration table owner that validates `[offload]` during registration admission.

## enum `offload::BackendSettings`

`src/offload.rs`

```rust
pub enum BackendSettings {
    Sprites(SpritesSettings),
    Ssh(SshSettings),
}
```

External VM driver configured under `[offload.backend]`.

- `Sprites` — Fly.io Sprites persistent Firecracker microVM accessed over HTTPS.
- `Ssh` — Any reachable Linux machine accessed over OpenSSH.

### `offload::BackendSettings::work_dir`

```rust
pub fn work_dir(&self) -> &str
```

Remote scratch root configured for this backend.

### `offload::BackendSettings::auto_bootstrap_toolchain`

```rust
pub fn auto_bootstrap_toolchain(&self) -> bool
```

Whether missing Rust toolchains on the remote VM should be installed automatically.

### `offload::BackendSettings::connect`

```rust
pub fn connect(&self) -> Result<OffloadBackend, OffloadError>
```

Construct a driver client from these validated settings.

Implements:

```rust
impl Clone for BackendSettings
impl Debug for BackendSettings
impl Eq for BackendSettings
impl PartialEq for BackendSettings
```

## enum `offload::BuildTarget`

`src/offload.rs`

```rust
pub enum BuildTarget {
    Local,
    Remote,
}
```

Where plugin compilation runs during `apply` and startup preparation.

- `Local` — Run `rustc`, `cargo clippy`, `cargo build` and `cargo doc` on this host.
- `Remote` — Ship plugin sources and the embedded SDK to the configured remote VM.

Implements:

```rust
impl Clone for BuildTarget
impl Copy for BuildTarget
impl Debug for BuildTarget
impl Default for BuildTarget
impl<'de> Deserialize<'de> for BuildTarget
impl Eq for BuildTarget
impl PartialEq for BuildTarget
impl Serialize for BuildTarget
```

## enum `offload::OffloadBackend`

`src/offload.rs`

```rust
pub enum OffloadBackend {
    Sprites(sprites::SpritesClient),
    Ssh(ssh::SshClient),
}
```

Executable handle to a configured remote VM backend.

- `Sprites` — HTTPS client speaking the Sprites v1 REST protocol.
- `Ssh` — OpenSSH client invoking `ssh` in batch mode.

### `offload::OffloadBackend::ssh_with_program`

```rust
pub fn ssh_with_program(settings: SshSettings, program: PathBuf) -> Self
```

Construct an SSH backend invoking a custom executable path instead of `ssh`.

### `offload::OffloadBackend::write_files`

```rust
pub async fn write_files(&self, root: &str, files: &[(&str, &[u8])], clean_first: bool, cancel: &CancellationToken) -> Result<(), OffloadError>
```

Upload `files` (relative paths and contents) under `root`, optionally clearing `root` first.

### `offload::OffloadBackend::read_file`

```rust
pub async fn read_file(&self, path: &str, cancel: &CancellationToken) -> Result<Vec<u8>, OffloadError>
```

Read the exact bytes of a remote file at `path`.

### `offload::OffloadBackend::exec`

```rust
pub async fn exec(&self, command: &RemoteCommand, cancel: &CancellationToken) -> Result<RemoteOutput, OffloadError>
```

Run `command` on the remote VM and capture its exit code, stdout and stderr.

### `offload::OffloadBackend::checkpoint`

```rust
pub async fn checkpoint(&self, comment: &str, cancel: &CancellationToken) -> Result<String, OffloadError>
```

Take a point-in-time CoW filesystem checkpoint of the remote VM when supported.

## enum `offload::OffloadError`

`src/offload.rs`

```rust
pub enum OffloadError {
    MissingCredential(String),
    Timeout(std::time::Duration),
    Cancelled,
    Unsupported(String),
    NotFound(String),
    Transport(String),
}
```

Failure while communicating with or executing on an offload VM.

- `MissingCredential` — Required credential environment variable is unset or empty on the Taco host.
- `Timeout` — Remote execution exceeded its wall-clock deadline.
- `Cancelled` — Caller cancelled the operation before completion.
- `Unsupported` — Requested operation, such as live CoW checkpointing, is not supported by this driver.
- `NotFound` — Remote file was missing when Taco tried to read it back.
- `Transport` — Transport, HTTP API, or remote process setup failed.

Implements:

```rust
impl Debug for OffloadError
impl Display for OffloadError
impl Error for OffloadError
```

## struct `offload::OffloadSettings`

`src/offload.rs`

```rust
pub struct OffloadSettings {
    pub build: BuildTarget,
    pub shell: bool,
    pub backend: Option<BackendSettings>,
}
```

Parsed `[offload]` configuration from `config.toml`.

- `build` — Where plugin sources are compiled.
- `shell` — Whether `shell_exec` accepts `target = "remote"`.
- `backend` — External Linux VM driver, absent when `[offload]` is omitted or inert.

### `offload::OffloadSettings::from_document`

```rust
pub fn from_document(document: &Value) -> Result<Self, SettingsError>
```

Parse and validate `[offload]` from a configuration document; returns defaults when absent.

Implements:

```rust
impl Clone for OffloadSettings
impl Debug for OffloadSettings
impl Default for OffloadSettings
impl Eq for OffloadSettings
impl PartialEq for OffloadSettings
```

## struct `offload::RemoteCommand`

`src/offload.rs`

```rust
pub struct RemoteCommand {
    pub script: String,
    pub cwd: String,
    pub env: Vec<(String, String)>,
    pub timeout: std::time::Duration,
}
```

One non-interactive command execution request sent to a remote VM.

- `script` — Shell script executed via `sh -c`.
- `cwd` — Remote working directory, created before the script runs.
- `env` — Extra environment variables exported exclusively for this command.
- `timeout` — Wall-clock limit for the remote execution.

Implements:

```rust
impl Clone for RemoteCommand
impl Debug for RemoteCommand
```

## struct `offload::RemoteOutput`

`src/offload.rs`

```rust
pub struct RemoteOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
```

Exit status and captured streams returned by a completed remote command.

- `exit_code` — Process exit code, or `None` when terminated by a signal.
- `stdout` — Raw bytes written to standard output.
- `stderr` — Raw bytes written to standard error.

Implements:

```rust
impl Clone for RemoteOutput
impl Debug for RemoteOutput
```

## struct `offload::SpritesSettings`

`src/offload.rs`

```rust
pub struct SpritesSettings {
    pub api_url: taco_core::BaseUrl,
    pub sprite: String,
    pub token_env: String,
    pub work_dir: String,
    pub auto_create: bool,
    pub auto_bootstrap_toolchain: bool,
}
```

Connection and lifecycle parameters for a Fly.io Sprite VM.

- `api_url` — Control-plane base URL, normally `https://api.sprites.dev`.
- `sprite` — Sprite instance name within the authenticated organization.
- `token_env` — Environment variable on the Taco host containing the Bearer token.
- `work_dir` — Absolute directory inside the Sprite VM used for builds and staged files.
- `auto_create` — Create the Sprite automatically on `404 Not Found` before running work.
- `auto_bootstrap_toolchain` — Install `rustup`, the pinned Rust channel and `wasm32-wasip2` remotely when absent.

Implements:

```rust
impl Clone for SpritesSettings
impl Debug for SpritesSettings
impl Eq for SpritesSettings
impl PartialEq for SpritesSettings
```

## struct `offload::SshSettings`

`src/offload.rs`

```rust
pub struct SshSettings {
    pub destination: String,
    pub port: Option<u16>,
    pub identity_file: Option<std::path::PathBuf>,
    pub work_dir: String,
    pub auto_bootstrap_toolchain: bool,
}
```

Connection parameters for an external Linux machine over OpenSSH.

- `destination` — Target host or `user@host` passed to `ssh`.
- `port` — Optional TCP port passed via `-p`.
- `identity_file` — Optional private key file on the Taco host passed via `-i`.
- `work_dir` — Absolute directory on the remote host used for builds and staged files.
- `auto_bootstrap_toolchain` — Install `rustup`, the pinned Rust channel and `wasm32-wasip2` remotely when absent.

Implements:

```rust
impl Clone for SshSettings
impl Debug for SshSettings
impl Eq for SshSettings
impl PartialEq for SshSettings
```

## const `offload::DEFAULT_SPRITES_API_URL`

`src/offload.rs`

```rust
pub const DEFAULT_SPRITES_API_URL: &str = "https://api.sprites.dev";
```

Default Fly.io Sprites control-plane base URL.

## const `offload::DEFAULT_SPRITES_TOKEN_ENV`

`src/offload.rs`

```rust
pub const DEFAULT_SPRITES_TOKEN_ENV: &str = "SPRITES_TOKEN";
```

Default environment variable holding the Sprites Bearer token.

## const `offload::DEFAULT_WORK_DIR`

`src/offload.rs`

```rust
pub const DEFAULT_WORK_DIR: &str = "/var/tmp/taco-offload";
```

Default remote scratch root where Taco stages SDK projections, plugin sources and caches.

## const `offload::TABLE_OWNER`

`src/offload.rs`

```rust
pub const TABLE_OWNER: taco_kernel::TableOwner = _;
```

Configuration table owner that validates `[offload]` during registration admission.

# module `taco_host::proactive`

`src/proactive.rs`

Idle-gated autonomous background pulse and self-curation supervisor (`[proactive]`).

Seeds timestamps at startup so boot never triggers an immediate model call, respects civil
quiet hours in the owner's timezone, checks elapsed intervals in `O(1)` before touching the
kernel, and folds the Session Log incrementally (`O(delta)`) via `LogPos` cursors.

- enum `proactive::ProactiveError` — same as `ProactiveError`
- struct `proactive::ProactiveSettings` — same as `ProactiveSettings`
- struct `proactive::PulseSupervisor` — same as `PulseSupervisor`
- struct `proactive::QuietHours` — same as `QuietHours`
- const `proactive::TABLE_OWNER` — Configuration table owner that validates `[proactive]` during registration admission.

## const `proactive::TABLE_OWNER`

`src/proactive/settings.rs`

```rust
pub const TABLE_OWNER: taco_kernel::TableOwner = _;
```

Configuration table owner that validates `[proactive]` during registration admission.

# module `taco_host::skills`

`src/skills.rs`

Progressive-disclosure skills stored under `<home>/skills/<name>/SKILL.md`.

Only each active skill's short frontmatter summary enters the Round's system context; the Agent
loads full instructions or supporting files on demand with `skill_view` and authors or updates
procedures with `skill_manage`.

- enum `skills::SkillError` — same as `SkillError`
- struct `skills::SkillSummary` — same as `SkillSummary`
- struct `skills::SkillView` — same as `SkillView`
- struct `skills::Skills` — same as `Skills`
- fn `skills::parse_frontmatter` — Extract `name` and one-line `description` from `---` YAML frontmatter at the start of `SKILL.md`.
- fn `skills::skill_tool_specs` — same as `skill_tool_specs`
- fn `skills::skill_tools` — same as `skill_tools`
- const `skills::ARCHIVED_DIR` — Subdirectory under `skills/` holding archived skills hidden from the active prompt index.
- const `skills::MAX_DESCRIPTION_CHARS` — Maximum character count allowed in a skill's one-line frontmatter `description`.
- const `skills::MAX_SKILL_FILE_BYTES` — Maximum byte size accepted when writing a skill document or supporting file.
- const `skills::SKILL_FILE` — Canonical Markdown entry file inside every skill directory.
- const `skills::SKILL_MANAGE` — Tool name that creates, updates, patches, archives or restores procedural skills.
- const `skills::SKILL_VIEW` — Tool name that loads `SKILL.md` or a supporting file on demand.

## fn `skills::parse_frontmatter`

`src/skills/fs.rs`

```rust
pub fn parse_frontmatter(expected_name: &str, content: &str) -> Result<super::SkillSummary, super::SkillError>
```

Extract `name` and one-line `description` from `---` YAML frontmatter at the start of `SKILL.md`.

## const `skills::ARCHIVED_DIR`

`src/skills.rs`

```rust
pub const ARCHIVED_DIR: &str = ".archived";
```

Subdirectory under `skills/` holding archived skills hidden from the active prompt index.

## const `skills::MAX_DESCRIPTION_CHARS`

`src/skills.rs`

```rust
pub const MAX_DESCRIPTION_CHARS: usize = 1024;
```

Maximum character count allowed in a skill's one-line frontmatter `description`.

## const `skills::MAX_SKILL_FILE_BYTES`

`src/skills.rs`

```rust
pub const MAX_SKILL_FILE_BYTES: usize = _;
```

Maximum byte size accepted when writing a skill document or supporting file.

## const `skills::SKILL_FILE`

`src/skills.rs`

```rust
pub const SKILL_FILE: &str = "SKILL.md";
```

Canonical Markdown entry file inside every skill directory.

## const `skills::SKILL_MANAGE`

`src/skills/tools.rs`

```rust
pub const SKILL_MANAGE: &str = "skill_manage";
```

Tool name that creates, updates, patches, archives or restores procedural skills.

## const `skills::SKILL_VIEW`

`src/skills/tools.rs`

```rust
pub const SKILL_VIEW: &str = "skill_view";
```

Tool name that loads `SKILL.md` or a supporting file on demand.

# module `taco_host::status`

`src/status.rs`

Taco's state as `self_status` reports it, and what in it needs attention.

Situations and their next steps are typed values derived from the complete state. The
application gathers the facts, and `Status::document` writes the text.

- struct `status::Attention` — One situation that needs attention, with the steps to take next.
- enum `status::AttentionKind` — The kind of situation, with only the facts that describe it.
- enum `status::CallStep` — A suggested tool call, named by the purpose it serves.
- enum `status::Divergence` — One way in which what runs for a plugin differs from what is registered.
- enum `status::FixTarget` — What the Agent edits; each target is named by the facts that call for it.
- enum `status::GenerationFailure` — A recorded failure of a generation, attributed by what the generation introduced.
- struct `status::HostBuild` — The host's build: its release version and the commit it was built from.
- struct `status::Node` — This host: its build, its home, and what it executes.
- enum `status::OwnerAction` — Something only the owner can do; the Agent asks for it.
- struct `status::Status` — Taco's state now, as `self_status` and `taco status` report it.
- enum `status::Step` — One thing to do next: a tool call, a fix the Agent makes itself, or a request to the owner.
- struct `status::Steps` — The next steps for one situation or failure.
- enum `status::StopCause` — Why a plugin serves no calls.

## struct `status::Attention`

`src/status/situation.rs`

```rust
pub struct Attention<'a> {
    pub kind: AttentionKind<'a>,
    pub next: super::Steps,
}
```

One situation that needs attention, with the steps to take next.

- `kind` — What the situation is, with its facts; in JSON they sit beside `next`.
- `next` — What to do about it.

Implements:

```rust
impl<'a> Serialize for Attention<'a>
```

## enum `status::AttentionKind`

`src/status/situation.rs`

```rust
pub enum AttentionKind<'a> {
    New {
        path: taco_core::IntentPath,
    },
    Unregistered {
        path: taco_core::IntentPath,
        registration: taco_core::RegistrationId,
    },
    Unbuilt {
        path: taco_core::IntentPath,
        registration: taco_core::RegistrationId,
    },
    Removed {
        path: taco_core::IntentPath,
        registration: taco_core::RegistrationId,
        running: bool,
        factory: bool,
    },
    RolledBack {
        path: taco_core::IntentPath,
        running: taco_core::PluginActivation,
        registered: taco_core::PluginActivation,
        cause: GenerationFailure<'a>,
    },
    Diverged {
        path: taco_core::IntentPath,
        divergence: Divergence<'a>,
    },
    Stopped {
        path: taco_core::IntentPath,
        cause: StopCause<'a>,
    },
    ConfigurationDiverged {
        running: taco_core::RegistrationId,
        registered: taco_core::RegistrationId,
    },
    FollowRejected {
        path: taco_core::IntentPath,
        causes: &'a [taco_kernel::Cause],
        running: Option<taco_core::PluginActivation>,
    },
    UnservedUse {
        usage: &'a taco_kernel::UnservedUse,
    },
    InvalidTable {
        error: &'a taco_kernel::SettingsError,
    },
    Unreadable {
        path: taco_core::IntentPath,
        error: &'a crate::development::EntryError,
    },
    PluginsUnreadable {
        error: &'a crate::development::EntryError,
    },
    ProfilesUnreadable {
        error: &'a crate::development::EntryError,
    },
    UnmatchedProfileInstructions {
        path: &'a std::path::Path,
    },
    SafeMode,
    SchedulerStopped {
        reason: &'a str,
    },
    SessionStopped {
        name: &'a str,
        reason: &'a str,
    },
}
```

The kind of situation, with only the facts that describe it.

Fact templates receive only this value, so they cannot infer prose from the steps.

- `New` — A plugin directory in the home with no registered plugin under its name.
  - `path` — The plugin directory.
- `Unregistered` — The home has unregistered changes to code or configuration.
  - `path` — `config.toml` or the plugin directory that changed.
  - `registration` — The latest registration, which the home is compared with.
- `Unbuilt` — Source changed, and only a build can tell whether its code did.
  - `path` — The plugin directory whose source changed.
  - `registration` — The latest registration, which the home is compared with.
- `Removed` — A registered plugin's directory was deleted from the home, and the deletion is not
  registered.
  - `path` — The deleted plugin directory.
  - `registration` — Registration that registered the deleted source.
  - `running` — Whether the plugin still serves calls.
  - `factory` — Whether the host has factory code for the plugin, which runs once the removal is
    registered.
- `RolledBack` — The registered code failed, and the plugin was rolled back to earlier code.
  - `path` — The plugin directory.
  - `running` — The earlier code that runs.
  - `registered` — The registered code, which failed.
  - `cause` — The failure, by what the failed generation introduced.
- `Diverged` — What runs for the plugin differs from what is registered in one respect.
  - `path` — The plugin directory.
  - `divergence` — How what runs differs.
- `Stopped` — The plugin serves no calls.
  - `path` — The plugin directory.
  - `cause` — Why it serves no calls.
- `ConfigurationDiverged` — The running `config.toml` is not the registered one, as after a rollback.
  - `running` — Registration of the configuration that runs.
  - `registered` — Registration of the configuration the latest registrations selected.
- `FollowRejected` — Registering this host's factory code for the plugin was rejected; every registration
  retries it.
  - `path` — The plugin directory.
  - `causes` — Why the registration was rejected.
  - `running` — The code the plugin keeps running; absent when it serves no calls.
- `UnservedUse` — A configured use cannot be served, for a reason other than its plugin being unable to run.
  - `usage` — The use, the endpoint it names, and why it cannot be served.
- `InvalidTable` — A table of the running configuration that this host cannot interpret; what it configures
  stays stopped.
  - `error` — The table and what is wrong with it.
- `Unreadable` — `config.toml` or a plugin directory cannot be read, so it cannot be compared with what is
  registered.
  - `path` — `config.toml` or the plugin directory.
  - `error` — The file or directory that failed, and why.
- `PluginsUnreadable` — The `plugins` directory cannot be listed, so no plugin's home layer is known.
  - `error` — The file or directory that failed, and why.
- `ProfilesUnreadable` — The `profiles` directory cannot be listed.
  - `error` — Directory or entry that failed, and why.
- `UnmatchedProfileInstructions` — A profile-instructions file has no matching profile in the running configuration.
  - `path` — File that no running profile reads.
- `SafeMode` — The owner turned safe mode on: only recovery tools are offered, and plugins with factory
  code run it.
- `SchedulerStopped` — The Scheduler stopped after a failure, and reminders are not delivered.
  - `reason` — The failure that stopped it.
- `SessionStopped` — A Session stopped after a storage failure, and messages to it are rejected.
  - `name` — The Session's name.
  - `reason` — The storage failure that stopped it.

Implements:

```rust
impl<'a> Serialize for AttentionKind<'a>
```

## enum `status::CallStep`

`src/status/next.rs`

```rust
pub enum CallStep {
    Review(crate::development::HistoryQuery),
    Compare(crate::development::HistoryQuery),
    List(Option<taco_core::RegistrationId>),
    Show(taco_core::RegistrationId),
    Register,
    RegisterRemoval,
    Discard {
        latest: taco_core::RegistrationId,
        paths: Vec<taco_core::IntentPath>,
    },
    KeepRunning(crate::development::RewindArguments),
    Restore(crate::development::RewindArguments),
    Rewind(crate::development::RewindArguments),
    Overwrite(crate::development::RewindArguments),
    RecordName {
        name: taco_core::PluginName,
        to: taco_core::PluginName,
    },
    Rename {
        name: taco_core::PluginName,
        to: taco_core::PluginName,
    },
    Recheck,
}
```

A suggested tool call, named by the purpose it serves.

Each purpose describes exactly one effect, and carries the arguments of its call. In JSON,
`call` names the purpose, beside the `tool`, `arguments` and `agent_supplies` of `invocation`.

- `Review` — Read the unregistered changes before registering them.
- `Compare` — Compare two versions, such as the running configuration and the registered one.
- `List` — List registrations, newest first; with a number, only those older than it.
- `Show` — Show one registration in full, with its diff from the registration before it.
- `Register` — Register every change in the home as one registration.
- `RegisterRemoval` — Register the home after a plugin directory was deleted, so the deletion takes effect.
- `Discard` — Return these paths to the latest registration, dropping unregistered changes.
  - `latest` — The latest registration, whose versions are written back.
  - `paths` — The paths whose unregistered changes are dropped.
- `KeepRunning` — Return a path to the registration whose code or configuration runs.
- `Restore` — Bring deleted plugin directories back from a registration that holds them.
- `Rewind` — Write an earlier registration's versions back into the home.
- `Overwrite` — Return paths to a chosen registration, overwriting their unregistered changes.
- `RecordName` — Rename the plugin to the name it runs under, so the registered name matches it.
  - `name` — The registered name.
  - `to` — The name the plugin runs under.
- `Rename` — Rename a plugin together with its directory, and register the new name.
  - `name` — The plugin's current name.
  - `to` — The new name.
- `Recheck` — Read the status again, to see the state after a change.

### `status::CallStep::invocation`

```rust
pub fn invocation(&self) -> Invocation
```

The tool call for this step; `agent_supplies` names the arguments the Agent writes itself.

Implements:

```rust
impl Clone for CallStep
impl Debug for CallStep
impl Eq for CallStep
impl From<CallStep> for Step
impl PartialEq for CallStep
impl Serialize for CallStep
```

## enum `status::Divergence`

`src/status/situation.rs`

```rust
pub enum Divergence<'a> {
    Name {
        running: &'a taco_core::PluginName,
        registered: &'a taco_core::PluginName,
        registration: taco_core::RegistrationId,
    },
    Code {
        running: taco_core::PluginActivation,
        registered: taco_core::PluginActivation,
    },
    Settings {
        running: taco_core::PluginActivation,
        registered: taco_core::PluginActivation,
    },
    Unregistered {
        running: taco_core::PluginActivation,
        removed_by: taco_core::RegistrationId,
    },
}
```

One way in which what runs for a plugin differs from what is registered.

- `Name` — The plugin runs under a name from an earlier registration.
  - `running` — The name it runs under.
  - `registered` — The registered name.
  - `registration` — Registration that gave the registered name.
- `Code` — The plugin runs code other than the registered code, which is not marked failed.
  - `running` — The code that runs.
  - `registered` — The registered code.
- `Settings` — The plugin runs settings other than the registered settings, which are not marked failed.
  - `running` — The code that runs.
  - `registered` — The registered code.
- `Unregistered` — A registration removed the plugin, but mechanical recovery, such as an owner rollback,
  runs it again.
  - `running` — The code that runs.
  - `removed_by` — Registration that removed the plugin.

Implements:

```rust
impl<'a> Serialize for Divergence<'a>
```

## enum `status::FixTarget`

`src/status/next.rs`

```rust
pub enum FixTarget {
    Source {
        name: taco_core::PluginName,
    },
    PluginSettings {
        name: taco_core::PluginName,
    },
    Endpoint {
        name: String,
    },
    Table {
        name: String,
    },
    Entry {
        path: std::path::PathBuf,
    },
    Name {
        name: taco_core::PluginName,
    },
    References {
        name: taco_core::PluginName,
    },
    RecoveryTools,
    IgnoredEntries,
    RemoveDirectory {
        path: taco_core::IntentPath,
    },
    MoveDirectory {
        from: taco_core::IntentPath,
        to: taco_core::IntentPath,
    },
    SeparateNames {
        path: taco_core::IntentPath,
    },
}
```

What the Agent edits; each target is named by the facts that call for it.

- `Source` — The plugin's source in `plugins/<name>`.
  - `name` — Plugin whose source needs fixing.
- `PluginSettings` — The plugin's `[plugin.<name>]` table in `config.toml`.
  - `name` — Plugin whose settings need fixing.
- `Endpoint` — The `[endpoint.<name>]` table in `config.toml`.
  - `name` — The endpoint's name.
- `Table` — A table of `config.toml`, such as `[memory]` or `[endpoint.chat]`.
  - `name` — Table name without brackets, such as `memory` or `endpoint.chat`.
- `Entry` — A file or directory in the home that cannot be used as it is.
  - `path` — Path of the file or directory.
- `Name` — A requested plugin name that cannot be used, to replace with another.
  - `name` — The name that cannot be used.
- `References` — References to a plugin name in `config.toml`, to remove.
  - `name` — The plugin name still referenced.
- `RecoveryTools` — A repair made with the recovery tools, the only tools offered in safe mode.
- `IgnoredEntries` — Ignored entries, listed by the refused rewind, that must move out of the paths it writes.
- `RemoveDirectory` — A plugin directory to delete from the home.
  - `path` — The directory to delete.
- `MoveDirectory` — A plugin directory to move back under its registered name.
  - `from` — Where the directory is now.
  - `to` — Where it belongs, under the registered name.
- `SeparateNames` — A directory a rewind would write two plugins to; the plugin now there needs a new name.
  - `path` — The directory both plugins would be written to.

Implements:

```rust
impl Clone for FixTarget
impl Debug for FixTarget
impl Eq for FixTarget
impl PartialEq for FixTarget
impl Serialize for FixTarget
```

## enum `status::GenerationFailure`

`src/status/situation.rs`

```rust
pub enum GenerationFailure<'a> {
    Code {
        failure: &'a taco_core::Failure,
    },
    Settings {
        failure: &'a taco_core::Failure,
    },
    Factory {
        failure: &'a taco_core::Failure,
    },
}
```

A recorded failure of a generation, attributed by what the generation introduced.

- `Code` — The generation introduced code from a plugin directory.
  - `failure` — The failure recorded for the generation.
- `Settings` — The generation introduced new settings and reuses existing code.
  - `failure` — The failure recorded for the generation.
- `Factory` — The generation runs the host's factory code, which only a host update changes.
  - `failure` — The failure recorded for the generation.

### `status::GenerationFailure::failure`

```rust
pub fn failure(&self) -> &Failure
```

The failure recorded for the generation.

Implements:

```rust
impl<'a> Serialize for GenerationFailure<'a>
```

## struct `status::HostBuild`

`src/status.rs`

```rust
pub struct HostBuild {
    pub version: String,
    pub revision: String,
}
```

The host's build: its release version and the commit it was built from.

- `version` — Release version of the host, such as `0.1.0`.
- `revision` — Git commit the host was built from; a build with uncommitted edits shows the same commit.

Implements:

```rust
impl Clone for HostBuild
impl Debug for HostBuild
impl Serialize for HostBuild
```

## struct `status::Node`

`src/status.rs`

```rust
pub struct Node {
    pub build: HostBuild,
    pub home: std::path::PathBuf,
    pub execution: taco_kernel::Status,
    pub channels: Vec<crate::channel::ChannelStatus>,
    pub profile_instructions: crate::ProfileInstructionFiles,
}
```

This host: its build, its home, and what it executes.

- `build` — The build running; in JSON its fields sit directly in `node`.
- `home` — The Taco home directory this host runs from.
- `execution` — Execution state from the kernel, such as safe mode, Sessions and the Scheduler; in JSON
  its fields sit directly in `node`.
- `channels` — Configured channels, such as Telegram, with their health and recent delivery failures.
- `profile_instructions` — The profile-instructions files in the home.

Implements:

```rust
impl Serialize for Node
```

## enum `status::OwnerAction`

`src/status/next.rs`

```rust
pub enum OwnerAction {
    Restart,
    DisableSafeMode,
    FactoryCode {
        name: taco_core::PluginName,
    },
    Environment {
        name: taco_core::PluginName,
    },
    HostFault,
}
```

Something only the owner can do; the Agent asks for it.

- `Restart` — Restart Taco; the Agent cannot restart the process it runs in.
- `DisableSafeMode` — Turn safe mode off with `taco safe-mode off`.
- `FactoryCode` — Repair the host's factory code for a plugin; only a host update changes it.
  - `name` — Plugin whose factory code is at fault.
- `Environment` — Provide what a plugin needs from outside the home, such as a secret value or a toolchain.
  - `name` — Plugin that lacks the requirement.
- `HostFault` — Look into a failure of the host itself, which the Agent cannot repair.

Implements:

```rust
impl Clone for OwnerAction
impl Debug for OwnerAction
impl Eq for OwnerAction
impl PartialEq for OwnerAction
impl Serialize for OwnerAction
```

## struct `status::Status`

`src/status.rs`

```rust
pub struct Status {
    pub development: crate::development::DevelopmentStatus,
    pub node: Node,
}
```

Taco's state now, as `self_status` and `taco status` report it.

The application assembles this value once for both tools and CLI clients. In JSON, the
development facts sit at the top level, beside `node` and the derived `needs_attention`.

- `development` — The three layers of every plugin and of `config.toml`, with recent registrations.
- `node` — This host and what it executes.

### `status::Status::document`

`src/development/render/status.rs`

```rust
pub fn document(&self) -> String
```

The status as the Markdown document `self_status` shows.

### `status::Status::attention`

```rust
pub fn attention(&self) -> Vec<Attention<'_>>
```

Every situation that needs attention now, each with its next steps.

Situations are derived from the complete value, never cached or appended by callers.

Implements:

```rust
impl Serialize for Status
```

## enum `status::Step`

`src/status/next.rs`

```rust
pub enum Step {
    Call(CallStep),
    Fix(FixTarget),
    AskOwner(OwnerAction),
}
```

One thing to do next: a tool call, a fix the Agent makes itself, or a request to the owner.

The purpose of each action is decided with the situation, never inferred by the renderer.

- `Call` — A tool call, with the arguments to pass.
- `Fix` — Something the Agent fixes itself, such as a file in the home.
- `AskOwner` — Something only the owner can do; the Agent asks for it.

Implements:

```rust
impl Clone for Step
impl Debug for Step
impl Eq for Step
impl From<CallStep> for Step
impl PartialEq for Step
impl Serialize for Step
```

## struct `status::Steps`

`src/status/next.rs`

```rust
pub struct Steps {
    pub first: Vec<Step>,
    pub alternative: Option<Vec<Step>>,
}
```

The next steps for one situation or failure.

At most two alternatives; each alternative is performed in order.

- `first` — The steps to take, in order.
- `alternative` — Steps to take instead of `first`, in order; absent when there is no other choice.

Implements:

```rust
impl Clone for Steps
impl Debug for Steps
impl Serialize for Steps
```

## enum `status::StopCause`

`src/status/situation.rs`

```rust
pub enum StopCause<'a> {
    Failed {
        registered: taco_core::PluginActivation,
        cause: GenerationFailure<'a>,
    },
    Unavailable {
        selected: taco_core::PluginActivation,
        causes: &'a [taco_kernel::Cause],
    },
    NotRunning {
        registered: taco_core::PluginActivation,
    },
}
```

Why a plugin serves no calls.

- `Failed` — The registered code failed, and nothing earlier can run.
  - `registered` — The registered code, which failed.
  - `cause` — The failure, by what the failed generation introduced.
- `Unavailable` — Code is selected, but this host cannot serve it.
  - `selected` — The selected code.
  - `causes` — Why this host cannot serve it.
- `NotRunning` — Code is registered, but nothing is selected to run.
  - `registered` — The registered code.

Implements:

```rust
impl<'a> Serialize for StopCause<'a>
```

# module `taco_host::subagents`

`src/subagents.rs`

Proactive multi-agent & cross-machine T3 Code orchestration (`[subagents]`).

Combines `openai/codex`'s proactive delegation lifecycle (`spawn`, `send`, `wait`, `cancel`,
`<subagent_notification>`) with `pingdotgg/t3code`'s Streamable HTTP `/mcp` (`2025-06-18`)
orchestration protocol over native IPv6/HTTPS (`t3-mcp`) or an outbound reverse tunnel
(`t3-bridge` via `taco bridge`).

- module `subagents::bridge` — Outbound reverse bridge between an edge T3 Code machine and Taco's `[subagents.hub]`.
- module `subagents::mcp` — Streamable HTTP MCP (`2025-06-18`) client compatible with `pingdotgg/t3code` `/mcp`.
- module `subagents::settings` — Configuration parser and validation for the `[subagents]` table in `config.toml`.
- module `subagents::store` — Durable SQLite authority tracking remote subagent tasks across turns and restarts.
- struct `subagents::BridgeBroker` — In-memory rendezvous broker pairing Taco MCP calls with polling `taco bridge` workers.
- enum `subagents::BridgeCallError` — Failure returned when dispatching a call over `BridgeBroker`.
- struct `subagents::BridgeRequest` — One MCP HTTP POST queued for an edge `taco bridge` worker.
- struct `subagents::BridgeResponse` — HTTP response returned by the edge `taco bridge` worker after calling local `/mcp`.
- struct `subagents::BridgeWorkerConfig` — same as `BridgeWorkerConfig`
- enum `subagents::BridgeWorkerError` — same as `BridgeWorkerError`
- enum `subagents::DelegationMode` — same as `DelegationMode`
- struct `subagents::HubSettings` — Optional reverse-bridge HTTP listener hosted by `taco serve` for NAT/localhost edge peers.
- enum `subagents::McpError` — Errors produced while communicating with a remote T3 Code `/mcp` peer.
- struct `subagents::NewReservation` — Parameters when reserving a concurrency slot before `t3_thread_launch`.
- struct `subagents::PeerSettings` — Validated settings for one named remote T3 Code peer under `[subagents.peers.<name>]`.
- enum `subagents::PeerTransport` — How Taco reaches a remote T3 Code environment's `/mcp` endpoint.
- struct `subagents::SenderThread` — Originating Taco Session metadata attached via `T3-Sender-Thread`.
- enum `subagents::SubagentError` — same as `SubagentError`
- struct `subagents::SubagentSettings` — same as `SubagentSettings`
- struct `subagents::SubagentStore` — SQLite store for remote subagent tasks.
- enum `subagents::SubagentStoreError` — same as `SubagentStoreError`
- struct `subagents::SubagentSupervisor` — same as `SubagentSupervisor`
- struct `subagents::SubagentTask` — Stored record for one remote T3 Code subagent task.
- struct `subagents::Subagents` — same as `Subagents`
- struct `subagents::T3McpClient` — Reusable Streamable HTTP MCP client supporting direct IPv6/HTTPS and reverse-bridge peers.
- enum `subagents::TaskStatus` — Lifecycle state of a dispatched remote subagent task.
- fn `subagents::run_bridge_worker` — same as `run_bridge_worker`
- fn `subagents::subagent_tool_specs` — same as `subagent_tool_specs`
- fn `subagents::subagent_tools` — same as `subagent_tools`
- const `subagents::MCP_PROTOCOL_VERSION` — Exact MCP protocol version advertised and required by T3 Code's `/mcp` server.
- const `subagents::SUBAGENT_CANCEL_TOOL` — Tool name interrupting and cancelling a remote subagent task.
- const `subagents::SUBAGENT_INSPECT_TOOL` — Tool name inspecting local task records or live remote thread timelines.
- const `subagents::SUBAGENT_PEERS_TOOL` — Tool name listing configured remote T3 Code peers and optionally probing capabilities/projects.
- const `subagents::SUBAGENT_SEND_TOOL` — Tool name sending a follow-up or steering message to an existing remote subagent task.
- const `subagents::SUBAGENT_SPAWN_TOOL` — Tool name launching a new subagent task on a remote T3 Code peer.
- const `subagents::SUBAGENT_WAIT_TOOL` — Tool name waiting concurrently on one or more remote subagent tasks.
- const `subagents::TABLE_OWNER` — Owner of the `[subagents]` configuration table.

## struct `subagents::BridgeBroker`

`src/subagents/bridge.rs`

```rust
pub struct BridgeBroker {
    /* private fields */
}
```

In-memory rendezvous broker pairing Taco MCP calls with polling `taco bridge` workers.

### `subagents::BridgeBroker::new`

```rust
pub fn new() -> Arc<Self>
```

Create an empty bridge broker.

### `subagents::BridgeBroker::is_peer_online`

```rust
pub fn is_peer_online(&self, peer: &str) -> bool
```

Whether `peer` has polled within the online TTL window.

### `subagents::BridgeBroker::roundtrip`

```rust
pub async fn roundtrip(&self, peer: &str, headers: BTreeMap<String, String>, body: String, timeout: Duration, cancel: &CancellationToken) -> Result<BridgeResponse, BridgeCallError>
```

Enqueue one MCP HTTP POST for `peer` and await its bridged response.

### `subagents::BridgeBroker::poll_next`

```rust
pub async fn poll_next(&self, peer: &str, hold: Duration, stop: &CancellationToken) -> Option<BridgeRequest>
```

Long-poll the next queued request for `peer`.

### `subagents::BridgeBroker::complete`

```rust
pub fn complete(&self, peer: Option<&str>, response: BridgeResponse) -> bool
```

Deliver a worker's HTTP reply back to the waiting caller.

Implements:

```rust
impl Default for BridgeBroker
```

## enum `subagents::BridgeCallError`

`src/subagents/bridge.rs`

```rust
pub enum BridgeCallError {
    NotDispatched(String),
    Cancelled,
    DispatchedAmbiguous(String),
}
```

Failure returned when dispatching a call over `BridgeBroker`.

- `NotDispatched` — Worker is offline or request was evicted before poll; remote peer never ran it.
- `Cancelled` — Caller cancelled before the worker popped the request.
- `DispatchedAmbiguous` — Worker popped the request before timeout or disconnect; remote outcome is unknown.

Implements:

```rust
impl Clone for BridgeCallError
impl Debug for BridgeCallError
impl Display for BridgeCallError
impl Error for BridgeCallError
```

## struct `subagents::BridgeRequest`

`src/subagents/bridge.rs`

```rust
pub struct BridgeRequest {
    pub request_id: String,
    pub headers: std::collections::BTreeMap<String, String>,
    pub body: String,
}
```

One MCP HTTP POST queued for an edge `taco bridge` worker.

- `request_id` — Correlation ID matched by `/v1/bridge/reply`.
- `headers` — Forwarded MCP/T3 headers (excluding the hub's own auth header).
- `body` — Raw JSON-RPC request body.

Implements:

```rust
impl Clone for BridgeRequest
impl Debug for BridgeRequest
impl<'de> Deserialize<'de> for BridgeRequest
impl Serialize for BridgeRequest
```

## struct `subagents::BridgeResponse`

`src/subagents/bridge.rs`

```rust
pub struct BridgeResponse {
    pub request_id: String,
    pub status: u16,
    pub headers: std::collections::BTreeMap<String, String>,
    pub body: String,
}
```

HTTP response returned by the edge `taco bridge` worker after calling local `/mcp`.

- `request_id` — Correlation ID from the matching `BridgeRequest`.
- `status` — HTTP status code returned by the local T3 Code `/mcp` endpoint.
- `headers` — Lowercase response headers (`mcp-session-id`, `content-type`, etc.).
- `body` — Raw response body text.

Implements:

```rust
impl Clone for BridgeResponse
impl Debug for BridgeResponse
impl<'de> Deserialize<'de> for BridgeResponse
impl Serialize for BridgeResponse
```

## struct `subagents::HubSettings`

`src/subagents/settings.rs`

```rust
pub struct HubSettings {
    pub listen: std::net::SocketAddr,
    pub token_env: String,
}
```

Optional reverse-bridge HTTP listener hosted by `taco serve` for NAT/localhost edge peers.

- `listen` — Socket address (`[::]:8080`, `0.0.0.0:8080`, or `[::1]:0`) bound by the bridge hub.
- `token_env` — Environment variable holding the shared Bearer secret presented by `taco bridge` workers.

Implements:

```rust
impl Clone for HubSettings
impl Debug for HubSettings
impl Eq for HubSettings
impl PartialEq for HubSettings
```

## enum `subagents::McpError`

`src/subagents/mcp.rs`

```rust
pub enum McpError {
    ClientInit(String),
    MissingSecret(String),
    Cancelled,
    Transport(String),
    Ambiguous(String),
    Unauthorized {
        status: u16,
        message: String,
    },
    RemoteTool(String),
}
```

Errors produced while communicating with a remote T3 Code `/mcp` peer.

- `ClientInit` — HTTP client construction failed.
- `MissingSecret` — Required Bearer secret environment variable is unset on this host.
- `Cancelled` — Caller cancelled before the MCP request was dispatched to the peer.
- `Transport` — Peer could not be reached before executing the tool call.
- `Ambiguous` — Request was dispatched before timeout or disconnect; remote side effects are unknown.
- `Unauthorized` — Remote T3 Code rejected credentials or narrowed mode limits.
  - `status` — HTTP status code (`401` or `403`).
  - `message` — Reason reported by the peer.
- `RemoteTool` — Tool execution returned an MCP or JSON-RPC failure.

### `subagents::McpError::is_ambiguous`

```rust
pub fn is_ambiguous(&self) -> bool
```

Whether the remote peer may already have applied side effects before this error occurred.

Implements:

```rust
impl Clone for McpError
impl Debug for McpError
impl Display for McpError
impl Error for McpError
impl From<McpError> for SubagentError
```

## struct `subagents::NewReservation`

`src/subagents/store.rs`

```rust
pub struct NewReservation {
    pub task_id: String,
    pub parent_session_id: taco_core::SessionId,
    pub parent_session_name: String,
    pub peer: String,
    pub title: String,
    pub role: Option<String>,
}
```

Parameters when reserving a concurrency slot before `t3_thread_launch`.

- `task_id` — Taco-assigned ULID.
- `parent_session_id` — Owning Taco Session ID.
- `parent_session_name` — Owning Taco Session name.
- `peer` — Target peer name.
- `title` — Short task title.
- `role` — Optional subagent role.

## struct `subagents::PeerSettings`

`src/subagents/settings.rs`

```rust
pub struct PeerSettings {
    pub name: String,
    pub transport: PeerTransport,
    pub default_project_id: Option<String>,
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    pub runtime_mode: String,
    pub interaction_mode: String,
}
```

Validated settings for one named remote T3 Code peer under `[subagents.peers.<name>]`.

- `name` — Short peer identifier used in `subagent_spawn`.
- `transport` — Direct HTTP(S)/IPv6 or reverse-bridge transport.
- `default_project_id` — Default T3 Code `projectId` when `subagent_spawn` omits `project_id` and `scratch`.
- `default_provider` — Default T3 Code `providerInstanceId` for launched threads.
- `default_model` — Default model ID for launched threads when `model` is omitted.
- `runtime_mode` — Maximum T3 runtime mode (`T3-Mode-Limit` ceiling) sent on forwarded calls.
- `interaction_mode` — Maximum T3 interaction mode (`default` or `plan`) sent on forwarded calls.

Implements:

```rust
impl Clone for PeerSettings
impl Debug for PeerSettings
impl Eq for PeerSettings
impl PartialEq for PeerSettings
```

## enum `subagents::PeerTransport`

`src/subagents/settings.rs`

```rust
pub enum PeerTransport {
    Direct {
        url: taco_core::BaseUrl,
        token_env: Option<String>,
    },
    Bridge,
}
```

How Taco reaches a remote T3 Code environment's `/mcp` endpoint.

- `Direct` — Outbound HTTP/HTTPS directly to `<url>/mcp` (supports bracketed IPv6 literals and DNS).
  - `url` — Base URL of the remote T3 Code server, such as `http://[2001:db8::1]:3773`.
  - `token_env` — Optional environment variable holding the remote T3 Code Bearer token.
- `Bridge` — Reverse tunnel polled outbound by `taco bridge --peer <name>` against `[subagents.hub]`.

Implements:

```rust
impl Clone for PeerTransport
impl Debug for PeerTransport
impl Eq for PeerTransport
impl PartialEq for PeerTransport
```

## struct `subagents::SenderThread`

`src/subagents/mcp.rs`

```rust
pub struct SenderThread {
    pub session_id: String,
    pub session_name: String,
}
```

Originating Taco Session metadata attached via `T3-Sender-Thread`.

- `session_id` — Taco Session ID.
- `session_name` — Human-readable Session name.

Implements:

```rust
impl Clone for SenderThread
impl Debug for SenderThread
```

## struct `subagents::SubagentStore`

`src/subagents/store.rs`

```rust
pub struct SubagentStore {
    /* private fields */
}
```

SQLite store for remote subagent tasks.

### `subagents::SubagentStore::open`

```rust
pub async fn open(path: PathBuf, clock: Arc<dyn Clock>) -> Result<Arc<Self>, SubagentStoreError>
```

Open or initialize `<home>/.data/subagents.db`, clearing any unactivated reservations.

### `subagents::SubagentStore::reserve_slot`

```rust
pub async fn reserve_slot(&self, input: NewReservation, max_concurrent: usize) -> Result<(), SubagentStoreError>
```

Atomically enforce `max_concurrent` and insert a `'starting'` slot reservation.

### `subagents::SubagentStore::activate_started`

```rust
pub async fn activate_started(&self, task_id: &str, remote_thread_id: String, remote_link: Option<String>) -> Result<SubagentTask, SubagentStoreError>
```

Promote a `'starting'` reservation to `'running'` once `t3_thread_launch` returns `threadId`.

### `subagents::SubagentStore::abort_starting`

```rust
pub async fn abort_starting(&self, task_id: &str) -> Result<(), SubagentStoreError>
```

Release a `'starting'` reservation when `t3_thread_launch` did not yield a thread ID.

### `subagents::SubagentStore::get`

```rust
pub async fn get(&self, task_id: &str) -> Result<Option<SubagentTask>, SubagentStoreError>
```

Read one task by `task_id`.

### `subagents::SubagentStore::list_for_session`

```rust
pub async fn list_for_session(&self, session_id: SessionId, limit: usize) -> Result<Vec<SubagentTask>, SubagentStoreError>
```

List activated tasks belonging to `session_id`, newest first.

### `subagents::SubagentStore::list_pending_follow`

```rust
pub async fn list_pending_follow(&self) -> Result<Vec<SubagentTask>, SubagentStoreError>
```

List open or unnotified tasks that need background follower attention.

### `subagents::SubagentStore::mark_followup_running`

```rust
pub async fn mark_followup_running(&self, task_id: &str) -> Result<Option<SubagentTask>, SubagentStoreError>
```

Re-open a task as `Running` with `run_seq + 1` when `subagent_send` starts follow-up work.

### `subagents::SubagentStore::settle`

```rust
pub async fn settle(&self, task_id: &str, run_seq: u64, status: TaskStatus, summary: String, remote_link: Option<String>, notified: bool) -> Result<(Option<SubagentTask>, bool), SubagentStoreError>
```

Fence a transition from `'running'` at `run_seq` to a terminal status.

### `subagents::SubagentStore::mark_notified`

```rust
pub async fn mark_notified(&self, task_id: &str, run_seq: u64) -> Result<(), SubagentStoreError>
```

Mark an already-settled task's asynchronous parent Session notice as delivered.

## struct `subagents::SubagentTask`

`src/subagents/store.rs`

```rust
pub struct SubagentTask {
    pub task_id: String,
    pub parent_session_id: taco_core::SessionId,
    pub parent_session_name: String,
    pub peer: String,
    pub remote_thread_id: String,
    pub remote_link: Option<String>,
    pub title: String,
    pub role: Option<String>,
    pub status: TaskStatus,
    pub run_seq: u64,
    pub summary: Option<String>,
    pub notified: bool,
    pub created_at: String,
    pub updated_at: String,
}
```

Stored record for one remote T3 Code subagent task.

- `task_id` — Stable Taco-assigned ULID for `subagent_wait`, `subagent_send`, and `subagent_cancel`.
- `parent_session_id` — Originating Taco Session ID that owns this task.
- `parent_session_name` — Originating Taco Session name.
- `peer` — Peer name under `[subagents.peers.<name>]`.
- `remote_thread_id` — Remote T3 Code `threadId`.
- `remote_link` — Verbatim T3 thread `link` (`t3-thread://...`), when reported by the peer.
- `title` — Concise task title.
- `role` — Optional role (`research`, `implementation`, `review`, `test`).
- `status` — Current lifecycle state.
- `run_seq` — Monotonic sequence incremented on each `subagent_send` follow-up run.
- `summary` — Final summary or failure reason once settled.
- `notified` — Whether an asynchronous wakeup notice has been delivered for the current `run_seq`.
- `created_at` — Creation timestamp (RFC 3339 UTC).
- `updated_at` — Last status change timestamp (RFC 3339 UTC).

Implements:

```rust
impl Clone for SubagentTask
impl Debug for SubagentTask
impl<'de> Deserialize<'de> for SubagentTask
impl Serialize for SubagentTask
```

## struct `subagents::T3McpClient`

`src/subagents/mcp.rs`

```rust
pub struct T3McpClient {
    /* private fields */
}
```

Reusable Streamable HTTP MCP client supporting direct IPv6/HTTPS and reverse-bridge peers.

### `subagents::T3McpClient::new`

```rust
pub fn new(broker: Arc<BridgeBroker>) -> Result<Arc<Self>, McpError>
```

Build a client backed by `broker` for `t3-bridge` peers and `reqwest` for `t3-mcp` peers.

### `subagents::T3McpClient::call_tool`

```rust
pub async fn call_tool(&self, peer: &PeerSettings, sender: Option<&SenderThread>, tool: &str, arguments: Value, cancel: &CancellationToken) -> Result<Value, McpError>
```

Invoke an MCP `tool` with `arguments` on `peer`.

## enum `subagents::TaskStatus`

`src/subagents/store.rs`

```rust
pub enum TaskStatus {
    Starting,
    Running,
    Completed,
    Failed,
    Cancelled,
}
```

Lifecycle state of a dispatched remote subagent task.

- `Starting` — Quota slot reserved locally while `t3_thread_launch` is in flight.
- `Running` — Active or queued on the remote T3 Code peer.
- `Completed` — Remote run settled cleanly and final summary was captured.
- `Failed` — Remote run failed or exceeded follower retry budget.
- `Cancelled` — Explicitly interrupted via `subagent_cancel`.

Implements:

```rust
impl Clone for TaskStatus
impl Copy for TaskStatus
impl Debug for TaskStatus
impl<'de> Deserialize<'de> for TaskStatus
impl Eq for TaskStatus
impl PartialEq for TaskStatus
impl Serialize for TaskStatus
```

## const `subagents::MCP_PROTOCOL_VERSION`

`src/subagents/mcp.rs`

```rust
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";
```

Exact MCP protocol version advertised and required by T3 Code's `/mcp` server.

## const `subagents::SUBAGENT_CANCEL_TOOL`

`src/subagents/tools/specs.rs`

```rust
pub const SUBAGENT_CANCEL_TOOL: &str = "subagent_cancel";
```

Tool name interrupting and cancelling a remote subagent task.

## const `subagents::SUBAGENT_INSPECT_TOOL`

`src/subagents/tools/specs.rs`

```rust
pub const SUBAGENT_INSPECT_TOOL: &str = "subagent_inspect";
```

Tool name inspecting local task records or live remote thread timelines.

## const `subagents::SUBAGENT_PEERS_TOOL`

`src/subagents/tools/specs.rs`

```rust
pub const SUBAGENT_PEERS_TOOL: &str = "subagent_peers";
```

Tool name listing configured remote T3 Code peers and optionally probing capabilities/projects.

## const `subagents::SUBAGENT_SEND_TOOL`

`src/subagents/tools/specs.rs`

```rust
pub const SUBAGENT_SEND_TOOL: &str = "subagent_send";
```

Tool name sending a follow-up or steering message to an existing remote subagent task.

## const `subagents::SUBAGENT_SPAWN_TOOL`

`src/subagents/tools/specs.rs`

```rust
pub const SUBAGENT_SPAWN_TOOL: &str = "subagent_spawn";
```

Tool name launching a new subagent task on a remote T3 Code peer.

## const `subagents::SUBAGENT_WAIT_TOOL`

`src/subagents/tools/specs.rs`

```rust
pub const SUBAGENT_WAIT_TOOL: &str = "subagent_wait";
```

Tool name waiting concurrently on one or more remote subagent tasks.

## const `subagents::TABLE_OWNER`

`src/subagents/settings.rs`

```rust
pub const TABLE_OWNER: taco_kernel::TableOwner = _;
```

Owner of the `[subagents]` configuration table.

# module `taco_host::development::tree`

`src/development/tree.rs`

A directory as an exact value: file bytes by canonical relative path.

A source directory honors only the `.gitignore` files inside it, so its value is the same on
every machine. A write to it keeps ignored entries and `.git`, and is refused when one of them
is in the way, or when the write changes a `.gitignore` while ignored entries exist. A directory
Taco owns entirely, such as `sdk/`, is written exactly and loses everything else.

- struct `development::tree::FileTree` — Exact file bytes keyed by canonical paths relative to a directory.
- struct `development::tree::InvalidSourcePath` — Text that is not a source path: an empty, `.` or `..` part, a `\\`, or an absolute path.
- struct `development::tree::SourcePath` — A canonical UTF-8 path relative to a file tree, with `/` as its separator.
- enum `development::tree::WriteConflict` — What stands in the way of writing a directory.

## struct `development::tree::FileTree`

`src/development/tree.rs`

```rust
pub struct FileTree {
    /* private fields */
}
```

Exact file bytes keyed by canonical paths relative to a directory.

### `development::tree::FileTree::read`

```rust
pub async fn read(root: &Path) -> Result<Self, DevelopmentError>
```

Read source files using only ignore rules owned by this directory.

### `development::tree::FileTree::hash`

```rust
pub fn hash(&self) -> ContentHash
```

The hash of the canonical compact JSON manifest, with keys in byte order.

Implements:

```rust
impl Clone for FileTree
impl Default for FileTree
impl Eq for FileTree
impl PartialEq for FileTree
```

## struct `development::tree::InvalidSourcePath`

`src/development/tree/path.rs`

```rust
pub struct InvalidSourcePath(/* private field */);
```

Text that is not a source path: an empty, `.` or `..` part, a `\\`, or an absolute path.

Implements:

```rust
impl Debug for InvalidSourcePath
impl Display for InvalidSourcePath
impl Error for InvalidSourcePath
impl From<InvalidSourcePath> for DevelopmentError
```

## struct `development::tree::SourcePath`

`src/development/tree/path.rs`

```rust
pub struct SourcePath(/* private field */);
```

A canonical UTF-8 path relative to a file tree, with `/` as its separator.

### `development::tree::SourcePath::as_str`

```rust
pub fn as_str(&self) -> &str
```

The path as text, with `/` between its parts.

Implements:

```rust
impl AsRef<Path> for SourcePath
impl Borrow<str> for SourcePath
impl Clone for SourcePath
impl Debug for SourcePath
impl<'de> Deserialize<'de> for SourcePath
impl Display for SourcePath
impl Eq for SourcePath
impl FromStr for SourcePath
impl Ord for SourcePath
impl PartialEq for SourcePath
impl PartialOrd for SourcePath
impl Serialize for SourcePath
```

## enum `development::tree::WriteConflict`

`src/development/tree/write.rs`

```rust
pub enum WriteConflict {
    Unregistered {
        path: std::path::PathBuf,
    },
    Occupied {
        path: std::path::PathBuf,
    },
    Ignored {
        path: std::path::PathBuf,
    },
    IgnoreRulesChanged {
        path: std::path::PathBuf,
    },
}
```

What stands in the way of writing a directory.

A conflict is determined from the same directory observation as the planned writes.

- `Unregistered` — The file holds an edit that is not registered, which the write would overwrite.
  - `path` — The edited file.
- `Occupied` — An ignored entry occupies a path the target writes.
  - `path` — The ignored entry.
- `Ignored` — An ignored entry keeps the directory from being removed.
  - `path` — The ignored entry.
- `IgnoreRulesChanged` — The target's ignore rules differ, so this ignored entry could become source.
  - `path` — The ignored entry.

Implements:

```rust
impl Clone for WriteConflict
impl Debug for WriteConflict
impl Eq for WriteConflict
impl PartialEq for WriteConflict
impl Serialize for WriteConflict
```

# module `taco_host::subagents::bridge`

`src/subagents/bridge.rs`

Outbound reverse bridge between an edge T3 Code machine and Taco's `[subagents.hub]`.

Lets a T3 Code instance bound strictly to `127.0.0.1:3773` (or behind NAT without inbound IPv4)
dial outbound over IPv6 or HTTPS to Taco, long-polling MCP JSON-RPC requests without exposing
local ports or transmitting its local T3 Bearer token off the edge machine.

- struct `subagents::bridge::BridgeBroker` — same as `subagents::BridgeBroker`
- enum `subagents::bridge::BridgeCallError` — same as `subagents::BridgeCallError`
- struct `subagents::bridge::BridgeRequest` — same as `subagents::BridgeRequest`
- struct `subagents::bridge::BridgeResponse` — same as `subagents::BridgeResponse`
- struct `subagents::bridge::BridgeWorkerConfig` — same as `BridgeWorkerConfig`
- enum `subagents::bridge::BridgeWorkerError` — same as `BridgeWorkerError`
- fn `subagents::bridge::run_bridge_worker` — same as `run_bridge_worker`
- fn `subagents::bridge::start_hub_listener` — Bind and serve the HTTP/1.1 reverse-bridge hub until `stop` is cancelled and connections drain.

## fn `subagents::bridge::start_hub_listener`

`src/subagents/bridge/hub.rs`

```rust
pub async fn start_hub_listener(listen: std::net::SocketAddr, token: String, broker: std::sync::Arc<super::BridgeBroker>, stop: tokio_util::sync::CancellationToken) -> io::Result<(std::net::SocketAddr, tokio::task::JoinHandle<()>)>
```

Bind and serve the HTTP/1.1 reverse-bridge hub until `stop` is cancelled and connections drain.

# module `taco_host::subagents::mcp`

`src/subagents/mcp.rs`

Streamable HTTP MCP (`2025-06-18`) client compatible with `pingdotgg/t3code` `/mcp`.

Mirrors `PeerMcpClient.ts` in T3 Code: opens and caches an `mcp-session-id` per peer,
forwards `T3-Mode-Limit` and `T3-Sender-Thread`, automatically re-handshakes when a restarted
peer returns `HTTP 404`, and decodes both `application/json` and SSE `text/event-stream` frames.

- enum `subagents::mcp::McpError` — same as `subagents::McpError`
- struct `subagents::mcp::SenderThread` — same as `subagents::SenderThread`
- struct `subagents::mcp::T3McpClient` — same as `subagents::T3McpClient`
- const `subagents::mcp::MCP_PROTOCOL_VERSION` — same as `subagents::MCP_PROTOCOL_VERSION`

# module `taco_host::subagents::settings`

`src/subagents/settings.rs`

Configuration parser and validation for the `[subagents]` table in `config.toml`.

- enum `subagents::settings::DelegationMode` — same as `DelegationMode`
- struct `subagents::settings::HubSettings` — same as `subagents::HubSettings`
- struct `subagents::settings::PeerSettings` — same as `subagents::PeerSettings`
- enum `subagents::settings::PeerTransport` — same as `subagents::PeerTransport`
- struct `subagents::settings::SubagentSettings` — same as `SubagentSettings`
- const `subagents::settings::TABLE_OWNER` — same as `subagents::TABLE_OWNER`

# module `taco_host::subagents::store`

`src/subagents/store.rs`

Durable SQLite authority tracking remote subagent tasks across turns and restarts.

- struct `subagents::store::NewReservation` — same as `subagents::NewReservation`
- struct `subagents::store::SubagentStore` — same as `subagents::SubagentStore`
- enum `subagents::store::SubagentStoreError` — same as `SubagentStoreError`
- struct `subagents::store::SubagentTask` — same as `subagents::SubagentTask`
- enum `subagents::store::TaskStatus` — same as `subagents::TaskStatus`
