# 云尾兽（Yunweishou）

云尾兽是一只完全本地运行的 Windows 桌面宠物。它以透明、置顶、无边框的原生窗口贴在桌面工作区底部，按随机节奏活动；用户可以点击互动、拖到另一块屏幕，并通过右键/托盘菜单调整大小、声音、开机启动和显示状态。

首版目标平台是 **Windows 10/11 x64**。应用没有账号、后端服务或遥测；行为、教程与用户偏好只写入本机应用数据目录。默认关闭声音和开机启动。

## 当前快照状态

这是一次可运行的开发快照，不是已经完成全部 Windows 发布验收的正式版。

已在原生 Windows 确认：宠物可以拖动，设置项可以正常选择并生效。Rust 负责行为、位置、Windows 环境、互动反馈、气泡内容和设置的最终决策；前端只采样 Pointer Event、播放 Rust 下发的 v3 快照/计划并渲染独立气泡窗口。

当前保留两个待后续定位和优化的问题：

- 宠物偶尔会消失，触发条件尚未完全确认；全屏/前台窗口隐藏本身属于正常策略，但仍需区分正常隐藏与异常消失。
- 点击后的动作和文字反馈偏少；现有冷却与低打扰策略有效，但互动密度和候选动作仍需重新评估。

因此，本快照不能宣称已经通过两小时稳定性、睡眠恢复、双屏 DPI、完整 ambient 周期或正式发布验收。

## 技术栈总览

| 层级 | 技术 | 本项目中的职责 |
| --- | --- | --- |
| 桌面容器 | Tauri 2（Wry / 系统 WebView） | 创建原生窗口、托盘、菜单、事件与前后端命令通道；打包 Windows 安装器 |
| 原生业务层 | Rust 2021 | 行为状态机、窗口定位与移动、DPI/多显示器适配、设置持久化、全屏避让 |
| 桌面插件 | `tauri-plugin-autostart`、`tauri-plugin-single-instance` | 管理开机启动；保证再次启动时复用已运行实例并恢复显示 |
| 前端 | TypeScript 5 + Vite 6 | 应用入口、交互编排、构建开发服务器与生产静态资源 |
| 画面渲染 | 原生 Canvas 2D | 图集逐帧播放、左右翻转、高 DPI Canvas、透明边缘裁切和资源失败降级绘制 |
| 输入与互动 | Pointer Events、Rust 互动策略 | 前端只归一化互动事实；语料、冷却和气泡时机由 Rust 决定 |
| 资源 | 透明 PNG 图集、WAV、ICO/PNG/ICNS 图标 | 八类动作、两段音效与 Windows 应用图标 |
| 测试与质量 | Vitest 4 + V8 Coverage、Cargo Test、TypeScript | 前端纯逻辑单测、Rust 单测、类型检查、配置与资源完整性检查 |
| Windows 发布 | NSIS（Tauri Bundle）+ WebView2 bootstrapper | 生成当前用户范围的 x64 安装包；缺少 WebView2 时下载微软安装引导程序 |

当前锁定的主要版本可通过 `npm ls --depth=0` 与 `cargo tree` 复核：Tauri Rust 端 `2.11.5`、`@tauri-apps/api` `2.11.1`、CLI `2.11.4`、TypeScript `5.6.3`、Vite `6.4.3`、Vitest `4.1.10`。

## 架构

```text
                         ┌────────────────────────────────────┐
                         │         Rust / Tauri 主进程         │
                         │                                    │
                         │  行为状态机 · 设置存储 · 多显示器   │
                         │  拖拽定位 · 托盘菜单 · 全屏避让     │
                         └──────────────┬─────────────────────┘
                            invoke 命令 │ Tauri 事件
                                        │
              ┌─────────────────────────┴──────────────────────────┐
              │                                                    │
┌─────────────▼─────────────┐                      ┌───────────────▼─────────────┐
│ pet 透明宠物窗口           │                      │ bubble 透明气泡窗口          │
│ Canvas 图集渲染            │                      │ 教程与随机台词               │
│ 点击/拖拽/右键/键盘操作    │                      │ 不接收焦点、不拦截鼠标        │
└─────────────┬─────────────┘                      └─────────────────────────────┘
              │
              ▼
   public/assets/sprites + audio
```

### 运行时分工

