# 云尾兽 MVP 实施清单

## Windows 运行故障修复（进行中，2026-08-11）

### 交互与设置可靠性修复（进行中，2026-08-11）

- [x] I1：红测锁定 v3 `normalizedY` 权威快照可解锁设置页，且前端 patch 不接受 Rust 专属纵坐标。
- [x] I2：红绿实现单一有序 `InputObservation` 上报队列，禁止拖拽 start/move/end 并发乱序。
- [x] I3：红绿把拖拽状态转换与 Tauri 窗口副作用分离；锁内不得同步查询或设置窗口。
- [ ] I4：Rust、配置、格式和 TypeScript 静态回归已通过；Vitest 被当前 WSL 缺失 Linux Rollup 可选包阻塞，Windows 新候选程序尚未构建和验收。

### I1–I3 回归记录

- 红测：先新增 v3 `normalizedY` 设置快照解锁和 Rust 专属字段不得由前端 patch 的 TypeScript 用例；新增拖拽 start/move/end 严格有序、失败后后续事实仍可投递的队列用例；新增“光标跨屏时以光标所在显示器拖拽”的 Rust 用例。
- 实现：严格 settings 解析接纳完整权威快照的 `normalizedY`，但拒绝前端 patch 写入；`InputObservationDispatchQueue` 串行投递前端事实；Rust 拖拽在锁外读取光标、尺寸、显示器和执行窗口移动，锁内只更新规划器；移除仍会在锁内执行窗口移动的旧 `reanchor_from_settings` 路径。
- 自动验证：`npm run config:check`、`npm run assets:check`、`npm run typecheck`、隔离 `cargo test --manifest-path src-tauri/Cargo.toml`（78 通过）、`cargo fmt --check`、`git diff --check` 均通过。
- 未验证：`npm test` 在启动 Vitest 前因当前 WSL `node_modules` 缺少 `@rollup/rollup-linux-x64-gnu` 停止；未安装依赖。尚未从 `D:\\H\\yunwei` 重建 Windows 可执行文件，也未在原生 Windows 手工验证拖拽或设置交互；现有 `dist`/旧 exe 不可作为本次修复的验收对象。

## 宠物固定落点与低打扰表现修复（进行中，2026-08-11）

- [ ] R1：红测固定 home、拖放取消、局部活动轨道与 v3 安全位置迁移。
- [ ] R2：绿实现 Rust 固定落点、拖拽命中保持与分钟级无跳跃行为计划。
- [ ] R3：红绿实现 Rust 气泡四向避让和独立窗口安全定位。
- [ ] R4：红绿实现前端静止 idle、拖拽失去捕获取消与完整协议快照消费。
- [ ] R5：运行 Rust/TypeScript/配置回归；记录 Windows 原生拖拽、气泡、DPI 验收和环境限制。

- [x] W1：记录红证据：Windows 设置 apply 持续 `ioFailure`，并存在当前 `D:\\H\\云尾兽` 二进制的 AppHangB1 报告。
- [x] W2：先补 Windows 原子替换、禁用 autostart 幂等性与诊断文案的失败测试，再修复设置保存链路。
- [x] W3：先补运行时锁边界与首帧就绪的失败测试，再移除持锁窗口同步查询并实现安全显示握手。
- [x] W4：补充 Windows 安全烟测脚本；不得覆盖 `D:\\H\\云尾兽` 既有安装目录或其二进制。
- [ ] W5：自动回归与 `x86_64-pc-windows-gnu` 条件编译已通过；原生 Windows 构建、烟测与人工复验受当前 WSL 对 `cmd.exe`/PowerShell 的权限拒绝阻塞，待在 `D:\\H\\yunwei` 执行。
- [x] W6：以红测修复 Windows 主线程菜单/单实例自锁；回调只投递意图，不能同步等待主线程菜单操作。
- [x] W7：以确认式、可重试的有效首帧握手替换一次性 `bridgeReady` / `firstFrame`；禁止 1×1 或透明首帧显示窗口。
- [ ] W8：统一所有展示入口的 readiness 门禁，并去除隐藏状态下的高频同步窗口查询和完整 Canvas 像素扫描（已完成 readiness 门禁、隐藏期降频与 64×64 Canvas 采样；窗口几何缓存/Win32 光标直读仍待独立修复）。
- [ ] W9：补齐启动、菜单、第二实例、首帧与窗口展示诊断，运行自动回归；已记录 renderer bootstrap/ACK 接受或拒绝和 second-instance，菜单命令时长心跳仍待补齐；原生 Windows 烟测与人工复验仍单独记录。

### W6–W7 回归记录

