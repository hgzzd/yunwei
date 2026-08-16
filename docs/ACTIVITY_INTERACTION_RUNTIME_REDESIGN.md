# 拖拽、活动与说话运行时重构

状态：设计已确认，尚未实施（2026-08-12）

## 1. 目标

本设计只修复宠物拖拽、局部活动、原地生命迹象和文字表达。目标不是增加玩法，而是让宠物稳定住在用户选择的位置附近、能够可靠拖动、克制活动并实际显示 Rust 决定的气泡。

完成后的可观察结果：

- 智能命中模式下可以可靠点击、抚摸和跨显示器拖拽；完全穿透模式明确不接收互动。
- 固定位置是固定家园锚点，不是把宠物锁死；宠物只在锚点左右各一个自身宽度内活动。
- 每次进入可见会话后 10 秒内出现一次克制的原地生命迹象，不恢复旧 idle 抽动循环。
- 自主走动会连续移动原生 `pet` 小窗口，不只播放走路帧或在终点跳变。
- 教程不再永久关闭人格表达；有效互动的获准短句在 500ms 内实际呈现。
- 独立 `bubble` 窗口确认单条气泡已经绘制后，才开始可见时长并提交冷却与去重。
- 窗口运动、磁盘保存和诊断写入互不阻塞；空闲时不存在全局 33ms 忙轮询或永久 Canvas 动画循环。

## 2. 现状结论

当前问题不是 Tauri 2、Canvas 2D 或双小窗口方案天然过重，而是权威计划没有完整执行、异步状态机之间缺少共同会话，以及窗口与 I/O 副作用仍可能互相阻塞。

| 现象 | 根因 | 当前证据 |
| --- | --- | --- |
| 宠物长时间不活动或只在终点跳变 | Rust 只在计划切换时应用位置；TypeScript 算出计划中间位置却只消费阶段和朝向 | `src-tauri/src/lib.rs:1693-1722`、`src-tauri/src/behavior.rs:118-129`、`src/plan-player.ts:38-49`、`src/runtime.ts:96-118` |
| 几分钟内看起来完全静止 | 平静、默认、活泼首次活动分别为 20–35、8–15、3–7 分钟，后续分别为 25–45、12–25、5–12 分钟；一次走动只有 0.7–1.4 秒 | `src-tauri/src/behavior.rs:35-57` |
| 旧版本每秒重复怪动作，当前版本完全静止 | 旧 idle 把一次性姿态永久循环；现测试又把 idle 固定为单帧，缺少独立微动作调度 | `src/sprite-manifest.test.ts:21-25`、`public/assets/sprites/manifest.json` |
| 按下后拖不动或立即中断 | Pointer Capture、6px 手势、智能穿透和 Rust 拖拽没有共同会话；陈旧命中命令可在 `begin_drag` 后重新开启穿透 | `src/runtime.ts:176-191`、`src-tauri/src/lib.rs:966-1033`、`src-tauri/src/lib.rs:1685-1718` |
| 快速拖拽卡顿或释放后仍追赶 | 每帧移动事实进入 FIFO；每条消息都会查询窗口、光标、显示器并移动窗口 | `src/runtime.ts:127-147`、`src-tauri/src/lib.rs:997-1033` |
| 教程卡住后宠物永久不说话 | `tutorial_visible` 直接拒绝所有 SpeechStimulus，教程推进又依赖当前失效的拖拽 | `src-tauri/src/speech.rs:41-69`、`src-tauri/src/lib.rs:1076-1087` |
| Rust 认为说过但用户没有看到 | `bubble` 缺少窗口级和单条指令级呈现确认；监听失败可被桥接吞掉 | 当前 bubble 接线及 `src-tauri/src/speech.rs` 的 active/cooldown 提交路径 |
| 拖拽、活动和说话可能一起卡住 | 同一运行时状态覆盖行为、拖拽、语音、设置、环境和气泡；部分窗口、事件或持久化调用发生在状态转换附近 | `src-tauri/src/lib.rs` 的 `RuntimeData`、`react_to_speech`、`end_drag` 和环境更新路径 |

## 3. 固定边界

