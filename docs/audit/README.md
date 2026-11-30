# Great-Bevy 审查与修复档案（Audit）

本目录汇总多轮「健康体检 / 缺陷修复 / 规范化」的工作记录，是引擎质量状态的**唯一权威入口**。
根目录不再散落临时报告；历史原始报告以归档形式保存在 [`archive/`](archive/)。

---

## 1. 当前状态

2026-10-12 更新：M8 的问题、修复设计、CPU 回归与剩余限制见
[`2026-10-12-review.md`](2026-10-12-review.md)。下文 M6/M7 数据保留为历史证据，不代表本轮重新执行。

| 维度 | 状态 | 证据 |
|---|---|---|
| 工作区编译 | ✅ M8 通过 | `cargo check -j 4 --workspace --all-targets` → exit 0，0 error，50.90s（最终热缓存检查） |
| 编译告警 | ⚠️ M8 保留存量 10 处上游 deprecation 及原生构建诊断 | 当前 rustc **1.99.0**，项目 MSRV **1.95**；弃用来自 std 常量改名及 `Atomic::fetch_update`，位于 bevy_ui、bevy_ecs、bevy_picking、bevy_math、bevy_core_pipeline、bevy_sprite_render。保留旧 API 的 MSRV 兼容性；不宣称全工作区零告警 |
| 核心 crate 测试 | ✅ M8 变换、渲染库及 GPU 传输回归通过 | `bevy_transform --lib` 串行/多线程各 **16 passed**，CPU runner **23 passed**；渲染库包含两项真实 DX12 GPU 回归，共 **68 passed / 0 ignored**，均 0 failed。这些集合有重叠，不相加为独立用例数。M6 核心 ECS/tasks/transform **1410 passed / 5 ignored** 为历史结果 |
| 开发态运行效率 | ✅ 已修复 | `Cargo.toml` 补 `[profile.dev]` / `[profile.dev.package."*"]`；构建日志由 `[unoptimized + debuginfo]` 变为 `[optimized + debuginfo]` |
| 格式与换行 | ✅ M8 所改代码通过 | `cargo fmt -p bevy_render -p bevy_transform -- --check`、所改 diligent-rs 文件与 runner 的 rustfmt 检查、`git diff --check` 通过。M7 记录的 bind_group.rs / diligent_mapping.rs 两处存量格式也已清理；未宣称全仓格式已验证 |
| 注释语言 | ✅ 统一英文 | `crates/` 内仅剩上游日文按键名与 `bevy_reflect` Unicode 测试标识符 |
| Clippy 告警 | ⚠️ M8 检查通过，告警未清零 | 对 bevy_render / bevy_transform 的 all-targets 检查 exit 0；bevy_render lib 177、lib test 218（177 重复）、build script 8 条。M6 的 272 条计数为历史数据 |
| 全量测试 | ⚠️ M8 未运行全工作区测试 | 原生链接阻塞已修复，渲染库测试程序成功产出；本轮没有重跑全部示例与其他 crate 测试 |

---

## 2. 里程碑

| # | 名称 | 范围 | 状态 |
|---|---|---|---|
| M1 | 核心 ECS 与并发健全性 | `bevy_ecs` / `bevy_tasks` / `bevy_window` | 完成 |
| M2 | 子系统逻辑、计时与层级加固 | `bevy_time` / `bevy_transform` / `bevy_reflect` / `bevy_platform` | 完成 |
| M3 | 渲染子系统 unsafe 审计与编译阻塞修复 | `bevy_render` + examples | 完成 |
| M4 | 代码质量、lint 与格式化统一 | 全仓 | 完成（clippy 告警见 §4） |
| M5 | 全工作区验证 | 全仓 | 完成 |
| M6 | 逐模块审查、告警归零与开发态运行效率治理 | fork 自有代码 + 构建配置 | 完成（见 §3.4、§4） |
| M7 | Diligent 后端资源生命周期、映射栅栏与上下文锁重入 | `bevy_render` Diligent 路径 + `diligent-rs` | 完成（见 §3.5；无 GPU 运行期证据，见 §4.2/§4.5） |
| M8 | 纹理传输边界、映射契约、共享读回、层级查询与原生构建 | `bevy_render` + `diligent-rs` + `bevy_transform` | 已修复，CPU 与 DX12 传输回归通过；范围和限制见 [本轮报告](2026-10-12-review.md) |

---

## 3. 已修复问题汇总（按主题）

### 3.1 正确性与健全性（unsafe / UB / 竞态）

