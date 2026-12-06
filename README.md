<div align="center">

# Taco

Taco is a personal agent assistant forked from [Enco](https://github.com/Darkatse/Enco), tuned for 1 vCPU / 1 GiB RAM hosts with external VM build/shell offload (Fly.io Sprites and SSH) and high-agency autonomous pulses, progressive-disclosure skills, and a durable notepad. Built on a Rust kernel and WebAssembly plugins, able to modify, verify and roll back its own capabilities while running.
> Light, free, self-building. Always on.

**English** · [简体中文](README.zh-CN.md)

[![License](https://img.shields.io/github/license/Darkatse/Taco?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.99.0-b7410e?style=flat-square&logo=rust)](rust-toolchain.toml)

</div>

> [!NOTE]
> Taco is still in early development. The kernel (P0), plugin hot-swapping and automatic rollback (P1), self-maintained plugins (P2), channels as plugins (P3: conversation backtracking, Telegram, Discord and QQ OneBot), and delegation to child sessions are implemented. The next phase is the multi-device Space (P4); see the [roadmap](#roadmap). Features, interfaces and configuration formats may change before 1.0.

## What Taco is

Taco is designed as a personal assistant for a single owner. It runs with full permissions on its host machine, writes everything it does to an append-only log, and keeps its own memory store.

An agent ought to be free and adaptable, yet the real world is full of constraints. Taco sets out to answer one question: when the code, process or machine underneath a running agent changes, how does it adapt and continue safely?

The entire system follows one baseline rule: no change or migration submitted through the official path may break the agent's or the owner's ability to repair it. The full design lives in [docs/design/](docs/design/README.md) (in Chinese).

## Design

### Every capability is a plugin, guarded by the kernel

Every capability lives in a WebAssembly plugin. Taco can rewrite or replace any of them while running.

Model providers (OpenAI-Compatible, OpenAI Responses, Anthropic Messages, Gemini, DeepSeek), relevance decisions (TypeSafe), web search and fetch tools, the policy that assembles each model request (`composer`), and chat channels (Telegram, Discord, QQ OneBot) are all standalone WebAssembly components. The kernel only records facts, determines which code serves each round, validates requests and schedules execution. If you dislike how a plugin works, fork it, or ask your Taco to write a new one.

A plugin can only call what the [WIT contract](sdk/wit/CONTRACT.md) exposes, while the kernel enforces type and rollback safety, eliminating plugin dependency hell at the root.

### Live self-modification and automatic rollback

The agent is both the user of Taco and its long-term maintainer. Taco compiles the SDK and host documentation into a local manual automatically, so the agent can fix or write plugins by reading the manual and plugin source alone, without reading Taco's host source.

Changes to plugins, configuration and API endpoints are validated and registered together. Any crash or failure is rolled back to the last healthy version by a formal mechanism. When all plugins fail and cannot recover, Taco switches to a minimal built-in safe mode so it stays online, and stays with you.

### The record is its continuity

Every action leaves a record. That record is Taco's continuity: it recovers from crashes and settles on any machine. Designed for cyberspace from day one.

Every model request and tool call is written to an append-only log before it runs, so the model only ever sees recorded requests. A pure-function `composer` plugin assembles each request deterministically and commits it to disk, allowing work to resume across crashes or restarts. The SQLite log is the agent's anchor: a statically linked Rust binary plus a single-file SQLite log lets Taco run anywhere, restart anytime and migrate at will.

### Long-term memory

Long-term memories live in a dedicated SQLite database as the single source of truth. Recall goes through a [TriviumDB](https://github.com/YoKONCy/TriviumDB) index that combines vector search with keyword search tuned for Chinese text.

Memory is the soul of a personal assistant. Taco has shipped with a private memory store from day one: simple in structure, and effective in practice.

### 1c1g low-resource host tuning and external VM offload (`[offload]`)

Staying online 24/7 and running `rustc` have completely different resource profiles. Taco tunes Wasmtime for 1c1g hosts with dynamic linear memory (avoiding 4 GiB per-instance virtual reservations), single-threaded Cranelift compilation on constrained machines, bounded Tokio pools, and periodic `mimalloc` page collection.

With `[offload]` enabled (see [`examples/low-resource-sprites.toml`](examples/low-resource-sprites.toml)), Taco offloads `cargo clippy` / `build` / `doc` plugin compilation and opt-in `shell_exec(target = "remote")` workloads to **Fly.io Sprites** (scale-to-zero idle sleep, sub-second wakeups, persistent remote Cargo caches, and live CoW `checkpoint`s) or any OpenSSH Linux host—requiring zero local Rust toolchain on the 1c1g node while keeping local SQLite build caching, Wasm admission checks, and automatic rollback intact.

### High-agency proactivity: pulses, skills, and notepad (`[proactive]`)

Inspired by [Hermes Agent](https://github.com/NousResearch/hermes-agent), Taco acts proactively across time rather than waiting passively:

- **Idle-gated pulses (`[proactive]`)**: Seeds timestamps on boot so startup never triggers an immediate LLM call, respects civil `quiet_hours` and `min_idle_minutes`, and delivers first-class non-interactive `Pulse` events (`Check` and `Curate`) that finish silently with `reply_skip` unless something warrants telling the owner.
- **Progressive-disclosure skills (`skill_view` / `skill_manage`)**: Exposes only compact one-line summaries from `~/.taco/skills/<name>/SKILL.md` in the system context, loading full workflows and `references/` on demand while letting the agent author and refine reusable procedures.
- **Durable notepad (`notepad`)**: Topic-scoped SQLite scratchpad for watermarks, cursors, and watch items across scheduled runs and pulses without polluting long-term owner memories.

### External inputs enter only through mappers

External data is strictly typed into Taco's internal format, keeping every input consistent and reproducible.

Third-party tool servers (such as MCP), model services, web pages, documents, command output and chat protocols sit outside Taco's control, and enter the system only through mappers. A mapper is a zero-dependency WebAssembly component whose sole job is translating raw input into Taco's own types: it requires no trust, and the same input always yields the same result. Strong typing is the foundation of reliability.

### One ghost, roaming across machines (P4 and P5)

The idea is close to Ghost in the Shell: the assistant is the ghost, and each of your devices is a shell it can inhabit. Your phone, computer and server form one Space. Mid-conversation, the agent can leave your phone and continue on your server with its full record, while still calling back to the phone's camera or location remotely (P5).

Membership and ownership are maintained by a consensus control plane (CP). Chat connections use leases so another node takes over when the holder disappears; timers belong to sessions and fire on the node that runs the session. During a network split, the minority side continues running its own sessions. Even the single-node version already stores data in the multi-node shape (ULIDs, `(epoch, seq)` log positions, ownership bindings and content-addressed files).

When a node hits a fault (network outage, hardware failure or power loss), chat connections automatically fail over to another node once their lease TTL expires; active sessions use sticky ownership so two nodes never execute the same session at once, and can be safely taken over on another node with the owner's confirmation, taking their timers with them. Once recovered, the node syncs back to the latest state automatically.

### Small concept set and runtime overhead

The whole system is described with ten concepts and two rules for mutable state: each piece of state has one owner that applies changes in order, and callbacks return their writes for the owner to commit in one transaction. Chat connections, stateful tools and derived indexes all follow these two rules instead of each having a framework of its own. The design keeps a fixed vocabulary, where each word names one thing.

The kernel runs on tokio and the plugins on Wasmtime. On the desktop prototype, an incremental plugin build took about 1 s, compiling a component about 27 ms, creating an instance about 40 µs and calling it about 1.5 µs. Plugin overhead is small next to model latency, so performance work goes mainly into avoiding copies of large data.

Taco currently runs on macOS and Linux as a background service with a command-line client, and has been tested on macOS. Phones join later as full nodes (P5): Android runs plugins with Cranelift and iOS with the Pulley interpreter, handing active conversations back to an always-on node before the OS suspends the app. Windows support is on the roadmap, with Unix first: there the local protocol will use named pipes instead of Unix domain sockets.

## Roadmap

| Phase | Goal | Status |
|---|---|---|
| P0 | Kernel: sessions, durable log, crash recovery, OpenAI-Compatible and DeepSeek provider plugins, memory, reminders, safe mode | Done |
| P1 | Replacing plugins and configuration at runtime with health checks and rollback | Done |
| P2 | The agent maintains its own plugins from the generated manual and plugin source, verified by black-box evals | Done |
| P3 | Channels as plugins: conversation backtracking, Telegram, Discord and QQ OneBot mappers, quoted replies and forwards | Done |
| Delegation | Delegating work to child sessions on other models, each with its own topic in chat channels | Done |
| P4 | Multiple devices: consensus control plane, session roaming and takeover, replication, channel failover | In progress |
| P5 | Phones as nodes | Planned |
| Scripts | Sandboxed scripts orchestrating tool calls | Planned |

Each phase has acceptance criteria, listed in [docs/Roadmap.md](docs/Roadmap.md).

## AI-assisted setup

Hand the [Taco setup and usage skill](skills/taco-installation/SKILL.md) to your coding agent (such as Claude Code or Codex) to walk through building from source, initializing `~/.taco`, configuring models and memory, connecting Telegram, Discord and QQ, and verifying `taco status`. Tools that support skills can load the `skills/taco-installation` directory directly, or you can ask your assistant to read the file.

## Installation and development

### One-line install

On Linux and macOS (x64 and arm64):

```bash
curl -fsSL https://install.taco.sh | sh
```

By default the script installs the latest release, or the latest nightly build. To let Taco write and change its own plugins, also install [rustup](https://rustup.rs).

### Docker

The image `ghcr.io/darkatse/taco:edge` includes the pinned Rust toolchain, so Taco can build plugins inside the container. You can use [`docker-compose.yaml`](docker-compose.yaml):

```bash
mkdir -p taco-home
docker compose run --rm taco init
# edit taco-home/.taco/config.toml and put the API keys it names in .env
docker compose up -d
docker compose exec taco taco chat
```

### Building from source

Requirements: Rust 1.99.0 with the `wasm32-wasip2` target. The versions are pinned in `rust-toolchain.toml`, so `rustup` installs them on first build.

```bash
git clone https://github.com/Darkatse/Taco.git
cd Taco
cargo fetch                   # prefetch once; xtask commands run offline
for manifest in sdk/Cargo.toml evals/runner/Cargo.toml plugins/*/Cargo.toml; do
    cargo fetch --manifest-path "$manifest"
done
cargo xtask build-factory      # build the bundled plugins
cargo run -p taco -- init      # create ~/.taco and a config template
```

Edit `~/.taco/config.toml` (examples are in [`examples/`](examples/)), export the API key named in it, then start the service:

```bash
cargo run -p taco -- serve     # start the service
cargo run -p taco -- chat      # in another terminal
cargo run -p taco -- send --image photo.png "Describe this image"
```

Standing instructions live in `~/.taco/AGENTS.md` and `~/.taco/profiles/<name>.md`, and runtime data lives in `~/.taco/.data/`; set `TACO_HOME` to use a directory other than `~/.taco`. For day-to-day commands, image and file messages, conversation backtracking, plugin management, and Telegram, Discord or QQ setup, see the [usage and channel guide](docs/Usage.md) and [plugins/README.md](plugins/README.md) (in Chinese).

Before sending repository changes, run the offline gate:

```bash
cargo xtask check
```

To reclaim disk space, `cargo xtask prune` deletes compiled outputs the gate no longer uses and keeps the rest warm; `--dry-run` only reports their size.

## Documentation

- [docs/Usage.md](docs/Usage.md): CLI commands, multimodal messages, plugin management, and Telegram / Discord / QQ setup (Chinese)
- [skills/taco-installation/SKILL.md](skills/taco-installation/SKILL.md): installation and configuration skill for coding agents (Chinese)
- [docs/design/](docs/design/README.md): the design outline and the judgments behind each area (Chinese)
- [docs/Roadmap.md](docs/Roadmap.md): phases and their acceptance criteria (Chinese)
- [LESSONS.md](LESSONS.md): approaches that failed in practice; read before changing code (Chinese)
- [sdk/wit/CONTRACT.md](sdk/wit/CONTRACT.md): the plugin contract, generated from WIT
- [CONTRIBUTING.md](CONTRIBUTING.md): project principles and how to contribute

## Contributing

Issues and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first; pull requests target `main`.

## Acknowledgements

Taco is forked from [Darkatse/Enco](https://github.com/Darkatse/Enco), draws proactive agency patterns from [NousResearch/hermes-agent](https://github.com/NousResearch/hermes-agent), and takes design ideas from these projects:

- [Operit2](https://github.com/AAswordman/Operit2): devices as equal nodes, and moving work between them.
- [ZeroClaw](https://github.com/zeroclaw-labs/zeroclaw): plugins on WIT with Wasmtime directly, and applying configuration per generation so that late results from an old generation are ignored.
- [IronClaw](https://github.com/nearai/ironclaw): WASI component tools that the agent builds itself, and channel callbacks that each get a fresh instance while the host owns the event loop.
- [AstroBox](https://plugindoc.astrobox.online/): one plugin runtime across desktop, Android (Cranelift) and iOS (Pulley).
- [OpenClaw](https://docs.openclaw.ai/nodes): phones as nodes that expose device capabilities.
- [Iris](https://github.com/Lianues/Iris): how plugins are packaged, and releasing resources in reverse order.
- [deepseek-harness](https://github.com/deepseek-ai/deepseek-harness): registration as RAII, a single inbox, checking that what the model sees has been recorded, and a "What the model sees" section in each README.
- [TauriTavern](https://github.com/Darkatse/TauriTavern): mapping tool call IDs, normalizing arguments, reporting uncertain results as unknown, and the engineering principles in [CONTRIBUTING.md](CONTRIBUTING.md).
- [SillyTavern](https://github.com/SillyTavern/SillyTavern): its prompt manager is why request assembly is a plugin chosen per conversation.
- [Zed](https://zed.dev/): evolving a WIT contract by keeping older versions linked.

The design also looks through five lenses. Erlang gave the idea of processes that own their state and swap code under supervision. Plan 9 gave per-process namespaces and the `import` and `cpu` commands, which became the capability snapshot of a round, `invoke` and `roam`. Smalltalk showed a live system that changes itself while running. Lisp treats code as data, and Taco treats its log and every model request the same way. Boundary types translate foreign data once, at the edge, into a language's own types: F# and Idris type providers, Elm decoders, Typed Racket's typed imports with blame, and [TypeScript's content mappers](https://github.com/microsoft/typescript-go/pull/4712). Taco's mappers follow them, and add what their history taught: mappers cannot perform I/O, and external contracts are pinned instead of queried live.

Taco is built on [Wasmtime](https://wasmtime.dev/), [tokio](https://tokio.rs/) and [SQLite](https://sqlite.org/). Memory recall uses [TriviumDB](https://github.com/YoKONCy/TriviumDB) by [@YoKONCy](https://github.com/YoKONCy).

## License

Released under the [Apache License 2.0](LICENSE).
