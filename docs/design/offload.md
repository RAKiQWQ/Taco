# 低配常驻与远程算力卸载

## 常驻控制面与峰值编译算力分离

为什么：私人助理需要 7×24 小时在线守候消息、定时与渠道连接，适合部署在廉价的 1c1g 云主机或边缘设备上；而 Rust/Wasm 插件构建（`cargo clippy`、`cargo build --release`、`cargo doc`）与大型测试属于秒级突发的 CPU 与内存密集型工作。若要求同一台机器既常驻又本地跑 `rustc`，1 GiB 内存会在并发编译与 Cranelift 代码生成时耗尽，磁盘也会被编译缓存占满。

因此 Taco 把常驻宿主限制为状态归属者与轻量运行时：Wasmtime 采用按需线性内存（不预留 4 GiB 虚拟地址空间），在低配机器上使用单线程 Cranelift 编译并收敛 Tokio 阻塞线程池；而插件构建与显式声明的重负载命令可经 `[offload]` 卸载到外部 Linux VM（如空闲自动休眠、毫秒级唤醒且保留持久化磁盘缓存的 Fly.io Sprites，或任意批处理 OpenSSH 主机）。

落点：`crates/taco-wasm/src/engine.rs`、`apps/taco/src/main.rs`、`crates/taco-host/src/offload`。

## 远程构建只替换编译器调用，不替换本地准入与内容寻址

为什么：按照《总纲》"运行中的行为 ⟺ 已登记的代际"与"值不可变，身份稳定"，谁拥有源码、制品与手册的权威，比编译器在哪台机器上运行更重要。若让外部 VM 直接修改注册表或跳过宿主校验，外部环境漂移就会绕过试用与回退门禁。

因此远程构建与本地构建共享同一条准备路径：先查本机 SQLite 构建缓存，命中则根本不唤醒远程 VM；未命中时把本机嵌入式 SDK 与插件目录树按相同相对结构同步到远程工作区，远程执行固定工具链校验、`clippy`、`build` 与 `doc`，取回 `.wasm` 字节、更新后的 `Cargo.lock` 与 rustdoc JSON，随后仍在本机完成空配置加载探测、`README.md` 生成段写回、导航手册落库与源码未变校验。本机不需要安装 `rustc` 或 `cargo`，但代际安全不变式没有一处放松。

落点：`crates/taco-host/src/development/build.rs`、`crates/taco-host/src/development/remote.rs`。

## 远程命令执行遵循与本地相同的副作用未知结算

为什么：网络超时或调用取消发生时，远程 VM 上的脚本可能已经执行了一半。按照《总纲》"外部效果如实结算"，有副作用的工具一旦发出执行请求而无法确认结局，唯一诚实的报告是 `unknown`。

因此 `shell_exec` 通过可选目标把重负载命令显式发往外部 VM（支持执行前上传相对路径文件、执行前创建 Sprites 写时复制快照、执行后拉回产物），而一旦远程执行阶段发生取消或超时，一律结算为 `Outcome::Unknown`，绝不伪装为未执行的 `Failed`。

落点：`crates/taco-host/src/tools/shell.rs`、`crates/taco-host/src/offload/sprites.rs`。