- 红测：新增 Rust/TypeScript 严格 `RendererReadyObservation`，`1×1`、透明、旧 epoch、旧序号和未知字段不得放行。旧 `presentation_observed` / `bridgeReady` / `firstFrame` 运行时入口已删除。
- 实现：Tray 与 single-instance 的 Windows UI 回调只派发后台意图；`handle_menu` 先复制设置再调用事务，避免 `if let` 临时 `MutexGuard` 重入。第二实例复用 `effective_visible && presentation_ready`，不再强制展示未就绪的 WebView。
- 启动：前端先注册严格监听，再获取 `presentation_bootstrap`；Canvas 保持真实布局、绘制后采样非透明像素并等待 Rust ACK。失败按 100/300/1000/2000/5000/10000ms 重试。命中区域采样限定为 64×64。
- 自动验证：隔离 `cargo test --manifest-path src-tauri/Cargo.toml` 75 通过；`tsc --noEmit`、`cargo fmt --check`、`git diff --check` 通过；`cargo check --target x86_64-pc-windows-gnu` 通过。`npm run check` 的 config/assets/typecheck 通过，但 Vitest/Vite 因当前 WSL `node_modules` 缺少 `@rollup/rollup-linux-x64-gnu` 停止；未安装或升级依赖。
- Windows：烟测已改为启动 5 秒内必须存在可见 pet 窗口，并用 `WM_NULL`、`IsHungAppWindow` 和 WER 检查响应；尚未在原生 Windows 执行，W5/W8/W9 不能标记完成。

### W2–W4 回归记录

- 红证据：当前 `D:\\H\\云尾兽\\yunweishou_desktop.exe` 的 JSONL 连续记录 `settings apply ioFailure`，且 WER 有同一路径的 `AppHangB1`。前者由“写入临时文件后仍持有句柄即调用 `ReplaceFileW`”触发；后者的高风险锁环来自运行时锁内 `outer_position` / `outer_size` / `cursor_position` 同步查询。
- 设置修复：临时句柄在替换前释放；已有目标用合法的 `ReplaceFileW(flags=0)`，首次写入使用 `MoveFileExW(REPLACE_EXISTING|WRITE_THROUGH)`；autostart 改为先读取状态、仅变更时写入，因此“关闭且不存在注册项”不再降级。设置页现在区分“日志不可用”与“其他系统能力降级”。
- 窗口修复：pet 静态配置初始隐藏；Canvas 立即绘制简化形象，资源加载有边界超时；前端只上报严格、带序号的 `bridgeReady` / `firstFrame` 事实，Rust 在 M2 可见条件下决定显示。命中检测改为复制状态、解锁、再执行同步窗口查询与窗口命令。
- 自动验证：`cargo test --manifest-path src-tauri/Cargo.toml` 75 通过；`npm run check` 13 文件、71 用例通过；`cargo fmt --check` 与 `git diff --check` 通过。Windows 原生执行仍待 W5，不得据此宣称问题已在实机消失。

## M4 产品化收尾（自动实现完成；原生 Windows 发布验收未完成，2026-08-09）

- [x] M4.0：只读复审 M1/M2/M3 六项权威门禁；自动门禁通过，M2/M3 原生 Windows 验收仍按既有授权标记为未验证。
- [x] M4.1：红绿实现 settings schema v2、默认/迁移/归一化、损坏回退、原子写入和最后有效配置保护。
- [x] M4.2：红绿实现统一 `SettingsPatch` / 完整快照 / 安全错误协议，以及固定位置、尺寸、节奏、说话频率、显示与命中策略。
- [x] M4.3：红绿实现动态普通设置窗口、托盘复用 patch、智能命中/完全穿透与安全位置恢复。
- [x] M4.4：红绿实现开机启动、单实例激活、异常恢复和本地结构化脱敏限量日志的成功/失败端口。
- [x] M4.5：红绿实现 TypeScript 严格协议、设置页权威快照/失败回滚和局部命中事实；不使用 localStorage 或前端业务规则。
- [x] M4.6：完成共享 JSON 夹具、配置边界检查和 Rust/TypeScript 完整自动回归。
- [x] M4.7：按第 19 节记录自动验证、Windows 未验证、安装包/签名状态、风险和回滚方案；未完成原生验收时不得报告 M4 完成。

### M4 TDD / Review

