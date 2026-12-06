# 主动子代理派遣与跨机 T3 Code 调度设计（`[subagents]`）

Taco 常驻在 512 MiB–1 GiB 的低成本云主机（如 Fly.io 免费额度的 `shared-cpu-1x:512MB` + 独立公网 IPv6）上担任个人助理的持久控制面，而重度代码仓库探索、Git Worktree 并行改码、测试验证往往位于开发者的主力工作站或云端开发沙箱中的 [T3 Code](https://github.com/pingdotgg/t3code)。

`crates/taco-host/src/subagents` 融合了 [openai/codex](https://github.com/openai/codex) 的主动多代理生命周期（`MultiAgentMode::Proactive`、`spawn / send / wait / cancel`、`<subagent_notification>`）与 `pingdotgg/t3code` 的 Streamable HTTP `/mcp`（`2025-06-18`）跨环境委派协议（`PeerMcpClient` + `RemoteDelegation`），为 Taco 提供原生跨机子代理调度能力。

## 1. 双模网络拓扑：IPv6 直连与零公网端口反向桥接

针对「云端控制面拥有独立 IPv6、边缘工作机无独立 IPv4（仅有公网 IPv6 或位于严格 NAT 后）」的真实网络条件，Taco 同时支持两种节点接入模式：

1. **IPv6 / HTTPS 直连模式（`kind = "t3-mcp"`）**
   - 直接通过字面量 IPv6（如 `http://[240e:...:1]:3773`）、Tailscale IPv6（`http://[fd7a:...]:3773`）或 HTTPS 地址访问远端 T3 Code 的 `/mcp` 接口。
   - 实现完整 `2025-06-18` MCP 会话握手（`initialize` -> 缓存 `Mcp-Session-Id` -> `notifications/initialized`），自动附带 `T3-Mode-Limit` 权限收窄头与 `T3-Sender-Thread` 溯源头；当远端 T3 Code 重启返回 `HTTP 404` 时自动重建会话，同时兼容 `application/json` 与 `text/event-stream` SSE 帧解码。
2. **反向隧道桥接模式（`kind = "t3-bridge"` + `taco bridge`）**
   - 当本机 T3 Code 仅监听 `127.0.0.1:3773`（避免明文暴露凭证）或本机防火墙禁入站连接时，Taco 在 `[subagents.hub]` 上开启轻量 HTTP/1.1 桥接监听（如 `[::]:8080`，可通过 Fly.io 免费独立 IPv6 `[2a09:...]:443` 或 TLS 域名暴露）。
   - 在工作机上运行 `taco bridge --hub https://<app>.fly.dev --peer workstation --target http://127.0.0.1:3773 --target-token-env T3_LOCAL_TOKEN`：
     - 工作机主动出站长轮询（20 秒保活块，无惧代理超时断连），本地注入 `T3_LOCAL_TOKEN`，**本机 T3 Code 的凭证永不离开 `127.0.0.1`**。
     - 请求在边缘侧并发转发，长耗时 `t3_thread_wait` 绝不阻塞并发的 `t3_thread_read` 或新任务下发。

## 2. 主动委派策略与生命周期原语

参考 `openai/codex` 的 `MultiAgentMode::Proactive`，开启 `mode = "proactive"` 后，`InstructionsContextSource` 会在每个 Round 自动向主人上下文注入当前在线的远端 T3 Code 节点名册与主动并行委派指引：无需等待主人显式说出「使用子代理」，只要任务包含可并行的跨仓探索、独立 Git Worktree 改码、多视角代码审查或重负载测试，Taco 即可主动拆解并并发派遣：

| 工具 | 对应 T3 MCP / Codex 原语 | 职责 |
|---|---|---|
| `subagent_peers` | `orchestrator_capabilities` + `t3_project_list` | 查看已配置的远端节点及桥接在线状态，按需实时探测远端机器的可用模型与项目列表 |
| `subagent_spawn` | `t3_thread_launch` / `spawn_agent` | 在远端节点拉起新线程，支持 `role`、`project_id`、`scratch` 与 `isolation = "worktree"`（独立分支隔离），默认异步立即返回 `task_id` |
| `subagent_send` | `t3_thread_send` / `send_input` | 向已有 `task_id` 追加后续任务或中途纠偏（`auto` / `queue` / `steer` / `restart`），自动递增 `run_seq` 重新挂载后台追踪 |
| `subagent_wait` | `t3_thread_wait` / `wait_agent` | 并发等待一个或多个 `task_id`（有界 `1..=45s`），适合需要当轮汇总的快速子任务 |
| `subagent_inspect` | `t3_thread_read` | 查看当前 Session 已派遣的任务记录，或实时拉取远端线程的 `messages` / `activity` |
| `subagent_cancel` | `t3_thread_interrupt` / `close_agent` | 中断远端正在运行的子代理线程并标记为 `cancelled` |

## 3. 崩溃可恢复的后台追踪器（`SubagentSupervisor`）

对标 `pingdotgg/t3code` 的 `RemoteDelegation.ts`：

- 所有远端任务元数据持久化在 `<home>/.data/subagents.db`（WAL 模式）。即使 512 MiB 主机上的 `taco serve` 重启，`SubagentSupervisor` 启动后也会自动恢复追踪所有 `status = 'running'` 的远端任务。
- 每个未完结任务由独立的异步 Follower 以 25 秒有界窗口调用 `t3_thread_wait(untilDelegatedWorkSettled = true)`；偶发网络抖动按指数退避重试，鉴权失效或 `thread_not_found` 立即失败收敛。
- 远端线程完结后，Follower 自动调用 `t3_thread_read` 提取最终回复与原样 `t3-thread://...` 链接，并通过确定性幂等事件 ID（`EventId::subagent_report`）向父 Session 投递非交互的 `EventBody::Pulse { cycle: PulseKind::Subagent }`（`<subagent_notification>`）。若仍有其他兄弟子代理在跑，父 Session 可记录进展后调用 `reply_skip` 保持静默，待全部子代理收敛后再一次性向主人汇报。
