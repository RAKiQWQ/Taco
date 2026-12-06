<div align="center">

# TACO (`T3 Adapted enCO`)

### **Do Everything with Nothing**

TACO is adapted from [Enco](https://github.com/Darkatse/Enco) as a personal AI agent designed for **severely resource-constrained environments** — minimal, flexible, and built to be **your very first layer of interacting with your AI Agents**.

**English** · [简体中文](README.zh-CN.md)

[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.99.0-b7410e?style=flat-square&logo=rust)](rust-toolchain.toml)
[![Min RAM](https://img.shields.io/badge/RAM-256_MB_Min_%7C_1_GB_Rec-success?style=flat-square)](#system-requirements)

</div>

---

## Why TACO?

Always-on personal agents shouldn't require an expensive cloud server, yet heavy coding, multi-repo worktrees, and `rustc` builds shouldn't choke a tiny VM. **TACO** separates the **always-on personal control plane** (conversations, durable SQLite execution log, channels, memory, skills, schedules, and proactive pulses) from **heavy agentic & compute execution** across your workstations, sandboxes, and microVMs.

### Main Features

1. **Ultimate Minimal (`256 MB` Minimum RAM)**
   - **Single Rust binary + embedded Wasm components**: Serialized Cranelift JIT compilation gate, on-disk compiled-module cache, dynamic Wasm linear memory (`0` static 4 GiB reservation), 512 KiB fiber/thread stacks, 512 KiB SQLite page caches, and forced `mimalloc` physical page reclamation.
   - **Zero-Embedding Memory Mode**: Omit `[memory]` to run durable SQLite lexical recall with **0 MB vector-index overhead** and **no external embedding API required**; add `[memory]` anytime on 1 GB+ hosts for hybrid [TriviumDB](https://github.com/YoKONCy/TriviumDB) vector + keyword search.
   - **External Compute Offload (`[offload]`)**: Offload `cargo clippy / build / doc` Wasm plugin compilation and heavy `shell_exec(target = "remote")` jobs to [Fly.io Sprites](https://fly.io/sprites) (scale-to-zero microVMs with CoW checkpoints) or any SSH Linux host.

2. **Orchestrate Your Agents & Machines (`[subagents]` + `[proactive]`)**
   - **Native [T3 Code](https://github.com/pingdotgg/t3code) Cross-Machine Dispatch**: Built-in Streamable HTTP `/mcp` (`2025-06-18`) orchestrator modeled on [openai/codex](https://github.com/openai/codex) (`MultiAgentMode::Proactive`, `spawn / send / wait / cancel`) and `pingdotgg/t3code` (`PeerMcpClient` + crash-recoverable `RemoteDelegation` followers).
   - **IPv6-First & Zero-Port Reverse Bridge**: Reach home/office T3 Code machines directly over global IPv6 (`http://[240e:...]:3773`) without paying for public IPv4, or run `taco bridge` on NAT/localhost-only (`127.0.0.1:3773`) workstations so local T3 tokens never leave `127.0.0.1`.
   - **High-Agency Proactivity**: Inspired by [Hermes Agent](https://github.com/NousResearch/hermes-agent) — idle-gated `Check` & `Curate` pulses (`reply_skip` silence when quiet), progressive-disclosure `SKILL.md` workflows (`skill_view` / `skill_manage`), and a durable SQLite `notepad`.

3. **Easy to Deploy & Migrate**
   - **Zero-Touch Single-Key Bootstrap**: Set `TACO_BASE_URL`, `TACO_MODEL`, and `TACO_API_KEY` — `taco init` and `taco serve` auto-generate and register `config.toml` on first boot with zero manual steps.
   - **One-Command Portable Migration (`taco export` / `taco import`)**: Pack your entire agent brain (append-only SQLite execution log, memories, skills, notepad, subagent state, and plugins) into a single `.zst` archive and restore it onto another VM, container, or laptop in seconds.
   - **Self-Healing Wasm Boundary**: Live plugin hot-swapping, automatic generation rollback on crash/trap, and built-in safe mode guarantee no official modification or migration can lock you out.

---

## System Requirements

| Tier | CPU | Memory | Typical Workload |
|---|---|---|---|
| **Minimum** | 1 shared vCPU | **256 MB RAM** | Always-on daemon (`taco serve`), Telegram/Discord/QQ channels, zero-index lexical memory, proactive pulses, orchestrating remote T3 Code & Sprites |
| **Recommended** | 1–2 vCPU | **1 GB RAM** | Hybrid TriviumDB vector + keyword memory index, higher concurrent local child sessions, heavier local shell tools |

> Verified live on Fly.io free-allowance `shared-cpu-1x:256MB` & `512MB` Firecracker microVMs (`0 B` swap usage, `< 15 ms` p50 control-plane latency under 100% single-vCPU load, dedicated free public IPv6).

---

## Quick Start

### 1. Zero-Touch Container / Fly.io Deployment (Single API Key)

```bash
export TACO_BASE_URL="https://api.openai.com/v1"
export TACO_MODEL="gpt-4o"
export TACO_API_KEY="sk-..."

taco init
taco serve
```

In another shell (or via Telegram / Discord / QQ):

```bash
taco chat
# or send a single task:
taco send --wait "Check active T3 Code peers and run tests on my workstation"
```

### 2. Connect Your Workstation's T3 Code (`taco bridge` or Direct IPv6)

- **Behind NAT / `127.0.0.1:3773` (Reverse Bridge — zero inbound ports on your PC)**:
  Set `TACO_BRIDGE_TOKEN` on your cloud TACO instance, then run on your workstation:
  ```bash
  export TACO_BRIDGE_TOKEN="your-shared-bridge-secret"
  export T3_LOCAL_TOKEN="your-local-t3-mcp-token"
  taco bridge \
    --hub https://your-taco-app.fly.dev \
    --peer workstation \
    --target http://127.0.0.1:3773 \
    --target-token-env T3_LOCAL_TOKEN
  ```
- **Direct Global IPv6 (`[subagents.peers.<name>]` in `config.toml`)**:
  ```toml
  [subagents]
  mode = "proactive"

  [subagents.peers.home-pc]
  kind = "t3-mcp"
  url = "http://[240e:1234::1]:3773"
  token_env = "T3_HOME_TOKEN"
  ```

### 3. Migrate Anywhere in One Command

```bash
# On old host:
taco export taco-backup.taco.zst

# On new 256MB VM / laptop:
taco import taco-backup.taco.zst
taco serve
```

---

## Building from Source

Requirements: Rust `1.99.0` with `wasm32-wasip2` (pinned in [`rust-toolchain.toml`](rust-toolchain.toml)).

```bash
git clone https://github.com/Darkatse/Taco.git
cd Taco
cargo xtask build-factory
cargo build --profile dist -p taco
```

See [`examples/minimal-256m.toml`](examples/minimal-256m.toml) for a 256 MB setup and [`examples/low-resource-sprites.toml`](examples/low-resource-sprites.toml) for Fly.io Sprites build/shell offload.

---

## Documentation

- [docs/Usage.md](docs/Usage.md): CLI commands, channels (Telegram / Discord / QQ), `[subagents]`, `[offload]`, and `[proactive]` guide
- [docs/design/README.md](docs/design/README.md): Core invariants and architecture map
  - [docs/design/subagents.md](docs/design/subagents.md): Proactive multi-agent & cross-machine T3 Code `/mcp` orchestration
  - [docs/design/offload.md](docs/design/offload.md): 256MB–1GB host tuning & Fly.io Sprites / SSH offload
  - [docs/design/proactive.md](docs/design/proactive.md): Autonomous pulses, progressive-disclosure skills & notepad
- [sdk/wit/CONTRACT.md](sdk/wit/CONTRACT.md): Generated Wasm Component (`taco:plugin`) WIT contract

## Acknowledgements

TACO is adapted from [Darkatse/Enco](https://github.com/Darkatse/Enco), incorporates cross-machine `/mcp` orchestration patterns from [pingdotgg/t3code](https://github.com/pingdotgg/t3code) and proactive multi-agent lifecycles from [openai/codex](https://github.com/openai/codex), and draws autonomous skill/pulse design inspiration from [NousResearch/hermes-agent](https://github.com/NousResearch/hermes-agent).

## License

Released under the [Apache License 2.0](LICENSE).