- 设置与持久化红绿：先以缺失 schema v2、迁移/损坏恢复、原子替换故障注入、事务 rollback fake 形成编译或断言红测；实现字段默认/归一化、临时文件 `sync_all`、非 Windows 原子 rename、Windows `ReplaceFileW` / `MoveFileExW(WRITE_THROUGH)` 及显式回滚结果。运行时重锚失败现在返回明确错误并恢复旧磁盘、autostart、窗口与 planner 策略，不再伪报成功。
- 窗口策略红绿：先锁定 smart/click-through 命令、断屏/屏外恢复、三档尺寸与固定桌面工作区语义；前端只压缩 Canvas alpha 行段，Rust 轮询光标并执行 native ignore。终审红测发现 large + 200% DPI 的 520px backing store 会超过协议上限，现降采样到不超过 512 的事实网格。
- 设置页与协议红绿：严格 v2 完整快照、序号、枚举、范围、错误白名单、失败后非乐观恢复均由 Vitest 覆盖。终审红测发现无说明文本时恢复状态不可见，以及无关联快照会提前结束 pending；现使用固定恢复文案，并仅由对应 invoke 响应结束 patch 请求。非法 Tauri payload 也在 Rust 内解析为明确 `SettingsError`。
- 生命周期与诊断：fake autostart、single-instance、window port、resource fallback 与日志 sink 均覆盖成功/失败；第二实例仍服从 M2 `effective_visible`，bubble 安全属性配置失败时保持禁用。日志仅闭集字段，1 MiB、最多 3 份备份，日志失败不阻塞启动；一般启动降级与 `loggingAvailable` 已分离。
- 共享协议：`tests/fixtures/protocol/m4-productization.json` 同时由 Rust 和 TypeScript 消费，覆盖权威/非法快照、错误、旧设置/缺失字段/损坏 JSON、页面与托盘共同 scale patch，以及失败场景目录；实际失败决策由相应 fake 端口单元测试执行。
- 完整自动回归：`npm run check` 通过（12 个测试文件、66 个用例，含双入口 Vite 构建）；`cargo test --manifest-path src-tauri/Cargo.toml` 通过（71 个用例）；`cargo fmt --check`、`git diff --check` 通过。`cargo check --target x86_64-pc-windows-gnu` 通过，证明 Windows 条件代码可编译；MSVC check 在 Tauri build script 查找不到 `llvm-rc` 时停止，未进入应用代码验证。
- Windows 验收/发布：未在原生 Windows 10/11 x64 执行托盘/设置重启持久化、命中、DPI 双屏、拔插/睡眠、autostart、single-instance、日志、NSIS 安装卸载、WebView2 bootstrapper 或两小时稳定性；版本仍为 `0.1.0`，未签名，本轮无已验收安装包、无可报告安装包路径，M4 不能标记为完整完成。
- 风险与回滚：原生透明窗口命中、Win32 原子替换、插件策略和安装器仍需实机证明。发布异常时撤回候选包并恢复上一已验收版本；设置迁移/patch 失败保留最后有效文件，断屏回主显示器安全工作区，命中事实缺失回退到可交互小窗口，bubble 安全配置失败保持隐藏；不得删除用户设置。

### M4 固定决策

- 静态透明窗口仍严格只有 `pet` 与 `bubble`；设置页由 Rust 创建/复用第三个普通小窗口，不是透明覆盖层。
- 固定位置表示不跟随前台窗口落脚点，但仍可在已保存显示器的桌面工作区活动；非法/断开的显示器必须恢复到安全工作区。
- 节奏预设：安静 15–30 秒/30–75 秒，默认 8–15 秒/15–45 秒，活泼 4–8 秒/8–25 秒；说话频率：静默禁用 ambient、较少 16–30 分钟、默认 8–15 分钟。
- `soundEnabled` 仅迁移、校验和呈现；M4 不新增未经 Rust 表现协议授权的声音触发。
- 本轮只做自动验证。原生 Windows 10/11 x64 的安装、卸载、WebView2、DPI、窗口命中、单实例、开机启动和两小时稳定性均保持“未验证”，不得生成虚假的安装包或签名结论。

### M4 前置审查证据

- Rust `RuntimeData` 持有设置、行为规划器、语音策略与环境快照；窗口位置只由 Rust 应用。TypeScript 仅归一化输入、播放计划和呈现气泡。
- 生产运行时未发现 `BehaviorEngine`、`pet://state`、`move_pet` 回退路径；v2 `MotionPlan` / `RuntimeSnapshot` 在 Rust 和 TypeScript 均执行版本、序号和计划 ID 校验。
- M2 环境/可见性策略与 M3 语料、权重、去重、冷却、ambient 均位于 Rust；bubble 保持独立透明窗口。
- 基线回归：`npm run check`（8 个测试文件、47 个用例）与 `cargo test --manifest-path src-tauri/Cargo.toml`（41 个用例）通过；`cargo fmt --check`、`git diff --check` 通过。

## M3 成为有性格的朋友（自动验证完成；Windows 原生验收用户豁免、未验证，2026-08-09）