| 主题 | 位置 | 修复 |
|---|---|---|
| 稀疏集索引位反转与 `from_bits(0)` panic | `bevy_ecs::entity` | 改用 `from_raw_u32` + 检查式 `u32::try_from`（越界不再静默截断为 0 号实体） |
| scoped 任务 panic 时的借用释放 | `bevy_tasks::task_pool` | 保留上游 `Scope::drop` 取消语义（**曾一度被改为「等待任务跑完」，会把 panic 变卡死，已回滚**）+ 回归测试 |
| `edge_executor` 队列溢出丢任务 | `bevy_tasks::edge_executor` | `ArrayQueue` 满时溢出到 `SegQueue`，消费侧先主队列后溢出队列 |
| 热补丁资源读取数据竞争 | `bevy_ecs::schedule::executor::multi_threaded` | `HotPatchChanges` 的 tick 在 `Environment::new`（持有 `&mut World`）读取并存入原子量，改为 `Acquire` 载入 |
| 窗口句柄线程安全封装泄漏 | `bevy_window::raw_handle` | 句柄访问补充线程约束文档；`set_display_handle` 标记为 `unsafe` |
| `CommandQueue::append` 游标失配 | `bevy_ecs::world::command_queue` | 追加后重置 `other.cursor`，避免后续 `apply` 越界 `set_len` |
| 观察者触发 ID 回绕跳过新观察者 | `bevy_ecs::observer` | 「0 保留为哨兵」下沉到 `increment_trigger_id`（`u32::MAX → 1`），派发热路径不再含 `unsafe` |
| 反射远端类型 transmute 布局 | `bevy_reflect::type_registry` | 注册期校验 `size/align`，文档化 `repr(transparent)` 不变量 |
| Diligent 空指针解引用 / `mem::zeroed` 未校验 | `bevy_render::renderer::diligent_*` | 全部补 null 检查与 `SAFETY` 说明；偏移断言改为编译期常量断言 |
| `NonOwning<T>` 缺生命周期 → 安全代码可触发 UB | `diligent-rs::handle` | 补 `'a` + `PhantomData<&'a T>`，手工实现 `Clone`/`Copy`（原 `derive` 强加多余 `T: Copy`）；同步 `context.rs`/`swapchain.rs`/`texture.rs` 签名。此前文档声称“tied to the owning object”，但 `as_ref()` 是安全 fn 且类型无生命周期约束 |
| 锁中毒使渲染器永久失效 | `bevy_render::renderer::diligent_registry` | registry 4 把锁与 `CONTEXT_LOCK` 改为 poison-tolerant（`unwrap_or_else(PoisonError::into_inner)`）。diligent-rs 有 145 处 `expect()`，一次 panic 毒化即导致后续每帧 panic |

### 3.2 逻辑缺陷

| 主题 | 位置 | 修复 |
|---|---|---|
| 串行（默认特性）变换传播栈溢出 | `bevy_transform::systems` | 递归改写为显式工作栈（`Frame::Enter/Exit`），深度 1000 两种特性配置均通过 |
| 环检测预扫描 O(n²) | 同上 | 改为 `BTreeSet` 工作集，每条祖先链只走一次；遍历侧增加祖先集环保护 |
| 延迟命令执行顺序不确定 | `bevy_time::delayed_commands` | 提交顺序 `sequence`（单调计数）+ 按 `(submit_at, sequence)` 排序；提交循环先按 delay 排序 |
| `Timer::remaining`/`almost_finish` 下溢 panic | `bevy_time::timer` | `saturating_sub`（语义：elapsed 超出 duration 时剩余时间为 0） |
| 忽略歧义打印在未注册组件上 panic | `bevy_ecs::schedule` | 未知组件打印占位符而非 `unwrap` |
| 层级环导致静默跳过 / 迭代器死循环 | `bevy_transform` | 每帧环预扫描 + 警告；遍历侧二次防护（不再依赖无效的深度上限） |
| `#![expect(` 残留导致根 crate 编译失败 | `src/lib.rs` | 上一轮删除 `clippy::doc_markdown` 忽略项时留下未闭合属性，已闭合 |

### 3.3 规范与可维护性

