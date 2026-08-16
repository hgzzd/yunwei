# 云尾兽目标架构

## 架构总则

系统坚持一个方向的数据流：**Windows 环境和用户输入 → Rust 决策/权威状态 → 明确协议 → TypeScript/Canvas 呈现**。前端可以报告事实（指针、资源就绪、动画完成），不能把事实升级成高层行为决定。

```text
Windows API / Tauri 窗口信息 / 用户输入
                    │
                    ▼
┌──────────────── Rust 2021 ────────────────┐
│ EnvironmentPort  PositionAuthority          │
│ BehaviorPlanner  LandingResolver             │
│ InteractionPolicy SettingsStore               │
│                                                │
│ command: 前端报告输入或请求设置                │
│ event: 发送权威快照、运动计划、气泡命令        │
└───────────────┬──────────────────────────────┘
                │ Tauri IPC（版本化 JSON 载荷）
     ┌──────────┴──────────┐
     ▼                     ▼
pet 窗口                 bubble 窗口
TypeScript + Canvas      TypeScript + DOM/CSS
动画与微动作             文本、位置、显示时长
```

## 运行时边界

### Rust（权威层）

- `BehaviorPlanner`：选择高层动作、运动计划、冷却和中断，不暴露给前端自由切换。
- `PositionAuthority`：保存逻辑坐标、所在显示器、落脚点、窗口矩形和恢复策略。
- `EnvironmentPort`：薄 Windows 适配层，读取显示器、DPI、前台窗口、全屏、窗口矩形与应用标识；纯规则不放入 Win32 FFI。
- `InteractionPolicy`：把前端上报的单击、悬停、抚摸、拖拽等事实转换为可接受的交互结果。
- `SettingsStore`：版本化设置、归一化、原子写入、迁移和安全回退。
- Tauri：管理两个窗口、托盘、自动启动、单实例、IPC 和打包。

### TypeScript + Canvas（表现层）

- `InputSampler`：归一化 Pointer Event，识别前端可观测的手势事实并发送给 Rust。
- `PresentationPlayerV3`：从一个严格、有序的完整 `RuntimeSnapshotV3` 同步可见性、运动和原地动作；只用 Rust 下发的相对已过时长/剩余时长与本地接收时间播放，不能生成目标坐标或替代动作。
- `SpriteRenderer`：图集加载、帧选择、DPI Canvas 和资源失败降级。
- `BubblePresenter`：只显示 Rust 指令指定的类别/文本/时长/锚点；不自选语料。
- `tauri-bridge.ts`：唯一 IPC 边界，负责协议版本和载荷校验。

## 两层状态机

| 层 | 所在端 | 示例 | 约束 |
| --- | --- | --- | --- |
| 高层行为状态机 | Rust | Idle、Walk、Jump、Land、Dragged、Hidden | 决定意图、允许迁移、计划、冷却和中断 |
| 表现状态机 | TypeScript/Canvas | 起步、腾空上行、顶点、下落、落地缓冲、眨眼、尾巴摆动 | 只能在 Rust 下达行为范围内播放；动画结束可回报事实 |

`RuntimeCore`、`BehaviorPlanner`、`PointerSession`、`PetSettings`、`SettingsStore`、`platform.rs`、`PresentationPlayerV3`、`runtime.ts` 和 `SpriteRenderer` 是当前仓库的基础。后续实施应在这些清晰边界附近拆分模块，不把新的规划继续堆进 `src-tauri/src/lib.rs`。

## 目标协议

所有跨端载荷均使用 `camelCase`、显式 `protocolVersion`、稳定 ID 和单调 `sequence`。跨进程不比较 Rust monotonic、`performance.now()`、`Date.now()` 或 UNIX 时间；Rust 只发送相对已过时长、剩余时长和关联 ID。未知版本、未知字段、非法组合、跨会话 epoch 或过期序号必须安全忽略并记录脱敏诊断。

```ts
type NativeToWeb =
  | RuntimeSnapshotV3
  | PointerSessionAckV3
  | PointerSessionEndedV3
  | BubbleEpochMessageV3
  | BubblePresentationAcceptedV3;

type WebToNative =
  | PointerSessionOpenV3
  | InputObservationV3
  | PointerSessionCloseV3
  | InPlaceActionObservationV3
  | BubbleRendererReadyV3
  | BubbleEpochMessageV3;
```

运行时协议采用破坏性 v3 切换：生产者、消费者和共享夹具同步升级，运行时不保留 v2、`pet://state`、`pet://bubble`、`move_pet` 或无 Pointer Session 的拖拽回退路径。设置持久化独立采用 schema v4；设置页只请求 patch 并呈现 Rust 返回的完整快照。

## 坐标与窗口模型

- 逻辑世界坐标：Rust 定义，以显示器工作区和逻辑像素表达；保存时使用显示器稳定标识及归一化水平位置。
- 物理窗口坐标：仅在 `EnvironmentPort`/窗口适配器中进行 DPI 换算并调用 Tauri/Win32。
- 落脚点：Rust 给出的可站立矩形顶边和允许横向区间；Canvas 不从截图、DOM 或鼠标位置推断落点。
- 宠物与气泡分别拥有窗口矩形；气泡位置由 Rust 锚定宠物或环境上下文，前端只布局窗口内部内容。

## Windows 适配原则

Windows API 必须藏在窄 trait 后，例如 `EnvironmentPort`、`WindowPort`、`ForegroundWindowPort`。领域模型和策略接收值对象/快照，因此可以在 Rust 单测中以 fake/mock 覆盖。原生调用只做读取、转换和错误映射，不承载策略分支。

## 现有代码与目标差距

当前 Rust `RuntimeCore`/`BehaviorPlanner` 独占行为、位置、落脚点、Pointer Session、窗口运动和版本化表现计划，环境策略负责显示器、DPI、前台窗口与可见性；`LivenessScheduler` 和 `SpeechEngine` 从这些权威状态派生动作与表达机会，统一决定互动应答、语料、冷却、去重和低频 ambient 气泡。TypeScript 只采样输入事实、播放完整 v3 快照并呈现 Rust 指令。设置页、托盘、结构化诊断和生命周期能力已通过 Rust 权威端口接入；原生 Windows 候选与稳定性仍需单独验收。