- [x] M3.1：逐个红绿实现严格 `InputObservation` 与单击、连击、悬停、抚摸、拖拽取消采样。
- [x] M3.2：逐个红绿实现 Rust `ActivityState`、`SpeechContext` 与互动准入。
- [x] M3.3：逐个红绿实现本地分类语料、固定 RNG 权重、去重、分类/全局冷却与回退。
- [x] M3.4：逐个红绿实现严格 `BubbleDirective`、独立气泡呈现、替换、过期和旧 ID 防护。
- [x] M3.5：逐个红绿实现仅由 Rust 驱动的 8–15 分钟 ambient 调度与统一限流。
- [x] M3.6：完成 Tauri 接线、共享 JSON 夹具、双窗口边界检查和完整回归。
- [x] M3.7：按第 19 节写完成报告，明确 M2/M3 Windows 手工验收均为用户豁免、未验证。

### M3 固定决策

- 人格为荒诞搞怪、会调侃的最佳损友；不攻击用户能力、外貌或情绪。
- 均衡陪伴：全局冷却 12 秒，ambient 每 8–15 分钟由 Rust 重新抽取。
- 本轮无声音、无额外动作、无设置页、无远程语料；所有人格反馈只走 Rust `BubbleDirective`。
- 用户明确允许 M2 原生 Windows 验收未完成时进入 M3，并同时豁免本轮 M3 原生 Windows 手工验收；两项均不得标记为通过。

### M3 TDD / Review

- 输入与 TS 协议红：`pet-model` 依次因缺少 timestamped single/repeated/hover/petting/drag 与 `BubbleDirective` parser 失败；sampler 依次因模块、连击/悬停/抚摸/拖拽/取消/隐藏/跨 pointer/pointer leave/阈值首帧缺失失败。绿：严格 v2 parser 与 `InputObservationSampler` 通过，旧 `GestureTracker`、`interaction-facts` 被深模块替换。
- Rust 协议与策略红：模型测试先因 `RepeatedClick`、`BubbleDirective` 等类型缺失编译失败；speech 测试先后锁定活动准入、固定权重、分类/全局/单句冷却、空候选、fallback、ambient、取消拖拽和旧 expiry。终审追加红测发现 32 条 FIFO 会提前遗忘单句冷却，已拆为独立 `line_last_used`；取消拖拽末帧失败也改为仍无条件释放/落地。
- 气泡红：`BubblePresenter` 先因模块/parser 缺失失败；随后覆盖替换、教程优先、隐藏清理、旧 timer、expiry 和非法协议。终审追加红测证明启动恢复会延长 Rust 时长，现按 `issuedAtMs + durationMs - now` 只呈现剩余时长。
- 共享夹具：`tests/fixtures/protocol/m3-personality-interaction.json` 同时驱动 Rust 输入/气泡/expiry 解析、反馈/冷却/去重/ambient、M2 四类抑制，以及 TS ambient/覆盖/旧序号/旧关闭顺序。
- 权威审查：生产 TypeScript 静态测试扫描所有 `.ts`，禁止语料文本、`Math.random`、`setInterval` 和旧手势/本地应答路径；Rust 从 planner 行为与 M2 可见性派生 `ActivityState`。配置测试固定只有 `pet` 300×300 与 `bubble` 260×96 两个透明非全屏窗口，bubble 不聚焦，Rust 设置鼠标穿透。
- 完整回归：`npm run check`、`cargo test --manifest-path src-tauri/Cargo.toml`、`cargo fmt --check` 与 `git diff --check` 通过（最终数量见完成报告）。
- Windows：按用户 2026-08-09 后续明确指示，P7 中“Windows 验收前冻结 M3”的旧结论已被本轮豁免取代；M2 与 M3 原生 Windows 验收均为“用户豁免、未验证”，不是通过。

## M3 前置门禁修复复审（自动修复完成；Windows 原生验收待执行，2026-08-09）

- [x] P7.1：以失败测试锁定单击事实归一化不携带前端音效/应答决策。
- [x] P7.2：移除宠物窗口对点击和键盘输入的本地音效选择，只保留输入事实上报。
- [x] P7.3：运行 TypeScript、Rust、协议和完整回归，复审五项 M1/M2 门禁。
- [ ] P7.4：在原生 Windows 10/11 x64 完成 M2.6 手工验收并记录证据；当前环境无法替代时保持未完成。

### P7 执行约束

- 只修复审查确认的既有前端反馈权威越界，不实现 M3 语料、权重、冷却、ambient、气泡协议或新互动。
- 不恢复 v1、`BehaviorEngine`、`pet://state`、`move_pet` 等旧权威路径。
- 原生 Windows 验收未实际执行前，不得报告 M2 或 M3 完成。

