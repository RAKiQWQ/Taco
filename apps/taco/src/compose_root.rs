use crate::paths::Paths;
use anyhow::Result;
use std::sync::Arc;
use taco_host::{
    InstructionsContextSource, LIFELINE, Memories, MemoryContextSource, MemoryPaths, Notepad,
    OffloadAccess, PulseSupervisor, Skills, SqliteStore, StorePaths, SubagentSupervisor, Subagents,
    SystemClock,
    development::{Development, FactorySources, Following, Manual},
    development_tool_specs, development_tools, memory_tool_specs, memory_tools,
    native_tools_with_offload, notepad_tool_specs, notepad_tools, self_status_spec,
    skill_tool_specs, skill_tools,
    status::HostBuild,
    subagent_tool_specs, subagent_tools,
};
use taco_kernel::{FactoryPlugin, Kernel, KernelDeps, RegistryDeps, Store, Tool};
use taco_wasm::{WasmRuntime, plugin_limits};

include!(concat!(env!("OUT_DIR"), "/sdk.rs"));

include!(concat!(env!("OUT_DIR"), "/embedded_factory.rs"));

include!(concat!(env!("OUT_DIR"), "/manual.rs"));

include!(concat!(env!("OUT_DIR"), "/factory_sources.rs"));

pub(crate) struct Application {
    pub build: HostBuild,
    pub kernel: Arc<Kernel>,
    pub memories: Arc<Memories>,
    pub development: Arc<Development>,
    pub subagents: Arc<Subagents>,
    pub subagent_supervisor: SubagentSupervisor,
    pub channels: taco_host::channel::ChannelSupervisor,
    pub pulse: PulseSupervisor,
    pub manual: Following,
    pub paths: Paths,
}

#[expect(
    clippy::too_many_lines,
    reason = "composition root wires every host subsystem once in dependency order"
)]
pub(crate) async fn compose(paths: &Paths) -> Result<Arc<Application>> {
    tokio::fs::create_dir_all(paths.workspace()).await?;
    let store = SqliteStore::open(
        StorePaths {
            db: paths.db(),
            blobs: paths.blobs(),
            artifacts: paths.artifacts(),
        },
        paths.workspace(),
    )
    .await?;
    let store = Arc::new(store);
    let clock = Arc::new(SystemClock);
    let offload = OffloadAccess::new();
    let mut tools = native_tools_with_offload(store.node().await?.id, offload.clone())?;
    let runtime = Arc::new(WasmRuntime::with_cache(Some(
        paths.data().join("wasm-cache"),
    ))?);
    let sdk = sdk()?;
    sdk.write(&paths.home).await?;
    let manual = Manual::new(&paths.home, MANUAL_FILES, plugin_limits(), store.clone())?;
    let development = Development::new(
        paths.home.clone(),
        sdk,
        FactorySources::new(FACTORY_SOURCES)?,
        manual,
        store.clone(),
        runtime.clone(),
    );
    let registry = development
        .open(RegistryDeps {
            host_tool_names: host_tool_names(&tools)?,
            lifeline: LIFELINE.iter().map(|s| s.to_string()).collect(),
            store: store.clone(),
            runtime,
            factory: factory()?,
            composer: FACTORY_COMPOSER.parse()?,
            owners: taco_host::TABLE_OWNERS.into(),
            clock: clock.clone(),
        })
        .await?;
    offload.bind(registry.clone());
    // Follow before the first write, so no view published in between is missed.
    let manual = development.manual().clone().follow(registry.clone());
    development.manual().write(&registry).await?;
    let memories = Memories::open(
        MemoryPaths {
            db: paths.memory_db(),
            index: paths.memory_index(),
        },
        registry.clone(),
        clock.clone(),
    )
    .await?;
    let skills = Skills::new(paths.skills());
    let notepad = Notepad::open(paths.notepad_db(), clock.clone()).await?;
    let subagents = Subagents::open(
        paths.subagents_db(),
        registry.clone(),
        store.clone(),
        clock.clone(),
    )
    .await?;
    tools.extend(memory_tools(memories.clone())?);
    tools.extend(skill_tools(skills.clone())?);
    tools.extend(notepad_tools(notepad.clone())?);
    tools.extend(subagent_tools(subagents.clone())?);
    tools.extend(development_tools(development.clone(), registry.clone())?);
    let status = Arc::new(crate::status::StatusTool::default());
    tools.push(status.clone());
    let deps = KernelDeps {
        store: store.clone(),
        registry,
        home: paths.home.clone(),
        owner_instructions: Arc::new(InstructionsContextSource::owner_with_skills_and_subagents(
            paths.owner_instructions(),
            skills,
            subagents.clone(),
        )),
        profile_instructions: Arc::new(InstructionsContextSource::profile(paths.profiles())),
        memories: Arc::new(MemoryContextSource::new(memories.clone())),
        tools,
        clock: clock.clone(),
    };
    let kernel = Arc::new(Kernel::start(deps).await?);
    let build = HostBuild {
        version: env!("CARGO_PKG_VERSION").into(),
        revision: env!("TACO_REVISION").into(),
    };
    let pulse = PulseSupervisor::start(kernel.clone(), notepad, clock.clone());
    let subagent_supervisor =
        SubagentSupervisor::start(kernel.clone(), subagents.clone(), clock.clone());
    let application = Arc::new(Application {
        channels: taco_host::channel::ChannelSupervisor::start(
            kernel.clone(),
            store,
            clock,
            build.clone(),
        ),
        pulse,
        subagent_supervisor,
        subagents,
        build,
        kernel,
        memories,
        development,
        manual,
        paths: paths.clone(),
    });
    status
        .application
        .set(Arc::downgrade(&application))
        .map_err(|_| anyhow::anyhow!("application status was already bound"))?;
    Ok(application)
}

/// The plugins shipped in this binary.
fn factory() -> Result<Vec<FactoryPlugin>> {
    FACTORY
        .iter()
        .map(|&(name, id, artifact)| {
            Ok(FactoryPlugin {
                name: name.parse()?,
                id: id.parse()?,
                artifact,
            })
        })
        .collect()
}

/// Every tool name the host provides, which plugins may not take.
fn host_tool_names(tools: &[Arc<dyn Tool>]) -> Result<Vec<String>> {
    Ok(tools
        .iter()
        .map(|tool| tool.spec())
        .chain(memory_tool_specs()?)
        .chain(skill_tool_specs()?)
        .chain(notepad_tool_specs()?)
        .chain(subagent_tool_specs()?)
        .chain(development_tool_specs()?)
        .chain([self_status_spec()])
        .chain(taco_kernel::builtin_tool_specs()?)
        .map(|spec| spec.name)
        .collect())
}