- Rust 独占行为、位置、落脚点、环境可见性、动作调度、台词选择、冷却、去重、气泡内容和窗口命令。
- TypeScript 只捕获 Pointer Event、上报事实、严格解析 v3 指令、播放专用帧并回报完成或呈现事实。
- `pet` 与 `bubble` 继续是两个独立、小型、透明窗口；不得增加全屏透明覆盖层。
- 完全穿透不提供隐形拖拽区域；用户从托盘或设置页切回智能命中。
- 不安装或升级依赖，不引入联网、LLM、聊天输入、声音新玩法或未确认产品能力。
- 本设计不借前端位置插值、前端随机计时器或默认台词修补 Rust 权威链路。

## 4. 产品行为契约

### 4.1 位置与活动

| 设置/状态 | 行为 |
| --- | --- |
| 固定显示器活动 | 用户成功拖放提交持久化家园锚点；自动活动域为锚点左右各一个宠物宽，纵向不变且不跨屏 |
| 跟随落脚点 | M2 当前落脚点是临时活动中心；拖拽只形成本次偏移，不覆盖已保存家园；环境变化后重建活动域 |
| 拖拽释放 | 可以跨显示器；目标按该屏 DPI 和工作区收敛，整个宠物必须可见 |
| 重启、显示器恢复、重置 | 固定模式回到家园锚点；跟随模式回到当前 M2 落脚点；活动位置不持久化 |
| 自主走动 | 只横向短距离走动，不自主跳跃，不擅自从屏幕上方跑到下方 |

| 节奏 | 首次走动 | 后续走动 |
| --- | --- | --- |
| 平静 | 90–180 秒 | 每 5–10 分钟 |
| 默认 | 30–90 秒 | 每 2–5 分钟 |
| 活泼 | 15–45 秒 | 每 1–3 分钟 |

### 4.2 原地动作与互动动作

- 每次启动或从环境隐藏恢复进入新的可见会话后，10 秒内必须出现一次不改变锚点的生命迹象；隐藏期不积压。
- 平静、默认、活泼的普通微动作间隔分别为 45–90 秒、25–60 秒、15–40 秒。
- 轻微呼吸、眨眼、耳朵和尾巴动作使用专用帧；自主走动与原地动作不能同时播放。
- 伸懒腰、坐下和短暂睡觉合计每 20–40 分钟最多一次，可被互动、表达或环境隐藏立即中断。
- 单击使用眨眼或轻微歪头，连续点击使用短暂收耳或不耐烦表情，悬停使用耳朵或尾巴轻动，抚摸使用闭眼放松，拖拽使用专用被提起姿态。
- 动作反馈与文字冷却解耦；文字被拒绝时仍必须有对应动作反馈。
- 资源缺失或校验失败时跳过该动作并保持静态待机，禁止整图缩放、整图位移和旧 idle 永久循环。

### 4.3 说话与教程

- 单击、连续点击、抚摸和成功拖拽结束可以申请互动表达；悬停和拖拽开始只有动作。
- 环境允许、教程气泡未占用且不在冷却时，互动表达应在输入后 500ms 内实际呈现；随后 12 秒全局冷却只抑制文字。
- 教程只有显示优先级，不是 SpeechEngine 的全局门禁；被教程遮住的人格表达当次丢弃，不排队。
- 每条教程气泡最多显示 6 秒，消失不自动推进教程步骤；教程步骤可长期等待但不能造成永久沉默。
- 默认主动表达在当前教程气泡释放后 2–4 分钟出现首句，之后每 8–15 分钟最多一句；少说为每 16–30 分钟最多一句；安静不产生主动表达但保留互动表达。
- 气泡可见时宠物暂停自主走动和伸懒腰、坐下、睡觉等完整动作，但允许眨眼、轻呼吸、耳朵或尾巴等轻微原地动作；进入真正拖拽后撤销气泡，释放成功后产生新的表达机会。

### 4.4 冲突优先级

```text
环境隐藏
  > 拖拽
  > 待判定指针会话
  > 互动动作
  > 文字停驻
  > 自主走动 / 原地动作
```

被打断的动作、走动或表达不续播；回到待机后根据当前时间和状态重新调度。指针刚按下但尚未进入拖拽时暂停自主活动，同时保留当前气泡。

### 4.5 气泡落位

- Rust 以宠物窗口为锚点，按上、下、右、左选择第一个完整位于当前显示器安全工作区的位置。
- 气泡与宠物至少间隔 8 个逻辑像素，不能遮住宠物，也不能通过移动宠物为气泡让位。
- 气泡窗口不可聚焦、不可接收鼠标，且只在真正呈现内容时显示。

## 5. 目标运行时架构