### P7 Review

- 红：`npm test -- src/interaction-facts.test.ts` 先因模块不存在失败；第二轮先因 `reportSingleClick` 不存在失败。
- 绿：单击事实归一化与单次上报测试通过；Pointer 单击和 Enter/Space 共用同一事实出口。前端 `SoundGate`、`PetAudioPlayer`、本地点击音效选择及其策略测试已删除，现阶段不播放音效，等待后续由 Rust 授权的表现协议。
- 回归：`npm run check`（8 文件、26 用例）通过；清理 `src-tauri/target` 中引用旧 `/home/adduser/desktop` 的 9.3 GiB 可重建缓存后，原始 `cargo test --manifest-path src-tauri/Cargo.toml`（23 用例）通过；`cargo fmt --check` 与 `git diff --check` 通过。
- 门禁复审：Rust 权威、旧回退移除、v2 严格序号协议和前端只上报/播放边界自动检查通过；M2.6 仍不通过完成条件。当前 Ubuntu 22.04 / WSL2 只会运行非 Windows 空环境适配，不能替代 Win32、DPI、透明窗口、跨屏拖拽、模式切换、拔插与睡眠恢复的原生验收，因此 M3 继续冻结。

## M1/M2 权威与协议前置修复（完成，2026-08-04）

- [x] P6.1：以失败测试锁定设置、重置与启动只经 `BehaviorPlanner` 重锚并由 Rust 应用窗口位置。
- [x] P6.2：以失败测试锁定 v2 严格 `RuntimeSnapshot` 与两个窗口一致的旧序号拒绝。
- [x] P6.3：以失败测试锁定 Rust 专用教程气泡指令，移除前端语料、`pet_clicked` 与 `pet://bubble`。
- [x] P6.4：运行 TypeScript、Rust、共享夹具和完整回归；记录 Windows 验收豁免。

### P6 执行约束

- 本轮采用破坏性 `protocolVersion: 2` 迁移；运行时不保留 v1 回退。
- 本轮只修复 M1/M2 权威与协议前置条件，不实现 M3 语料、权重、冷却、ambient 或其他互动策略。
- 用户明确豁免本轮 M2 原生 Windows 手工验收；该验收仍未执行，不能标记为已通过。

### P6 TDD、回归与审查记录

- P6.2 红：`npm test -- src/runtime-snapshot-receiver.test.ts` 因缺少 `runtime-snapshot-receiver` 模块失败；绿：共享接收器拒绝旧序号，`PlanPlayer` 和教程气泡均复用它。
- P6.3 红：`CARGO_TARGET_DIR=/tmp/yunwei-p6-red-model cargo test --manifest-path src-tauri/Cargo.toml tutorial_bubble_directive_requires_a_v2_id_sequence_and_consistent_visibility` 因 `TutorialBubbleDirective` 不存在报 E0422；绿：v2 指令模型、Rust 文案生产与 TypeScript 呈现器通过。
- P6.1：`planner_placement` 纯测试确认设置锚点在 planner footing 上；启动、更新、重置均先 `reanchor`，仅 `apply_m1_position` 写入窗口位置。
- 协议：MotionPlan、RuntimeSnapshot、输入、动画与教程指令统一为 v2；夹具更新为 v2，v1/未知版本由严格解析安全拒绝。
- 回归：`npm run check`（8 文件、28 用例）通过；默认 `cargo test --manifest-path src-tauri/Cargo.toml` 仍受既有 `/home/adduser/desktop` Tauri 权限缓存路径阻断，隔离 `CARGO_TARGET_DIR=/tmp/yunwei-p6-verify cargo test --manifest-path src-tauri/Cargo.toml`（23 用例）通过；`git diff --check` 通过。
- 审查：两路只读审查先发现 bubble 启动晚于隐藏快照会误显示、以及 `SettingsPatch.tutorialStep` 可造成指令不同步；已改为启动补拉并序号消费权威快照，且移除该外部设置字段并补回归。README 与架构协议说明同步为 v2、无旧事件回退。
- Windows：按用户明确指示，本轮未执行 M2 原生 Windows 10/11 手工验收；M2.6 继续保持未完成。

## M2 生活在 Windows 里（自动验证完成；Windows 原生验收待执行，2026-08-04）