| 主题 | 修复 |
|---|---|
| 中文代号注释（`方案 A/C`、`施工方案 §x`、`自研` 等） | 8 个文件 17 处改写为等义英文，保留内部方案编号 |
| 格式不合规包 | `bevy_anti_alias` / `bevy_solari` / `bevy_vendor_plugins` 经 `cargo fmt` 修正 |
| CRLF / 混合换行 / 制表符 / 末行换行 | 全仓归零 |
| 无谓的 API 面扩大 | `EntityIndex::from_bits` 由 `pub` 收回 crate 私有 |
| 上一轮重构残留的孤儿 lint 属性 | `bevy_transform::systems` 中 `#[expect(unsafe_code)]` 仍挂在已无 unsafe 代码的 `if` 上（递归改显式工作栈后遗留）→ 触发 `unfulfilled_lint_expectations`，已移除 |
| 嵌套 `fn` 后多余分号 / 冗余路径限定 / 未使用 glob 导入 | `bevy_ecs::observer::runner`、`bevy_tasks::task_pool`、`bevy_transform::systems` 各 1 处，已修正 |
| bindgen 重声明 C 运行时符号告警 ×5 | `diligent-sys`：`suspicious_runtime_symbol_definitions`（**非** `clashing_extern_declarations`），Windows x64 下 `-> u64` 与 `-> usize` ABI 等价，模块级 `#[allow]` |

---

### 3.4 开发态运行效率（M6）

| 主题 | 位置 | 修复 |
|---|---|---|
| **dev 全链路 `opt-level = 0`** | `Cargo.toml` | 新增 `[profile.dev] opt-level = 1` 与 `[profile.dev.package."*"] opt-level = 3`。此前 dev 构建下 ECS 查询迭代器、变换传播与整个渲染后端（均在依赖中）全部未优化，引擎实测比 release 慢一个数量级——这是“运行不高效”的根因 |
| 快速构建配置（历史 M6，M8 已修正） | `.cargo/config.toml`（gitignored） | M6 启用 Windows LLD，仅对不含 Diligent 的目标验证；M8 实际复现 `/GL` 不兼容，撤下本机强制配置并修复 `.cargo/config_fast_builds.toml` 模板 |
| 逐帧读环境变量 | `bevy_render::renderer::diligent_draw` | `std::env::var_os("DILIGENT_RS_NO_RESOLVE")` 原在 `begin_tracked_render_pass`（每帧多次）内共 2 处 → 提为 `OnceLock` 缓存（Windows 下 `var_os` 每次取进程环境锁并分配） |
| registry 读路径被 `Mutex` 串行化 | `bevy_render::renderer::diligent_registry` | 4 个 `Mutex<HashMap>` → `RwLock<HashMap>`：`resolve_*` 位于逐 draw 热路径（`set_vertex_buffer`/`set_index_buffer`/间接绘制），读远多于写 |

---

### 3.5 Diligent 资源生命周期、映射栅栏与上下文锁重入（M7）