- **Rust 权威运行时**：`src-tauri/src/runtime_core.rs`、`behavior.rs` 和 `runtime_protocol.rs` 维护行为、位置、落脚点、可见性与带序号的 v3 完整快照。窗口移动、持久化和诊断分别通过 latest-wins、串行和有界通道执行，领域状态不依赖前端回退路径。
- **活动与互动策略**：`liveness.rs` 负责克制的原地动作和自主走动时机；`speech.rs` 根据 M1 行为、M2 环境和输入事实执行分类、权重、去重、分类/全局冷却及低频 ambient。前端不能选择台词或自行触发随机说话。
- **可靠 Pointer Session**：一次主指针按下到释放/取消形成单一会话。Rust 使用原生按键状态和拖拽阈值裁决点击或拖动，拖放以家园锚点事务提交；前端只上报局部坐标事实。
- **窗口与屏幕适配**：固定位置模式围绕持久化“家园锚点”小范围活动，跟随落脚点模式使用当前 Windows 环境给出的临时落点。跨屏拖放、DPI、断屏和屏外恢复均由 Rust 决定。
- **环境与可见性**：Windows 前台窗口、全屏、指定应用和仅桌面模式由 Rust 的环境策略解析。`pet` 与 `bubble` 始终是两个独立的小型透明窗口，不使用全屏透明覆盖层。
- **严格表现层**：`src/runtime.ts` 只消费 `RuntimeSnapshotV3`、播放运动/原地动作并渲染 Canvas；气泡采用 prepare → show → presented/accepted 的确认链，旧 ID、旧序号、非法版本和超时关闭都安全忽略。
- **按截止时间调度**：静止时不保持全局 33 ms 忙轮询或永久 `requestAnimationFrame`；运动、智能命中、环境观察和低频活动各自按需要唤醒。
- **浏览器调试模式**：`npm run dev` 可预览前端渲染和输入归一化。普通浏览器没有 Rust 权威运行时，因此不能验证原生拖动、窗口策略、设置持久化或 Windows 环境行为。

## 功能清单

### 桌面体验

- 透明、无边框、置顶且不出现在任务栏的宠物窗口；独立气泡窗口不会抢占焦点或阻挡鼠标。
- 基础行为状态与专用原地动作分离；静止时只偶尔眨眼、呼吸、耳动、摆尾、伸懒腰或短睡，不靠整只宠物每秒缩放维持“生命感”。
- 左键点击互动；拖动可跨屏，松开后在目标屏幕安全工作区内保存新的家园位置；右键呼出上下文菜单。
- 支持键盘 `Enter`/空格触发点击、菜单键或 `Shift+F10` 打开菜单。
- 围绕家园的小范围自主走动、低频分类台词与两段本地 WAV 音效；活动和表达统一受 Rust 冷却及环境抑制。
- 检测前台全屏窗口时自动隐藏，避免遮挡游戏、演示或视频。

### 托盘与设置

托盘菜单提供显示/隐藏、120/180/260 px 三档尺寸、声音、开机启动、重置位置和退出。设置保存在应用数据目录的 `settings.json`，包含版本、尺寸、命中模式、位置模式、家园锚点、节奏、说话频率、显示/隐藏规则和教程进度；写入时先生成临时文件再替换，降低中断写入风险。

## 项目结构

```text
.
├── src/                         # TypeScript 前端与 Canvas 渲染
│   ├── runtime.ts                # pet/bubble 严格表现入口
│   ├── runtime-protocol.ts       # v3 快照、Pointer Session 与气泡协议解析
│   ├── presentation-player-v3.ts # 权威计划与原地动作播放
│   ├── pointer-session-controller.ts # 前端 Pointer 事实采样与有序上报
│   ├── sprite-renderer.ts        # 图集加载、裁切与 Canvas 绘制
│   ├── pet-audio.ts              # 本地音效与节流
│   └── *.test.ts                 # 前端纯逻辑 Vitest 测试
├── public/assets/
│   ├── sprites/manifest.json     # 八种状态的图集和帧序列约定
│   └── audio/                    # chirp.wav、tumble.wav
├── src-tauri/
│   ├── src/lib.rs                # Tauri 生命周期、命令、窗口与运行循环
│   ├── src/behavior.rs           # 行为状态机
│   ├── src/runtime_core.rs        # 权威状态与纯效果边界
│   ├── src/pointer_session.rs     # 点击/拖拽会话裁决
│   ├── src/liveness.rs            # 生命迹象与自主活动调度
│   ├── src/bubble_delivery.rs     # 独立气泡呈现确认状态机
│   ├── src/model.rs              # 设置和事件载荷模型
│   ├── src/settings.rs           # 本地 JSON 设置存储
│   ├── src/platform.rs           # Windows 前台全屏检测
│   ├── tauri.conf.json           # 双窗口、CSP、NSIS 与 WebView2 配置
│   └── capabilities/             # Tauri 权限范围
├── scripts/                      # 配置与资源校验脚本
├── docs/adr/                     # Rust 权威、Pointer Session、气泡等架构决策
├── tools/                        # 图集、图标、音效处理辅助脚本
└── tasks/                        # 实施清单与复盘记录
```