- [x] M2.1：以 fake `EnvironmentPort` / `WindowPort` 建立环境快照、纯策略与薄 Windows 适配层。
- [x] M2.2：完成多显示器、负坐标、当前显示器约束及每屏 DPI 逻辑/物理换算。
- [x] M2.3：完成前台窗口、窗口顶部落脚、移动跟随、全屏与精确指定应用隐藏。
- [x] M2.4：完成普通窗口上方/仅桌面模式、隐藏恢复和显示器断开安全恢复。
- [x] M2.5：完成版本化环境快照接线、TypeScript 消费、共享协议夹具与安全降级。
- [ ] M2.6：原生 Windows 手工验收（100%/150% 双屏、移动/缩放、全屏、指定应用、模式、拔插、睡眠唤醒）待在 Windows 主机执行；自动回归已通过。

### M2 执行约束

- Rust 独占环境采集、显示器/落脚点/可见性决策与窗口布局；Canvas 仅播放 Rust 计划、绘制和上报输入事实。
- 默认 `AboveNormalWindows`、空隐藏规则；M2 使用仅内存 Rust 开发命令切换策略，不新增 M4 设置 UI 或持久化。
- 当前显示器：拖拽时取宠物窗口主屏；普通窗口上方时取前台窗口物理重叠最大的主屏；其余使用最后有效宠物屏，失效回退主屏。
- 指定应用精确匹配：优先 AUMID，回退规范化完整 exe 路径；禁止标题模糊匹配。

### M2 自动验证与验收记录

- Rust 红绿：`environment::tests::m2_*` 覆盖双屏负坐标/150% DPI、前台顶部、全屏优先级、指定应用、模式和断屏恢复；`model::tests::m2_*` 消费共享夹具与旧协议默认值。
- TypeScript：`pet-model` 与 `PlanPlayer` 覆盖环境快照解析、前端隐藏/恢复、计划替换、旧序号和未知可见性原因安全降级。
- 共享夹具：`tests/fixtures/protocol/m2-dual-monitor-150.json` 由 Rust/TS 共用；其余环境矩阵由纯 Rust fake 快照覆盖。
- 已验证：`npm run check`（6 文件、24 用例）与 `CARGO_TARGET_DIR=/tmp/yunwei-m2-final-target cargo test --manifest-path src-tauri/Cargo.toml`（20 用例）通过。
- Windows 原生验收：当前 Linux/WSL 无法证明 Win32 窗口行为；待在 Windows 10/11 实机按 M2.6 清单执行并补充系统版本、布局、缩放、前台应用与证据。

## M1 → M2 前置修复（2026-08-04）

- [x] P1：移除运行时旧 `BehaviorEngine` / `pet://state` / `move_pet` 权威回退，初始化失败仅安全失败。
- [x] P2：拖拽开始生成递增 sequence、planId 的 `DragVisual` 权威计划；结束由 Rust 生成落地计划。
- [x] P3：完整化 Rust/TypeScript `RuntimeSnapshot`、输入与动画观察协议，并以实时 `position_at(nowMs)` 纠偏。
- [x] P4：补齐启动、行走/跳跃纠偏、拖拽开始/结束、非法 facing/旧序号/未知版本共享夹具与消费者测试。
- [x] P5：完成局部回归、完整 `npm run check` / Cargo 回归和 M2 前置复核。

### M1 前置修复 TDD 证据

- P2 红：`cargo test --manifest-path src-tauri/Cargo.toml behavior::tests::drag_start_replaces_the_active_plan_with_a_new_drag_visual_plan` 因 `begin_drag` 无计划返回值及缺少 `MotionKind::Drag` 编译失败；绿：同命令通过。
- P3 红：`npm test -- src/pet-model.test.ts` 因缺少 `parseRuntimeSnapshot` 失败；绿：严格快照、非法 facing 拒绝通过。
- 局部绿：`npm test -- src/pet-model.test.ts src/plan-player.test.ts`（8 用例）与隔离 Cargo planner/快照测试通过。
- 完整绿：`npm run check`（6 文件、23 用例）通过；`cargo test --manifest-path src-tauri/Cargo.toml` 的既有 target 仍被 `/home/adduser/desktop` 旧绝对路径缓存阻断；隔离 `CARGO_TARGET_DIR=/tmp/yunwei-m1-prereq-final-target` 的同一命令 14 个 Rust 测试通过；`git diff --check` 通过。

### M1 前置修复 Review

- 已删除运行时旧行为/位置回退；`RuntimeData` 持有非可选 planner，拖拽与落地均由 planner 生成计划。未新增任何 M2 Windows 环境能力。

## M1 自然地活着（2026-08-04）