| 主题 | 位置 | 修复 |
|---|---|---|
| registry 条目永不注销（慢速泄漏 + 已析构资源的裸指针存量） | `bevy_render::renderer::diligent_registry` | 新增 `RegistryRegistration`：随资源 wrapper 共享的注销 token，最后一个 clone 析构时按 `id` 摘除条目。`Buffer`/`Texture`/`WgpuTextureView`/`WgpuSampler` 把该字段声明在 `value` **之前**，利用「字段按声明顺序 drop」保证先注销、后释放原生句柄。取代 §4.3 原先建议的 `Weak`+`upgrade` 方案 |
| 交换链 back-buffer 视图每帧换指针，无法由某个资源 wrapper 的 `Arc` 承载 | `bevy_render::view::window` | `reserve_texture_view` 先发放 token、再由 `create_transition_texture_view` 挂接；`SurfaceData::Drop` 在世界关闭与表面重建路径上，于原生视图释放前 `clear_texture_view` |
| 整-pass 持锁与逐命令持锁自死锁 | `diligent_registry::context_guard` | `CONTEXT_LOCK` 改为**每线程可重入**（thread-local 深度计数，深度回到 0 才真正释放 `MutexGuard`）。render pass 在 begin→record→end 全程持有 `ContextGuard`（存入 `wgpu_compat::{RenderPass, ComputePass}` 与 `TrackedRenderPassInner::Diligent`），`diligent_draw::context_methods` 等逐命令 guard 变为重入；其它渲染系统仍被进程级锁串行化 |
| `MapBuffer(do_not_wait = false)` 被当作「已等待前序 GPU 工作」 | `render_device::wait_for_gpu` | Diligent 的 D3D12 后端并**不保证**该语义（`diligent-rs::context` 的文档已改写）。四处阻塞映射改为先 `create_fence` → `enqueue_signal` → `flush` → `fence.wait`，再以 `MAP_FLAG_DO_NOT_WAIT` 映射：`RenderDevice::map_buffer`、`CommandEncoder::run_pending_map`、`BufferSlice::map_async_blocking`、`texture::execute_texture_readback` |
| `clear_buffer` 只打日志的桩 | `wgpu_compat::CommandEncoder::clear_buffer` | 以分块（64 KiB 零缓冲）`UpdateBuffer` 实现；先校验 offset/size 的 4 字节对齐、`offset+size` 溢出与越界，失败一律 warn 并返回 |
| 队列上下文挂载点错位 + 能力未校验 | `renderer/mod.rs`、`settings.rs` | `RenderQueue::attach` 从每帧 `render_system` 移到 `RenderResources` 解包处（同时覆盖设备恢复后重新挂载），并去掉「只挂一次」的短路；`RenderCreation::Automatic` 发布资源前校验 DX12 backend、是否产出 device、`features & !disabled_features` 是否被当前兼容路径支持，任一不满足则告警并拒绝初始化 |
| feature mask 声称未实现的能力 | `renderer/diligent_features.rs` | 收回 `EXPERIMENTAL_RAY_QUERY`、`EXTENDED_ACCELERATION_STRUCTURE_VERTEX_FORMATS`、`ACCELERATION_STRUCTURE_BINDING_ARRAY`、`TIMESTAMP_QUERY*`、`EXPERIMENTAL_MESH_SHADER`、`CLEAR_TEXTURE`（AS 创建/构建、时间戳写入与解析、mesh pipeline stage 在兼容层均为空实现，native 支持不再等于可暴露）；对应单测断言由「contains」改为「不 intersects」 |
| `MappedBuffer`/`MappedTexture` 只借用 context、不借用被映射对象 | `diligent-rs::context` | `map_buffer`/`map_texture_subresource` 返回值的 `PhantomData` 同时借用 `&'a Buffer`/`&'a Texture`，防止映射期间对象提前释放 |
| `SwapChain::resize` 会在调用中释放借出的 RTV/DSV | `diligent-rs::swapchain` | 改为 `unsafe fn` 并写明调用方义务（失效所有借出视图、确保无命令仍引用旧缓冲）；`view/window` 两处调用点补 `SAFETY` 注释并「先摘 registry 条目、再 resize」 |
| 串行 `mark_dirty_trees` 遇层级环会无限循环 | `bevy_transform::systems` | 每个起点用 `BTreeSet` 工作集，命中重复即告警跳出（此前只有并行路径带环保护） |
| 验证时暴露的类型错误 | `render_resource/buffer.rs:272` | 首轮 `cargo check` 报 **E0599**：对 `diligent_rs::RenderDevice` 调用了只存在于 bevy_render `RenderDevice` 上的 `wait_for_gpu`。抽出以原生句柄为参数的自由函数 `render_device::wait_for_gpu(device, context)`，方法改为委托，`BufferSlice` 路径直接调用它 |

---

### 3.6 纹理传输与层级查询（M8）

完整问题表及修复方案见 [M8 报告](2026-10-12-review.md)。本轮修复上传数据越界风险、错误的 immutable buffer usage、映射读写与长度约束、纹理复制布局和捕获时机、循环层级查询，以及复制错误处理中的整数溢出。
优化包括共享不可变 BufferView、复用每帧标脏工作集、截图直接打包有效像素；增加可独立运行的渲染 CPU 回归工具，避免把原生链接限制当作无法验证任何渲染逻辑的理由。
原生构建另修复 LLD 与 MSVC `/GL` 对象不兼容、缓存读取失败误判及首次缺库后不重试的问题。真实 GPU 回归还发现并修复了数组纹理的原生维度标记错误。

---

## 4. 已知限制（未完成项）

1. **存量 Clippy 告警**：M8 已对 bevy_render / bevy_transform 复测，结果见 §1。以下 **272 条为 M6 时点**（clippy 1.98，集中在 `bevy_render` 的 Diligent 迁移代码）的历史分布：
   - `doc_markdown` 100 条（文档反引号）、`std_instead_of_core` 35 条（`core::io` 未稳定，**有意保留**）、
   - `arc_with_non_send_sync` 24 条、`result_large_err` 12 条、`is_multiple_of` 6 条，以及示例/工具类零散告警。