```mermaid
flowchart LR
  F[Pointer / 环境 / 时钟事实] --> C[RuntimeCore 纯状态转换]
  C --> M[窗口运动 latest-wins 通道]
  C --> P[持久化事务串行通道]
  C --> D[有界非阻塞诊断通道]
  C --> E[版本化呈现指令]
  M --> R[带 ID 的结果事件]
  P --> R
  D --> R
  E --> T[TypeScript 严格播放器]
  T --> A[完成 / 取消 / 呈现事实]
  A --> C
  R --> C
```

### 5.1 RuntimeCore

领域转换采用等价于下式的边界：

```text
transition(RuntimeState, RuntimeEvent, now) -> (RuntimeState, RuntimeEffect[])
```

状态锁只保护纯转换。窗口查询与命令、Tauri emit、设置文件、autostart、日志和资源 I/O 全部在锁外执行；外部执行结果必须以带相关 ID 的事件返回 RuntimeCore，不能静默丢弃。

### 5.2 三类效果通道

1. 窗口运动通道：活动计划最多 30Hz；拖拽由 Rust 原生采样器产生最新目标，未执行旧目标可以覆盖；同一时刻只允许一个原生窗口位置命令在途。
2. 持久化事务通道：设置与家园锚点严格串行，禁止合并跨请求事务。
3. 诊断通道：容量有界、写入失败可丢弃低优先级记录，不阻塞状态、窗口或持久化。

通道之间不共享一个 FIFO。跨通道步骤由 RuntimeCore 等待明确结果后再发下一效果，失败走显式补偿路径。

### 5.3 窗口运动执行器

- `MotionPlan` 仍由 Rust 创建，执行器按 Rust 时钟对计划采样并应用原生 `pet` 窗口位置。
- 只有 `WindowPositionApplied { operationId, sequence, appliedPosition }` 成功结果可以推进权威的已应用窗口位置；普通活动同时推进活动位置，拖拽释放事务则先记录为 provisional，不能提前提交家园锚点。
- TypeScript `PlanPlayer` 只用同一计划选择视觉阶段、帧和朝向，不承担任何原生位置执行。
- 拖拽期间执行器采样 Windows 原生全局光标和主键状态，以最新位置移动窗口；前端坐标只用于确认前的手势阈值，不是拖拽位置真相。
- 气泡可见时没有自主窗口运动，因此不需要在移动中追随气泡。

### 5.4 Pointer Session 与智能命中

1. 主指针按下时，TypeScript 立即生成 session ID、取得 Pointer Capture 并发送 `PointerSessionOpen`。
2. Rust 在命令入口先递增命中代次，再于 250ms 内确认会话；系统拖拽阈值来自已缓存的 Windows 能力并按当前 DPI 换算，避免确认被同步窗口调用阻塞。
3. 确认前，TypeScript 只保留最新移动和一次终止事实；不把移动帧放入 FIFO。超时或拒绝时释放捕获并取消本次互动。
4. 会话存续时智能命中固定为可交互；命中效果在真正调用 `set_ignore_cursor_events` 前，以无锁原子代次再次校验，并读取原生主键状态。只要主键已按下就不得启用穿透，因此即使 PointerSession Open 尚在 IPC 中，已生成的旧穿透效果也不能切断本次按压。
5. TypeScript 仅以会话内 CSS 逻辑坐标差与 Rust 返回的逻辑阈值识别点击或发送一次 `DragStarted`；Rust 接受后改用原生光标和主键状态驱动窗口，TypeScript 不再发送 `DragMoved` 坐标。
6. 拖拽中的 `lostpointercapture` 只记录诊断，不直接取消。Rust 检测主键释放后正常结束；主键状态连续 500ms 不可读、环境隐藏或会话 watchdog 到期才明确取消并恢复安全位置。进入拖拽前丢失捕获则取消待判定会话。
7. 不同 pointer、旧序号、会话外 close 或 cancel 均安全拒绝；TypeScript 的 pointer-up 只是快速结束提示，Rust 原生主键释放仍是拖拽结束权威。
8. 完全穿透模式不建立 Pointer Session。

### 5.5 家园锚点事务与两种位置模式

`HomeAnchor` 的坐标参考点是宠物精灵的底部中心，以目标显示器工作区逻辑坐标保存；窗口左上角只是由精灵锚点、尺寸和 DPI 推导出的执行坐标。固定模式拖拽释放建立 `DropTransaction`，明确区分 `provisionalAppliedPosition`、已提交 `HomeAnchor` 和旧锚点：