## 环境要求

正式开发与发布请使用原生 Windows 10/11 x64：

- Node.js 20 或更高版本（建议当前 LTS）
- Rust stable，以及 `x86_64-pc-windows-msvc` target
- Visual Studio 2022 Build Tools：勾选“使用 C++ 的桌面开发”和 Windows 10/11 SDK
- Microsoft Edge WebView2 Runtime（Windows 11 和较新的 Windows 10 通常已预装）

环境安装细节以 [Tauri 官方前置要求](https://v2.tauri.app/zh-cn/start/prerequisites/) 为准。

首次安装 JavaScript 依赖：

```powershell
npm ci
```

## 开发、测试与构建

### 常用命令

| 命令 | 作用 |
| --- | --- |
| `npm run dev` | 启动 Vite 浏览器调试页（端口 1420） |
| `npm run tauri:dev` | 启动完整 Tauri 桌面应用 |
| `npm run typecheck` | 仅执行 TypeScript 类型检查 |
| `npm test` | 运行 Vitest 前端测试 |
| `npm run test:coverage` | 运行前端测试并生成 `coverage/` 报告 |
| `npm run assets:check` | 校验图集、透明 PNG、WAV 文件和应用图标 |
| `npm run config:check` | 校验产品标识、双窗口契约和 Windows NSIS 配置 |
| `npm run build` | 类型检查后执行 Vite 生产构建，输出到 `dist/` |
| `npm run check` | 依次运行配置、资源、类型、测试和前端构建 |
| `cargo test --manifest-path src-tauri/Cargo.toml` | 运行 Rust 行为、模型、存储和定位单元测试 |
| `npm run tauri:build:windows` | 构建 Windows x64 的 NSIS 安装包 |

提交前的最小验证集：

```powershell
npm run check
cargo test --manifest-path src-tauri/Cargo.toml
```

当前快照最近一次自动验证结果：Windows 原生 `npm run check` 为 24 个测试文件、117 个用例通过；Rust 为 190 个测试通过。自动测试不能代替下文的 Windows 视觉、手感与长时间稳定性验收。

### Windows 安装包

在原生 Windows PowerShell 执行：

```powershell
rustup target add x86_64-pc-windows-msvc
npm ci
npm run check
cargo test --manifest-path src-tauri/Cargo.toml
npm run tauri:build:windows
```

NSIS 安装包输出目录：

```text
src-tauri\target\x86_64-pc-windows-msvc\release\bundle\nsis\
```

安装器使用 `currentUser` 模式，安装在当前用户范围内，不要求管理员权限。若设备缺少 WebView2 Runtime，安装过程会联网下载微软 bootstrapper。当前项目未配置代码签名，下载或首次运行时可能出现 Windows SmartScreen 提示。安装与 WebView2 分发机制参见 [Tauri Windows Installer 文档](https://v2.tauri.app/distribute/windows-installer/)。

## 资源约定

`public/assets/sprites/manifest.json` 是图集的唯一运行时描述。每个状态必须声明帧索引、`fps` 和是否循环；移动动作、静止帧与一次性原地动作分别使用适合自身节奏的帧率，单帧尺寸为 `256 × 256`。`npm run assets:check` 会验证：

- `idle`、`walking`、`running`、`sitting`、`sleeping`、`stretching`、`tumbling`、`dragged` 八种状态齐全；
- 图集引用存在、文件为带 Alpha 通道的 PNG，且尺寸可被 256 整除；
- 帧索引未越界，WAV 文件为有效 RIFF/WAVE 格式；
- Windows 图标 PNG 与 ICO 文件有效。

替换美术或声音后，应先运行 `npm run assets:check`，再用 `npm run tauri:dev` 人工确认各状态的锚点、朝向和透明边缘。

## 隐私、网络与验收边界

应用运行时不主动请求网络，不依赖远端 API。唯一预期联网情形是安装器在系统缺少 WebView2 时下载微软 bootstrapper。

当前开发环境若为 WSL/Linux，可以完成前端检查和 Rust 单测；但它使用 Linux 图形栈，不能证明 Windows WebView2 的透明窗口、托盘、DPI、全屏检测或 NSIS 安装器真实可用。发布前必须在原生 Windows 10/11 x64 上完成以下人工验收：

- 安装与卸载、首次运行及托盘退出；
- 100% 与 150% DPI 的双显示器拖拽、任务栏贴底和显示器拔插；
- 睡眠唤醒、前台全屏隐藏/恢复；
- 至少两小时稳定运行。
