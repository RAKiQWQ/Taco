//! One Wasmtime engine for all plugins, plus host memory and cgroup limit detection.
//!
//! A dedicated thread, the epoch clock, ticks at a short fixed interval while any call may run
//! guest code, and sleeps otherwise. Guest code yields at every tick, so a timeout or cancellation
//! can stop even a guest stuck in a loop.
use crate::{WasmError, limits};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::JoinHandle,
};

/// Shared compiled-code engine; each logical invocation receives a fresh Store.
pub struct WasmEngine {
    pub(crate) engine: wasmtime::Engine,
    clock: Arc<Clock>,
    ticker: Option<JoinHandle<()>>,
}

/// What the epoch clock waits on.
#[derive(Default)]
struct Clock {
    state: Mutex<ClockState>,
    changed: Condvar,
}

#[derive(Default)]
struct ClockState {
    /// Calls that may run guest code now.
    calls: usize,
    /// The engine is going away.
    stopping: bool,
}

impl Clock {
    fn state(&self) -> MutexGuard<'_, ClockState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tick(&self, engine: &wasmtime::Engine) {
        let mut state = self.state();
        while !state.stopping {
            state = if state.calls == 0 {
                self.changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner)
            } else {
                let (state, _) = self
                    .changed
                    .wait_timeout(state, limits::EPOCH_TICK)
                    .unwrap_or_else(PoisonError::into_inner);
                engine.increment_epoch();
                state
            };
        }
    }
}

/// Keeps the epoch clock ticking until dropped; hold it while a call may run guest code.
pub(crate) struct Ticking<'a>(&'a Clock);

impl Drop for Ticking<'_> {
    fn drop(&mut self) {
        self.0.state().calls -= 1;
    }
}

impl WasmEngine {
    pub fn new(cache_dir: Option<PathBuf>) -> Result<Self, WasmError> {
        let low_resource = is_low_memory_host();
        let ultra_low = is_ultra_low_memory_host();
        let mut config = wasmtime::Config::new();
        let explicit_cache = std::env::var_os("TACO_WASM_CACHE_DIR")
            .map(PathBuf::from)
            .or(cache_dir);
        if let Some(dir) = explicit_cache
            && std::fs::create_dir_all(&dir).is_ok()
        {
            let mut cache_cfg = wasmtime::CacheConfig::new();
            cache_cfg.with_directory(dir);
            if let Ok(cache) = wasmtime::Cache::new(cache_cfg) {
                config.cache(Some(cache));
            }
        }
        config
            .wasm_component_model_async(true)
            .epoch_interruption(true)
            // Dynamic linear memory avoids reserving 4 GiB of virtual space per plugin Store on
            // 256M-1G machines while StoreLimits still caps growth at WASM_MEMORY_LIMIT.
            .memory_reservation(0)
            .memory_reservation_for_growth(if low_resource {
                2 * 1024 * 1024
            } else {
                16 * 1024 * 1024
            })
            .memory_guard_size(64 * 1024)
            .memory_init_cow(true)
            .table_lazy_init(true)
            .parallel_compilation(!low_resource);
        if low_resource {
            config
                .cranelift_opt_level(wasmtime::OptLevel::SpeedAndSize)
                .max_wasm_stack(256 * 1024)
                .async_stack_size(512 * 1024);
        }
        if ultra_low {
            config
                .debug_info(false)
                .wasm_backtrace_details(wasmtime::WasmBacktraceDetails::Disable);
        }
        let engine = wasmtime::Engine::new(&config).map_err(WasmError::Engine)?;
        let clock = Arc::new(Clock::default());
        let ticker = {
            let (clock, engine) = (clock.clone(), engine.clone());
            // Guest computation can occupy every executor worker; its clock must stay independent.
            std::thread::Builder::new()
                .name("taco-wasm-clock".into())
                .spawn(move || clock.tick(&engine))
                .map_err(WasmError::Clock)?
        };
        Ok(Self {
            engine,
            clock,
            ticker: Some(ticker),
        })
    }