1. 根据目标显示器、DPI、精灵底部中心和安全工作区计算候选锚点。
2. 原生窗口落位并收到成功结果，记录 provisional，但不修改 committed home。
3. 原子替换 settings schema v4 文件；这是唯一持久化提交点。
4. 提交内存中的家园锚点、清除 provisional、重建活动域并发布完整快照。

步骤 3 前失败或崩溃时旧设置仍是真相，保存失败还要补偿移动回旧锚点；补偿失败时立即隐藏宠物、保留旧 committed home 并进入可重试恢复状态，不发布虚假可见位置。步骤 3 后崩溃时重启使用新锚点。settings v3 的窗口左上角归一化位置在显示器信息可用后一次性迁移为 v4 底部中心锚点，并覆盖三档尺寸与 DPI 回归。

settings v4 的安全位置至少明确保存 `monitorId`、`normalizedAnchorX`、`normalizedAnchorY`、`reference: spriteBottomCenter`、footing preference 和最后有效时间；旧 `normalizedX/Y` 只在迁移输入中读取，不作为 v4 运行时真相。

跟随落脚点模式不持久化家园。其 `FollowOffset` 是相对当前 footing 参考点的同屏逻辑向量；环境/footing epoch 改变时清零。跨屏拖放会在目标显示器建立临时桌面 footing 与偏移，直到下一次 M2 环境变化重新选择落脚点。

### 5.6 活动调度器

- Rust 使用可注入单调时钟和 RNG 分别维护走动、普通微动作、完整动作和主动表达的下一机会；系统睡眠恢复或检测到异常时间跳变时递增调度 epoch、丢弃旧截止时间并按新可见会话重新安排，不集中补发过期机会。
- 每次启动或隐藏恢复递增 `visibleSessionEpoch`，清除隐藏前机会并先调度 10 秒生命迹象；旧 epoch 的动作完成、时钟截止和气泡事件不能影响新会话。
- 调度器依据统一表现优先级产生 `MotionPlan` 或 `InPlaceActionDirective`，不会让二者并发。
- `InPlaceActionDirective` 独立于位置运动，携带 ID、序号、动作种类、来源、播放方式和最长时长。
- TypeScript 完成或取消后上报严格关联事实；旧动作完成事件不能结束新动作。
- 至少一个通过资源校验的轻微原地动作是候选发布门槛。运行时其他候选为空时保持静态待机并安排下一次机会，不回退到前端随机动画；连最低资源也失效时安全静止并记录 liveness 降级，但该构建不能通过完成门槛。

### 5.7 语音策略与气泡交付

语音机会依次经历：

```text
Opportunity
  -> PolicyRejected
  -> DeliveryPending
  -> Presented
  -> Closed
```

- `PolicyRejected` 不创建气泡；原因是环境抑制、气泡占用、全局/分类冷却、去重或空候选之一。
- `DeliveryPending` 已由 Rust 选择文本，但尚不提交冷却、去重或可见时长。
- 每个 bubble 窗口最多只有一个交付状态：`Vacant -> Pending -> Prepared -> WindowShown -> Presented -> Closed`。教程、互动人格和 ambient 分别标明来源与优先级；教程事件不写入人格冷却或语料历史。
- bubble 先完成窗口级 epoch/sequence ready；Rust 随后下发 prepare 指令让隐藏窗口渲染内容，收到 `BubblePrepared` 后在锁外定位并执行原生 `show()`。只有 show 成功，Rust 才发送 commit；TypeScript 在 commit 后的可见首帧回报 `BubblePresented`。
- Rust 接受严格匹配的 Presented 后才记录人格冷却与历史、计算 `closeAtMs`，并以 `BubblePresentationAccepted` 或完整快照确认。TypeScript 不在 Presented 被接受前启动关闭 timer；Rust 自身仍以 closeAt 为关闭权威。
- 互动 SLA 从互动事实成为有效的时刻计算：单击为 pointer-up，连击或抚摸为识别阈值到达，拖拽为成功结束；从该事实到 Presented 接受不得超过 500ms，Pointer Session 的 250ms 确认预算包含在内。Rust 从收到有效事实起设置权威交付预算；TypeScript 仅用同一浏览器单调时钟测量“本地事实 → Accepted”端到端延迟供测试和脱敏诊断，不参与是否说话的决策。
- Pending 算作占用且不排队：教程可替换人格，互动可替换 ambient；同级或更低优先级机会在交付结束前舍弃。连续互动仍播放动作，但不重复选择台词或制造交付风暴。
- 任何 prepare、position、show、commit 或 Presented 阶段超时或失败都必须隐藏窗口、回到 Vacant，并释放气泡占用；教程失败也不能阻止后续互动或 ambient。教程显示机会 closed/failed 后开始首个 ambient 计时；没有教程机会时从新可见会话开始。
- 本地 timer 只能针对当前已接受 ID 报告 elapsed，不能自行关闭或替换气泡；旧 ID、旧 epoch、旧序号、超期 Presented 和旧 elapsed 均拒绝。
- 重连只恢复当前 bubble 运行状态：Pending/Prepared 可以在交付期限内重试，Presented 使用权威 closeAt 计算剩余时间；不回放历史。

