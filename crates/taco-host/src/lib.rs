//! Native storage, tools and context policies.
#![warn(missing_docs)]

pub mod channel;
mod clock;
mod context;
pub mod development;
mod file;
mod limits;
pub mod memory;
pub mod notepad;
pub mod offload;
pub mod proactive;
mod settings_cache;
pub mod skills;
mod sqlite;
pub mod status;
mod store;
pub mod subagents;
mod tools;

pub use clock::SystemClock;
pub use context::{
    InstructionsContextSource, ProfileInstructionFile, ProfileInstructionFiles,
    profile_instruction_files,
};
pub use memory::{
    Memories, MemoryContextSource, MemoryError, MemoryList, MemoryPaths, Recall, memory_tool_specs,
    memory_tools,
};
pub use notepad::{Notepad, NotepadError, notepad_tool_specs, notepad_tools};
pub use offload::OffloadAccess;
pub use proactive::{ProactiveError, ProactiveSettings, PulseSupervisor, QuietHours};
pub use skills::{SkillError, SkillSummary, SkillView, Skills, skill_tool_specs, skill_tools};
pub use sqlite::{SqliteSnapshotError, snapshot_database, verify_database};
pub use store::{SqliteStore, StorePaths, blob_path};
pub use subagents::{
    BridgeWorkerConfig, BridgeWorkerError, DelegationMode, SubagentError, SubagentSettings,
    SubagentStoreError, SubagentSupervisor, Subagents, run_bridge_worker, subagent_tool_specs,
    subagent_tools,
};
pub use tools::{
    LIFELINE, development_tool_specs, development_tools, native_tools, native_tools_with_offload,
    self_status_spec,
};

/// Configuration ownership for the host components assembled by the application.
pub const TABLE_OWNERS: [taco_kernel::TableOwner; 5] = [
    memory::TABLE_OWNER,
    channel::TABLE_OWNER,
    offload::TABLE_OWNER,
    proactive::TABLE_OWNER,
    subagents::TABLE_OWNER,
];