- [ ] M1.1 领域模型：版本化行为、坐标、落脚点与运动计划
- [ ] M1.2–M1.3 行为规划与权威位置：可注入时钟/RNG、冷却、跳跃和落脚
- [ ] M1.4 运动协议：共用夹具、Rust 生产者、TypeScript 解析与非法消息处理
- [ ] M1.5 Canvas 计划播放：PlanPlayer、阶段资源契约与连续插值
- [ ] M1.6 拖拽控制权：前端只报告事实，Rust 归还到权威落脚点
- [ ] M1.7 资源契约与 Windows 验收记录

### M1 TDD 证据

- M1.1 红：`cargo test --manifest-path src-tauri/Cargo.toml model::tests::m1_motion_plan_requires_a_contiguous_phase_schedule` 因缺少 MotionPlan/WorldPoint/阶段类型编译失败；绿：同一模型测试通过。
- M1.2 红：`cargo test --manifest-path src-tauri/Cargo.toml behavior::tests::m1_planner_prevents_consecutive_jumps_and_applies_jump_cooldown` 因缺少 planner/RNG/Footing 类型失败；绿：修正跳跃冷却后通过。
- M1.5 红：`npm test -- src/plan-player.test.ts` 因缺少 PlanPlayer 模块失败；绿：计划插值、旧序号丢弃与共用夹具消费通过。
- M1.7 红：`npm run assets:check` 发现 jumpDescend 帧不属于既有 tumble 动画；绿：修正为既有帧后通过。
- 完整回归：`npm run check`（6 文件/21 用例）与隔离 `CARGO_TARGET_DIR` 的 Rust `--all-targets`（16 用例）通过；`git diff --check` 通过。

### M1 Review

- 自动验证完成；Windows 手工验收未执行，当前 WSL/Linux 环境不能替代。

## 里程碑开发文档（2026-08-04）

- [x] 核对当前实现与目标架构的差距
- [x] 创建产品、架构、Codex 规则和测试策略文档
- [x] 创建 M1-M4 里程碑执行文档
- [x] 检查每份里程碑文档覆盖 19 项必需内容并复核目录/链接

### 文档边界

- 本轮只允许修改 `docs/` 与本任务记录；不改 Rust/TypeScript 业务代码、依赖、素材或产品规则。
- 技术栈固定为 Tauri 2、Rust 2021、TypeScript 5、Vite 6、Canvas 2D、`tauri-plugin-autostart`、`tauri-plugin-single-instance`。
- M1-M4 是完整执行单位；每个模块遵守 TDD，Windows 特性采用薄适配层、可测试核心和手工验收组合。

### Review

- 已创建 `docs/PRODUCT_SPEC.md`、`docs/ARCHITECTURE.md`、`docs/CODEX_RULES.md`、`docs/TEST_STRATEGY.md` 和四份 `docs/milestones/M*.md`。
- 每份里程碑文档均已检查为 19 个必需章节；用户列出的 M1-M4 功能关键词全部覆盖。
- 文档路径、当前模块名与现有 Tauri 双窗口/IPC/测试结构已交叉核对；`git diff --check` 通过。未修改业务代码、依赖或素材，也未开始 M1 实现。

## README 技术栈梳理（2026-08-04）

- [x] 盘点前端、Rust/Tauri、资源、测试与 Windows 打包配置
- [x] 根据实际实现重写项目 README
- [x] 校验 README 中的文件路径、脚本命令与技术描述

### 编写约束

- 只描述仓库内已实现或已配置的能力；Windows 真实运行与安装包验收的边界须明确说明。
- README 面向首次接手项目的开发者：先说明项目与架构，再给出环境、开发、测试和发布操作。

### Review

- `npm run check` 通过：Tauri/NSIS 配置、8 个图集、2 个 WAV、TypeScript、5 个 Vitest 文件（18 个用例）和 Vite 生产构建均成功。
- `cargo test --manifest-path src-tauri/Cargo.toml` 的既有 `src-tauri/target` 缓存包含指向 `/home/adduser/desktop` 的过期 Tauri 生成路径，首次验证因此失败；使用全新隔离 target 重跑同一命令后，12 个 Rust 用例全部通过。该问题未改动项目源码或配置。
- 已逐项核对 README 记载的仓库路径、npm 脚本与配置，并通过 `git diff --check`。

- [x] 建立 Tauri 2 + TypeScript 工程与质量检查脚本
- [x] 实现 Rust 状态机、设置存储、显示器定位与全屏判定
- [x] 实现透明宠物窗口、气泡窗口、托盘菜单和开机启动
- [x] 实现 Canvas 渲染、点击、拖动、右键和首次引导
- [x] 生成并整理云尾兽正式位图、图标与原创音效
- [x] 补齐 Rust、TypeScript 与资源校验测试
- [x] 生成 Windows NSIS 配置并完成可执行范围内的构建验证
- [x] 检查差异、运行完整测试并记录结果

## Review