### 5.8 空闲资源模型

- RuntimeCore 等待事件或最近的调度截止时间，不使用固定 33ms 全局循环。
- 运动通道只在存在活动计划或拖拽时以最高 30Hz 唤醒。
- Canvas 静态待机只绘制一次；仅在运动或动作指令存续时运行 `requestAnimationFrame`。
- 局部 alpha 命中区域只在资源、尺寸或动画帧实际改变时更新；静态待机不每 250ms 重扫 Canvas。
- M2 环境检查和智能命中采样使用独立、可测的节奏，不得持有 RuntimeCore 锁，也不得扫描全屏。

## 6. 运行时协议 v3

v3 是 Rust、TypeScript 和共享夹具同步切换；生产运行时不保留 v2 行为或位置回退。设置文件的 `schemaVersion` 与运行时 `protocolVersion` 是两个独立概念：运行时协议升到 v3；因为家园参考点从窗口左上角明确为精灵底部中心，settings 单独升到 schema v4 并迁移旧坐标。

跨进程不比较 Rust monotonic、`performance.now()`、`Date.now()` 或 UNIX epoch。所有行为、冷却、交付和关闭截止时间只由 Rust 可注入单调时钟决定；协议传相对时长、剩余时长和序号。客户端时间只可作为不参与决策的诊断事实。运动计划下发 `elapsedAtDispatchMs`，TypeScript 从本地接收时刻继续表现；快照用当前 elapsed 纠偏。

核心载荷形状：

```text
PointerSessionOpen {
  protocolVersion: 3, sequence, sessionId, pointerId, clientOccurredAtMs
}

PointerSessionAck {
  protocolVersion: 3, sequence, sessionId, accepted,
  sessionEpoch?, dragThresholdXLogical?, dragThresholdYLogical?, outcome
}

InputObservation {
  protocolVersion: 3, sequence,
  kind, sessionId?, pointerId?, sessionSequence?, metrics?
}

PointerSessionClose {
  protocolVersion: 3, sequence, sessionId, pointerId, reason
}

MotionPlan {
  protocolVersion: 3, sequence, id, kind, durationMs,
  elapsedAtDispatchMs, from, to, arc?, facing, phaseSchedule
}

InPlaceActionDirective {
  protocolVersion: 3, sequence, id,
  visibleSessionEpoch, action, source, playback, maxDurationMs
}

InPlaceActionObservation {
  protocolVersion: 3, sequence, directiveId, result
}

BubbleDirective {
  protocolVersion: 3, sequence, id, visibleSessionEpoch,
  source, priority,
  category, text, anchor, deliveryTimeoutMs, durationMs, replacement
}

BubbleRendererReady {
  protocolVersion: 3, sequence, rendererEpoch, windowKind
}

BubbleRendererReadyAck {
  protocolVersion: 3, sequence, rendererEpoch, accepted, outcome
}

BubblePrepared {
  protocolVersion: 3, sequence, id, rendererEpoch
}

BubbleCommit {
  protocolVersion: 3, sequence, id, rendererEpoch
}

BubblePresented {
  protocolVersion: 3, sequence, id, rendererEpoch
}

BubblePresentationAccepted {
  protocolVersion: 3, sequence, id, rendererEpoch, durationMs
}

BubbleElapsed {
  protocolVersion: 3, sequence, id
}

RuntimeSnapshot {
  protocolVersion: 3, sequence, visibleSessionEpoch,
  visibility, behavior, appliedPosition, footing, homeAnchor?,
  provisionalDrop?, activeMotionPlan?, activeInPlaceAction?,
  bubbleRuntimeState, pointerPresentation?
}

BubbleRuntimeState {
  stage, directive?, rendererEpoch?,
  deliveryRemainingMs?, visibleRemainingMs?
}
```