    /// Start the clock for one call; it keeps ticking until every such call has ended.
    pub(crate) fn ticking(&self) -> Ticking<'_> {
        let mut state = self.clock.state();
        state.calls += 1;
        if state.calls == 1 {
            self.clock.changed.notify_one();
        }
        Ticking(&self.clock)
    }
}

fn forced_low_memory() -> bool {
    std::env::var_os("TACO_LOW_MEMORY").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// Whether this process runs under an ultra-constrained memory ceiling (`<= 512 MiB` or forced).
pub fn is_ultra_low_memory_host() -> bool {
    forced_low_memory() || effective_memory_mib().is_some_and(|mib| mib <= 512)
}

/// Whether this process runs on a low-resource host (`<= 2 GiB` effective RAM or `<= 2` cores).
pub fn is_low_memory_host() -> bool {
    if is_ultra_low_memory_host() {
        return true;
    }
    if std::thread::available_parallelism().is_ok_and(|cores| cores.get() <= 2) {
        return true;
    }
    effective_memory_mib().is_some_and(|mib| mib <= 2048)
}

/// Effective memory ceiling in MiB: minimum of Linux `MemTotal` and active cgroup v1/v2 limits.
pub fn effective_memory_mib() -> Option<u64> {
    let host_bytes = linux_memtotal_bytes();
    let cgroup_bytes = linux_cgroup_limit_bytes();
    let effective = match (host_bytes, cgroup_bytes) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }?;
    Some(effective.div_ceil(1024 * 1024))
}

fn linux_memtotal_bytes() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kib = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?;
    kib.checked_mul(1024)
}

fn linux_cgroup_limit_bytes() -> Option<u64> {
    let mut best: Option<u64> = None;
    let mut consider = |path: &Path| {
        if let Some(val) = read_cgroup_limit_file(path) {
            best = Some(best.map_or(val, |cur| cur.min(val)));
        }
    };
    consider(Path::new("/sys/fs/cgroup/memory.max"));
    consider(Path::new("/sys/fs/cgroup/memory/memory.limit_in_bytes"));
    if let Ok(cg) = std::fs::read_to_string("/proc/self/cgroup") {
        for line in cg.lines() {
            let mut parts = line.splitn(3, ':');
            let _id = parts.next();
            let controllers = parts.next().unwrap_or("");
            let rel = parts.next().unwrap_or("").trim_start_matches('/');
            if controllers.is_empty() {
                walk_cgroup_ancestors(
                    Path::new("/sys/fs/cgroup"),
                    rel,
                    "memory.max",
                    &mut consider,
                );
            } else if controllers.split(',').any(|c| c == "memory") {
                walk_cgroup_ancestors(
                    Path::new("/sys/fs/cgroup/memory"),
                    rel,
                    "memory.limit_in_bytes",
                    &mut consider,
                );
            }
        }
    }
    best
}

fn walk_cgroup_ancestors(base: &Path, rel: &str, filename: &str, consider: &mut impl FnMut(&Path)) {
    let mut current = if rel.is_empty() {
        base.to_path_buf()
    } else {
        base.join(rel)
    };
    loop {
        consider(&current.join(filename));
        if current == base {
            break;
        }
        let Some(parent) = current.parent() else {
            break;
        };
        if !parent.starts_with(base) {
            break;
        }
        current = parent.to_path_buf();
    }
}

fn read_cgroup_limit_file(path: &Path) -> Option<u64> {
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "max" {
        return None;
    }
    let bytes = trimmed.parse::<u64>().ok()?;
    // Ignore cgroup v1 unlimited sentinel values (>= 1 EiB).
    (bytes > 0 && bytes < (1_u64 << 60)).then_some(bytes)
}

impl Drop for WasmEngine {
    fn drop(&mut self) {
        self.clock.state().stopping = true;
        self.clock.changed.notify_one();
        if let Some(ticker) = self.ticker.take()
            && ticker.join().is_err()
        {
            tracing::error!("Wasm epoch clock panicked");
        }
    }
}