### 已交付

- Tauri 2 + Rust + TypeScript/Canvas 桌面应用，包含透明置顶宠物窗口、独立气泡窗口、托盘菜单、单实例和本地设置持久化。
- 八种行为状态：发呆、散步、奔跑、坐下、睡觉、伸懒腰、摔跟头和拖动；支持点击反馈、跨屏拖放、DPI 缩放、任务栏工作区贴底及前台全屏自动隐藏。
- 默认关闭音效和开机启动；提供显示/隐藏、三档尺寸、音效、开机启动、位置重置和退出菜单。
- 八套透明 PNG 动画图集、Windows 图标、两段原创 PCM WAV 音效，以及可复现的资源处理和校验脚本。
- Windows 10/11 x64 的 NSIS `currentUser` 安装配置，并配置缺少 WebView2 时使用微软 bootstrapper。

### 自动验证结果

- `npm run check`：配置、资源、TypeScript 类型、18 个 Vitest 用例和 Vite 生产构建全部通过。
- `npm run test:coverage`：5 个测试文件、18 个用例通过；行覆盖率 76.03%，分支覆盖率 77.63%。
- `cargo test --manifest-path src-tauri/Cargo.toml --all-targets`：12 个 Rust 用例通过。
- Linux 原生目标：`cargo fmt --check` 和 `cargo clippy --all-targets -- -D warnings` 通过。
- Windows `x86_64-pc-windows-gnu`：`cargo check` 和严格 `clippy` 通过。
- Windows `x86_64-pc-windows-msvc`：`cargo check` 和严格 `clippy` 通过；WSL 主机使用 LLVM 资源编译器完成静态检查。
- 八套最终图集均为 `1024x256 RGBA`，资源校验通过，透明区域与绿幕残留检查通过；两段音效均为 48 kHz、16-bit、单声道 PCM。
- 源文件尾随空白检查通过；`dist`、`node_modules`、Tauri `target/gen` 和临时审图文件均已忽略。

### 环境限制与 Windows 验收

- 当前环境为 WSL2。Tauri Linux 可执行文件能够完成编译并进入启动阶段，但 WSLg 的 `tao` 事件循环在本机图形设备权限/后端组合下崩溃；软件渲染重试结果相同，未修改 Windows 实现来规避该环境问题。
- WSL 无法生成和验证正式 MSVC/NSIS `setup.exe`，也不能证明 WebView2 透明窗口、托盘、Windows DPI、全屏检测等真实交互有效。
- 发布前必须按 `README.md` 在原生 Windows 10/11 x64 构建安装包，并完成安装/卸载、100%/150% 双屏、显示器拔插、睡眠唤醒、全屏隐藏恢复和两小时稳定运行验收。

## 宠物固定落点与低打扰表现修复（2026-08-11）

- [x] R1：红测固定 home、拖放取消、局部活动轨道与 v3 安全位置迁移。
- [x] R2：实现 Rust 固定落点、拖拽命中保持与分钟级无跳跃行为计划。
- [x] R3：实现 Rust 气泡四向避让和独立窗口安全定位。
- [x] R4：实现前端静止 idle、拖拽失去捕获取消与完整 v3 设置快照消费。
- [ ] R5：原生 Windows 拖拽、气泡、DPI、显示器与打包手工验收（当前 WSL 环境无法替代）。

### TDD / 回归证据

- 红：`fixed_home_keeps_the_dragged_height_and_limits_roaming_to_one_pet_width` 初始因 `SafePosition` 缺少纵坐标编译失败；实现 v3 `normalizedY`、固定 home 与一宠物宽水平轨道后通过。
- 红：`bubble_at_the_top_of_a_monitor_moves_below_the_pet_without_overlap` 初始因缺少 `resolve_bubble_placement` 编译失败；实现 Rust 四向候选与工作区夹取后通过。
- 红：静止 idle 的清单断言先加入；随后把正式和兜底清单改为单帧 1fps，并同步资源校验规则。
- 已通过：`cargo fmt --check --manifest-path src-tauri/Cargo.toml`、隔离 target 的 `cargo test --manifest-path src-tauri/Cargo.toml`（77 项）、`tsc --noEmit -p tsconfig.json`、`git diff --check`、`npm run config:check` 与 `npm run assets:check`。
- 已通过：隔离 target 的 `cargo check --target x86_64-pc-windows-gnu --manifest-path src-tauri/Cargo.toml`。
- 受环境限制：`npm run check` 在 Vitest 启动前被现有缺失的 `@rollup/rollup-linux-x64-gnu` optional dependency 阻断；未按约束安装/升级依赖。交叉编译不能替代原生 Windows 手工交互验收。