所有载荷执行严格对象键、枚举、有限数值、ID、版本和单调序号校验。未知版本、旧序号、跨会话消息、旧动作完成、旧气泡呈现或关闭以及非法时长均安全忽略，并可通过完整 v3 快照恢复播放器。

`WindowPositionApplied/Failed`、`RuntimeEffectResult`、命中代次 CAS、原生主键状态和 `DropTransaction` 是 Rust 内部事件，不经 TypeScript JSON 协议；共享夹具覆盖它们产生或消费的 v3 外部快照与指令，Rust fake port 单元测试覆盖内部效果结果。

## 7. 资源契约

资源清单需要独立声明 `blink`、`breath`、`earFlick`、`tailFlick`、`headTilt`、`earsBack`、`relax`、`held`、`stretch`、`sit` 和 `shortSleep`。每项声明帧序列、锚点、fps、one-shot/held、允许中断和时长边界。

自动资源检查至少证明：

- 文件存在、尺寸和帧索引合法；
- 每个资源显式声明同一底部中心锚点，所有帧尺寸一致且锚点坐标完全相同；
- 轻微动作相邻帧的底部 20% / 中间 50% 接触区 alpha mask IoU 不低于 0.95，非透明质心移动不超过帧宽高的 2%，包围盒面积变化不超过 5%；完整动作只强制锚点一致并人工验收；
- 普通微动作不能永久循环；held 只能由对应拖拽会话结束；
- 缺失动作不会让整个 manifest 退回旧怪异 idle，而是只移除该动作候选。

至少一个合格的 `blink`、`breath`、`earFlick` 或 `tailFlick` 是发布门槛，以兑现 10 秒原地生命迹象。人工视觉验收必须逐项观察专用帧；现有旧 idle 四帧不能直接恢复为永久循环。

## 8. TDD 实施切片

每个切片都执行“红测 → 确认因缺失能力失败 → 最小实现 → 局部绿 → 重构 → 完整回归”。不要一次重写整个 `lib.rs` 后补测试。

### S0：v3 契约与断链红测

- 新建 `tests/fixtures/protocol/activity-interaction-v3.json`，先让 Rust/TypeScript 因缺少 v3 类型失败。
- 写窗口 fake 集成红测：走动计划中点必须产生非端点原生位置命令。
- 写默认新用户红测：教程 step 0/1/2 不能让互动和 ambient 永久静音。
- 写 Pointer Session 红测：穿透效果已生成后主键先按下、Open 尚在 IPC 或已经提交、旧效果最后才执行时均不能启用穿透。
- 写 bubble 红测：没有 native show success + `BubblePresented` accepted 不提交任何冷却或去重。

### S1：纯 RuntimeCore 与效果通道

- 提取纯状态转换和 `RuntimeEffect`/`RuntimeEffectResult`，以 fake port 证明锁内不调用窗口、文件、日志或 emit。
- 建立窗口 latest-wins、持久化串行、诊断有界三通道；红测证明慢日志和慢保存不阻塞 30Hz 窗口运动。
- 保持现有 M1/M2 权威模型，不引入前端回退。

### S2：Pointer Session 纵向切片

- Rust/TS 先红测 open/ack、250ms 超时、确认前最新移动、终止保留、pointer 不匹配、旧序号、取消，以及进入拖拽后不再发送 move 坐标。
- 实现命中效果执行时的原子代次校验；生产桥接不得再用吞错后仍 resolve 成功的 `safeInvoke` 语义提交会话。
- 用 fake 原生光标和 DPI 验证系统阈值、负坐标、100%/150% 跨屏。
- 红测拖拽中 lost capture 后由原生主键释放正常结束，以及主键状态 500ms 不可读时 watchdog 取消。
- 完成同屏和跨屏拖拽最小纵向绿，再移除旧无 session 的 start/move/end 和逐帧 DragMoved 入口。

### S3：窗口运动执行器与位置事务