2. **`cargo test --workspace` 未跑全**：M8 未运行全工作区测试。旧轮次的示例链接曾报内存/磁盘不足；本轮实际发现的是 LLD 与 `/GL` 不兼容，已修复并通过渲染库原生链接及 68 项测试，不能继续用旧限制说明本轮所有目标的状态。
3. **registry 仍返回裸指针，安全性依赖调用方的借用**（M7 部分收敛）：`RegistryRegistration` 消除了「条目随累计创建无限增长」与「已析构资源的指针永久留存」，但 `resolve_*` 依旧返回 `*mut`，注册表自身不提供强引用。
   因此仍要求：查询期间使用方持有 wrapper 借用（`BindGroupEntry` 在 `create_bind_group` 期间借用、逐 draw 经 `BufferSlice`/`TextureView` 借用）。若未来出现「跨线程在 resolve 之后才使用裸指针」的路径，需要改为 `Weak` + `upgrade()` 返回强引用。
   另有两点存量特性：进程级 `OnceLock` 使多个 device 共享同一张表（按全局唯一 id 键控，故不会互相命中）；`define_atomic_id!` 的 `fetch_add` 单调发号、id 永不复用。
4. **`Cargo.lock` 未纳入版本控制**：`.gitignore` 忽略 `Cargo.lock`（继承自上游“库”定位），但本仓库交付引擎与示例，构建不可复现、依赖会漂移。建议 `git add -f Cargo.lock` 并移除该忽略规则（属仓库策略变更，待确认）。
5. **MSVC `/GL` 静态库需要 MSVC linker**：M8 实际确认 LLD 无法读取 `DiligentCore.lib` 的 LTCG 对象。已撤下本机 ignored `.cargo/config.toml` 中的 LLD 配置，并同步修改可提交的 `.cargo/config_fast_builds.toml` 模板；默认 MSVC 已成功链接渲染测试程序。若再次启用 LLD，需先重编不含 `/GL` 的原生库。
6. **格式验证范围有限**：M8 已修复 M7 记录的 bind_group.rs / diligent_mapping.rs 两个格式问题。所涉及的 Bevy 包逐包格式检查通过；diligent-rs 仅对触碰的 context.rs / lib.rs 运行 rustfmt，未批量改写其他源码与示例。全仓一次性 `cargo fmt --all --check` 在 M7 曾受 Windows 命令行长度限制（os error 206），本轮没有重新宣称全仓全洁。
7. **`CONTEXT_LOCK` 全局串行化**：`diligent_registry::context_guard()` 为每一次 Diligent 立即上下文调用加全局 `Mutex`。diligent-rs 明确记录立即上下文**非线程安全**（引擎录制到单条 D3D12 命令列表），故当前串行化是**正确性所需**；但渲染世界调度是多线程的，这是渲染录制的结构性瓶颈。M7 只把它改成「同一线程可重入」，使整-pass 持锁与逐命令持锁不再自死锁，**并未改变跨线程互斥**。彻底消除需让渲染图在单线程上录制，属架构级改动，未做。
8. **GPU 验证范围有限**：M8 首次通过真实 DX12 上的有初始数据缓冲区更新、fence 后映射、非零 mip/数组纹理上传与裁剪读回。完整渲染 pass、MSAA、截图、`clear_buffer` 及受 feature mask 影响的插件降级行为仍缺运行期证据。CPU 读回桥接的命令顺序与持久化限制见 [M8 报告](2026-10-12-review.md)。

---

## 5. 事故记录（2026-09-14）

在批量清理行尾空白时误用大小写不敏感的 `-replace`，误删行尾 `t`/`T`/反引号，波及 1100+ 文件。处置：git 检查点 → strip 匹配 / 词表校验 / 前缀匹配三轮定向还原 → 351 个未被前序改动污染的文件从 HEAD 全量还原 → 依据编译器逐项修复。最终工作区收敛为 87 个文件（2368+/978-），编译与核心测试全绿。

> 教训：批量文本改写必须使用大小写敏感、字符集显式且带干跑（`-WhatIf`）的实现；破坏性操作前先落检查点。

---

## 6. 归档

| 文件 | 说明 |
|---|---|
| [`archive/round1-project.md`](archive/round1-project.md) | 首轮：健康体检问题清单与里程碑（含逐条证据） |
| [`archive/round2-debug.md`](archive/round2-debug.md) | 次轮：独立复现的 12 项缺陷与修复验证 |
| [`archive/round3-normalization.md`](archive/round3-normalization.md) | 本轮：全仓规范化、审查发现与事故披露 |

项目记忆（逐日操作日志）位于 [`.ai-memory/`](../../.ai-memory/)。
