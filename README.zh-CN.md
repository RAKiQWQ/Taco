<div align="center">

# TACO (`T3 Adapted enCO`)

### **Do Everything with Nothing · 以极简驭万物**

TACO 改编自 [Enco](https://github.com/Darkatse/Enco)，专为**极端受限硬件环境**打造的个人常驻 AI Agent——轻量、灵活、可扩展，致力于成为**你与所有 AI Agents 交互的第一入口层（First Layer）**。

[English](README.md) · **简体中文**

[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.99.0-b7410e?style=flat-square&logo=rust)](rust-toolchain.toml)
[![Min RAM](https://img.shields.io/badge/内存需求-最低_256_MB_%7C_推荐_1_GB-success?style=flat-square)](#系统配置要求)

</div>

---

## 核心定位

7×24 小时在线的私人助理不该绑定昂贵的服务器，而跨仓库改码、Git Worktree 并行开发与 `rustc` 编译也不该拖垮一台微型云主机。**TACO** 将**全天候个人控制面**（多渠道对话、SQLite 确定性执行日志、长期记忆、渐进式技能、定时与主动脉冲）与**重度 Agent / 编译算力**彻底解耦，以百兆级内存统筹调度你的主力开发机、云端沙箱与弹性微虚拟机。

### 三大核心特性

1. **Ultimate Minimal · 极致轻量（最低仅需 `256 MB` 内存）**
   - **单二进制 + 内嵌 Wasm 组件**：低内存串行 Cranelift 编译门控、磁盘预编译缓存、按需动态线性内存（消除每实例 4 GiB 虚拟地址预留）、512 KiB 协程/线程栈、512 KiB SQLite 页缓存，以及 `mimalloc` 强制物理页回收。
   - **零外部嵌入记忆模式**：省略 `[memory]` 时自动启用纯 SQLite 词法记忆召回（**0 MB 向量索引常驻开销**，无需额外部署 Embedding API，一把聊天模型 Key 即可跑通全套记忆读写）；在 1 GB+ 环境配置 `[memory]` 即可无缝切换 [TriviumDB](https://github.com/YoKONCy/TriviumDB) 混合向量检索。
   - **外部算力卸载（`[offload]`）**：支持将 Wasm 插件 `cargo clippy / build / doc` 编译与 `shell_exec(target = "remote")` 重负载任务卸载至 [Fly.io Sprites](https://fly.io/sprites)（空闲自动休眠、亚秒唤醒、CoW 快照）或任意 SSH 主机。

2. **Orchestrate Your Agents & Machines · 统筹调度你的 Agents 与机器**
   - **原生 [T3 Code](https://github.com/pingdotgg/t3code) 跨机子代理派遣（`[subagents]`）**：融合 [openai/codex](https://github.com/openai/codex) 的 `MultiAgentMode::Proactive` 主动并行委派原语（`spawn / send / wait / cancel`）与 `pingdotgg/t3code` 的 Streamable HTTP `/mcp`（`2025-06-18`）协议及崩溃可恢复后台追踪器（`SubagentSupervisor`）。
   - **IPv6 优先直连 + 零端口反向隧道（`taco bridge`）**：既支持通过免费公网 IPv6 直连家庭/办公开发机（`http://[240e:...]:3773`，无需购买独立 IPv4），也支持在 NAT 内网或仅监听 `127.0.0.1:3773` 的机器上运行 `taco bridge` 主动出站长轮询——本机 T3 凭证永不离开 `127.0.0.1`。
   - **高主动性闭环（`[proactive]`）**：参考 [Hermes Agent](https://github.com/NousResearch/hermes-agent)，支持免打扰时段门控的自主 `Check / Curate` 脉冲（无事自动 `reply_skip` 静默）、按需加载的 `SKILL.md` 渐进式技能（`skill_view / skill_manage`）与持久化 `notepad` 记事本。

3. **Easy to Deploy & Migrate · 极简部署与无损迁移**
   - **单环境变量零配置启动**：仅需设置 `TACO_BASE_URL`、`TACO_MODEL`、`TACO_API_KEY`，首次执行 `taco init && taco serve` 自动生成并校验生效配置，开箱即聊。
   - **一行命令跨机迁移（`taco export` / `taco import`）**：将完整 Agent 状态（追加式执行日志、记忆库、技能、记事本、子代理追踪记录与插件）一键打包为单个 `.zst` 压缩归档，数秒内在任意 256MB 云主机、容器或笔记本上完整恢复。
   - **Wasm 契约隔离与崩溃自动回退**：插件与配置按代际原子切换，异常自动回滚至最近健康版本，极端故障下退入内置最小安全模式，永远在线。

---

## 系统配置要求

| 档位 | CPU | 内存需求 | 适用负载 |
|---|---|---|---|
| **最低配置（Minimum）** | 1 共享 vCPU | **256 MB RAM** | 7×24 常驻守护（`taco serve`）、Telegram/Discord/QQ 接入、零索引 SQLite 词法记忆、主动脉冲、跨机调度远程 T3 Code 与 Sprites |
| **推荐配置（Recommended）** | 1–2 vCPU | **1 GB RAM** | 开启 TriviumDB 向量+关键词混合记忆检索、更高本地子会话并发及中等强度本地命令 |

> 已在 Fly.io 免费额度 `shared-cpu-1x:256MB` 与 `512MB` Firecracker 微虚拟机实测验证（`Swap = 0 B`、单核 100% 满载下控制面延迟 `p50 < 15 ms`、免费独立公网 IPv6）。

---

## 快速开始

### 1. 零配置极速启动（仅需一把模型 API Key）

```bash
export TACO_BASE_URL="https://api.openai.com/v1"
export TACO_MODEL="gpt-4o"
export TACO_API_KEY="sk-..."

taco init
taco serve
```

在另一终端（或通过 Telegram / Discord / QQ 私聊）直接对话：

```bash
taco chat
# 或单次发送任务：
taco send --wait "查看在线的远程 T3 Code 节点，并在 workstation 上并行修复 bug 与运行测试"
```

### 2. 接入其他机器上的 T3 Code（`taco bridge` 或 IPv6 直连）

- **本机无公网入站端口 / T3 Code 仅监听 `127.0.0.1:3773`（推荐反向桥接）**：
  在云端 TACO 设置 `TACO_BRIDGE_TOKEN`，然后在运行 T3 Code 的本机执行：
  ```bash
  export TACO_BRIDGE_TOKEN="与云端一致的桥接密钥"
  export T3_LOCAL_TOKEN="本机 T3 Code MCP Bearer Token"
  taco bridge \
    --hub https://your-taco-app.fly.dev \
    --peer workstation \
    --target http://127.0.0.1:3773 \
    --target-token-env T3_LOCAL_TOKEN
  ```
- **本机拥有公网 IPv6（在 `config.toml` 中直连）**：
  ```toml
  [subagents]
  mode = "proactive"

  [subagents.peers.home-pc]
  kind = "t3-mcp"
  url = "http://[240e:1234::1]:3773"
  token_env = "T3_HOME_TOKEN"
  ```

### 3. 一键打包与跨机迁移

```bash
# 在旧机器导出完整状态包：
taco export taco-backup.taco.zst

# 在新 256MB 主机 / 本地电脑恢复并启动：
taco import taco-backup.taco.zst
taco serve
```

---

## 从源码构建

环境要求：Rust `1.99.0` 及 `wasm32-wasip2` 目标（已固定在 [`rust-toolchain.toml`](rust-toolchain.toml)）。

```bash
git clone https://github.com/Darkatse/Taco.git
cd Taco
cargo xtask build-factory
cargo build --profile dist -p taco
```

256MB 极简单 Key 配置示例见 [`examples/minimal-256m.toml`](examples/minimal-256m.toml)，Fly.io Sprites 远程编译卸载配置见 [`examples/low-resource-sprites.toml`](examples/low-resource-sprites.toml)。

---

## 文档索引

- [docs/Usage.md](docs/Usage.md)：日常命令、多模态消息、Telegram/Discord/QQ 接入、`[subagents]`、`[offload]` 与 `[proactive]` 指南
- [docs/design/README.md](docs/design/README.md)：架构总纲与核心不变式
  - [docs/design/subagents.md](docs/design/subagents.md)：主动子代理派遣与跨机 T3 Code `/mcp` 调度设计
  - [docs/design/offload.md](docs/design/offload.md)：低配常驻裁剪与外部 VM 算力卸载
  - [docs/design/proactive.md](docs/design/proactive.md)：自主脉冲、渐进式技能与记事本闭环
- [sdk/wit/CONTRACT.md](sdk/wit/CONTRACT.md)：由 WIT 自动生成的插件契约文档

## 致谢

TACO 改编自 [Darkatse/Enco](https://github.com/Darkatse/Enco)，跨机 `/mcp` 编排与后台追踪吸收了 [pingdotgg/t3code](https://github.com/pingdotgg/t3code) 的设计，主动多代理协同原语参考了 [openai/codex](https://github.com/openai/codex)，自主脉冲与技能沉淀机制借鉴了 [NousResearch/hermes-agent](https://github.com/NousResearch/hermes-agent)。

## 许可证

基于 [Apache License 2.0](LICENSE) 发布。