- 红测计划起点、中点、终点、取消、窗口失败和 Rust 原生拖拽目标合并。
- 实现 Rust 最高 30Hz 执行与成功结果回传；TypeScript 位置样本不得调用窗口 API。
- 红测固定与跟随两种模式、FollowOffset 清除、屏外收敛、显示器丢失、跨屏 DPI、provisional drop、保存失败补偿、补偿失败隐藏和提交点前后恢复。
- 红测 settings v3 左上角坐标到 v4 底部中心锚点迁移，以及三档尺寸或 DPI 改变后站立点不漂移。
- 完成家园锚点原子事务后删除旧端点式 `apply_m1_position` 调用路径。

### S4：原地动作与资源

- 先扩展资源验证红测，不恢复现有 idle 四帧循环。
- 加入经过人工确认的专用帧；至少一个合格轻微动作是构建发布门槛，其他资源不足的动作保持不可选，不用 CSS/Canvas 整图变形凑数。
- 红测 10 秒生命迹象、三种普通微动作节奏、20–40 分钟完整动作限制、固定 RNG、快速 hide/show、睡眠或时钟跳变、visibleSessionEpoch、优先级和旧完成事件。
- 实现独立 `InPlaceActionDirective` 播放器和完成或取消事实。

### S5：教程、语音机会与 bubble 交付

- 红测教程显示与教程进度解耦，step 0/1/2 均不成为 SpeechEngine 永久门禁。
- 红测互动 500ms 目标、12 秒全局冷却、分类冷却、去重、空候选、主动表达首句或后续节奏及安静模式。
- 红测教程来源不写人格冷却、窗口 ready 永久失败、prepare、position/show 失败、commit、Presented/Accepted 丢失与重试、交付超时释放占用、pending 并发替换、重连、旧 ID、旧关闭、环境隐藏竞态、拖拽撤销和四向安全落位。
- 实现 Vacant → Pending → Prepared → WindowShown → Presented → Closed 状态机；完整快照分别恢复 pending 与 presented，移除 bubble 监听失败静默成功路径和持锁窗口调用。

### S6：空闲资源与可观测性

- 以 fake clock 证明空闲 RuntimeCore 不做 33ms 忙轮询，静态 Canvas 不持续 rAF。
- 证明 Rust 原生拖拽采样始终最多保留一个待执行窗口目标，通道长度有界。
- 增加脱敏 `RuntimeOutcome`：session/plan/directive/bubble ID、阶段、结果码、耗时范围；不记录精确坐标、窗口标题或完整台词。
- 日志 sink 失败不得改变窗口、持久化、活动或说话结果。

### S7：完整回归与 Windows 候选验证

- 运行全部 Rust、TypeScript、资源、配置、共享夹具和 Windows 条件编译。
- 从 `D:\\H\\yunwei` 构建新的 Windows 候选程序；旧安装目录或旧 exe 不能作为本次验收对象。
- 按第 10 节完成原生 Windows 10/11 x64 人工验收，再决定是否替换现有安装候选。

## 9. 必须覆盖的测试

### Rust

- 计划中点真实产生 native window port 调用；窗口失败不推进权威位置。
- 原生拖拽目标 latest-wins、运动 30Hz 上限、慢保存或日志不阻塞运动。
- Pointer Session 接受、超时、取消、旧序号、不同 pointer、Open 前主键保护、执行时陈旧 hit-test、系统阈值、跨屏 DPI、lost capture、原生释放和 watchdog。
- 固定或跟随模式语义、FollowOffset epoch、活动域边界、整窗可见收敛、断屏恢复、v3→v4 锚点迁移、provisional drop、保存补偿和补偿失败隐藏。
- 三种节奏、10 秒生命迹象、20–40 分钟完整动作、统一优先级、visibleSessionEpoch、系统睡眠或时钟跳变和隐藏不积压。
- 教程不再全局静音；互动或 ambient、权重、去重、分类或全局冷却和空候选保持确定性。
- bubble ready/prepare/native show/Presented/Accepted 完整确认；教程不写人格冷却，任一步失败释放占用，旧确认或关闭不影响新 ID。

### TypeScript

- v3 所有载荷严格解析，未知字段组合、版本、旧序号、非法时长和非法枚举安全忽略。
- Pointer Session 确认前只保留最新移动和一次结束；超时释放捕获且不伪报点击或拖拽；进入拖拽后不再发送位置。
- TypeScript 不调用原生窗口移动接口；拖拽 lost capture 不伪报正常释放或立即取消已建立的原生拖拽。
- 每种互动事实映射到既定专用动作；动作取消和旧完成事件安全忽略。
- bubble 隐藏 prepare 后等待 commit，只有可见首帧回报 Presented；Accepted 前不启动 timer，旧 timer、旧 ID、隐藏恢复和替换顺序正确。
- 静态扫描证明无台词选择、`Math.random` ambient、前端行为调度和未经 Rust 授权的气泡替换。
- 静态待机不维持 rAF，hit region 只在视觉事实变化时重算。

### 共享夹具与集成

统一夹具至少包含：会话确认前快速释放、执行时陈旧 hit-test、lost capture 后原生释放、同屏或跨屏拖拽、原生目标合并、窗口应用失败、provisional drop、锚点保存或补偿失败、v3→v4 迁移、计划中点、10 秒生命迹象、旧 visibleSessionEpoch、动作中断、教程 step 1、互动表达、ambient 首句、bubble prepare/show 失败、Presented/Accepted 后计时、pending/presented 重连、旧关闭、隐藏恢复、未知版本和旧序号。

## 10. 原生 Windows 验收

1. 智能命中下在不透明区域连续完成单击、抚摸、慢拖和快速拖；透明区域穿透；完全穿透完全不接收互动。
2. 在 100%/150% DPI 双屏及负坐标布局中跨屏拖放，释放后宠物完整可见；重启固定模式回到新家园。
3. 跟随落脚点模式同屏或跨屏拖拽后切换前台窗口，确认临时 footing/offset 被清除且不覆盖已保存家园。
4. 启动和全屏或指定应用隐藏恢复后 10 秒内看到自然微动作；逐项观察帧锚点，无整图抽动或脚底漂移。
5. 默认节奏观察首次 30–90 秒走动及后续周期；原生窗口连续移动，宠物只在家园附近横向活动。
6. 教程任一步停留时完成点击、抚摸和拖拽；动作立即响应，获准互动短句在 500ms 内出现。
7. 观察教程气泡释放后的首个 2–4 分钟 ambient，并至少再观察一个 8–15 分钟周期，确认不刷屏、不重复。
8. 在屏幕四边和角落触发气泡，确认独立、透明、不聚焦、不阻挡鼠标、不遮宠物；拖拽时旧气泡立即失效。
9. 注入或模拟设置保存、补偿移动、bubble ready/prepare/show、日志不可写和窗口位置失败，确认占用释放、显式恢复且主窗口不假死。
10. 空闲 10 分钟记录 CPU、内存、线程和诊断事件频率；确认无 33ms 全局忙循环、无静态 Canvas 永久 rAF、无无界拖拽队列。再完成至少两小时稳定运行。

## 11. 自动验证命令

```bash
npm run check
CARGO_TARGET_DIR=/tmp/yunwei-activity-v3 cargo test --manifest-path src-tauri/Cargo.toml
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu
git diff --check
```

若 WSL 的可选 Rollup 包或 Windows 原生工具链阻塞测试，必须把它记录为环境限制，不能把条件编译或旧 exe 当作原生验收通过。

## 12. 完成门槛

只有以下条件同时满足，才能报告这次修复完成：

- v3 中 Rust 仍是行为、位置、窗口运动、环境、动作调度和表达的唯一权威。
- Pointer Session、窗口运动执行器和三类效果通道替代旧竞争路径，生产运行时没有 v2 或无 session 回退。
- 家园锚点 v4 迁移与事务、固定或跟随模式、活动域与跨屏 DPI 有自动测试和原生 Windows 证据。
- 专用微动作资源通过自动与人工验收，启动 10 秒生命迹象成立且旧怪异 idle 不回归。
- 教程不再造成 SpeechEngine 永久静音，气泡只有实际呈现后才消耗冷却。
- `pet`/`bubble` 保持独立小窗口，无全屏覆盖层；空闲资源模型和两小时稳定性通过验收。
- 自动回归全部通过，所有未验证项和环境限制被明确记录。

## 13. 回滚

协议 v3 必须作为一个原子候选版本发布，不允许只回滚 Rust 或只回滚前端。settings v3→v4 首次迁移前保留一份限量、脱敏路径下的最后有效 v3 备份；若候选版本回滚到旧程序，必须先原子恢复该备份，不能让旧程序把底部中心坐标误解为窗口左上角。若原生 Windows 验收失败，撤回整个候选程序并恢复上一可运行构建及对应设置；新动作资源异常时可以从 Rust 候选集中禁用单项并保持静态待机，但不得恢复旧永久循环或前端随机行为。
