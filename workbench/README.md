# Codex 工作台

0.6.16依据原版REA证据复原“变更”界面的紧凑工具栏、左侧差异和右侧目录树，并接通真实来源、暂存/还原、跳转和意见交互。已验证、打包并更新原安装目录，保留原资料；具体范围、证据边界及安装回执见[变更界面报告](analysis/git-review-parity-20261104/report.md)。

2026-11-04恢复独立命令搜索浮层（聊天/文件/文本/快捷操作）及“项目名＋源文件夹”创建弹窗，已合并打包安装，保留原资料。当前行为、验证和安装边界见[本轮报告](analysis/search-release-20261104/report.md)。

0.6.15接入腾讯SkillHub：原生技能发现、分类/搜索、完整包预览、全局/项目安装与统一管理。安装不运行包内脚本，实际接口、运行合同和验证范围见 [runtime.md](docs/runtime.md#skillhub-原生技能目录)、[testing.md](docs/testing.md#skillhub-原生技能集成2026-11-04)。桌面安装状态见[交付记录](analysis/skillhub-integration-20261104/report.md)。

0.6.14补齐聊天右键菜单：桌面使用原生嵌套菜单，浏览器有键盘/焦点/边缘降级；重命名、置顶、原生读态、项目/分区、分叉、复制、新窗口、打开方式、归档及确认删除均接实际能力。分享按要求移除。跨项目迁移目前仅支持已授权的单目录本地shared聊天，复杂目录/工作树会明确拒绝。来源、限制与验收见[右键菜单对照](analysis/thread-menu-parity-20261102/report.md)。

0.6.13继续按原版Electron样式对齐30px侧栏行高、32px文字缩进、430界面字重，以及默认98px多行输入框；字体切换自动重排草稿，窄输入区按实际容器收缩按钮。来源与验证见[间距对照](analysis/spacing-parity-20261102/report.md)。

0.6.12依据原版主题成员和截图统一主区、侧栏、输入框与上下文卡的颜色层级，保留深/浅/系统及自定义外观；模型选择移至输入框右侧，普通已保存草稿安静呈现。来源与验证见[视觉主题对照](analysis/visual-theme-20261102/report.md)。

桌面版使用 Electron，复用下述 React 界面和 Rust 内核。macOS arm64 的开发启动、
现有数据绑定和 .app/ZIP 打包流程见 [desktop.md](docs/desktop.md)：

```sh
workbench/scripts/build.sh
workbench/scripts/start-desktop.sh
# 或生成带运行依赖的桌面应用
workbench/scripts/package-desktop.sh debug
```

桌面应用默认使用用户应用数据目录；复用当前 Web 版数据时须先停止占用它的服务，
再用 `--data`、`--workspace` 显式绑定。不会自动复制或覆盖现有模型配置与聊天。

这是位于 Codex fork 内的 Rust + TypeScript 工作台。Electron 使用 Rust 产品适配层
提供 HTTP API 和 React 界面；对话通过独立的本地官方 app-server 子进程调用 Codex
内核。子进程使用同一交付二进制的 `app-server` 模式及官方 stdio JSON-RPC 实现，
不依赖 PATH 中另装的 CLI。PTC 仍由 Rust 解析与解释，不运行 Python。

官方源码基线记录在 [upstream.lock](upstream.lock)。工作台实现位于
`codex-rs/workbench` 和 `workbench`。官方 writer 的扩展记录在
[记忆补丁](upstream-patches/memory-writer-options.patch)；内置子智能体继承宿主工具白名单
和动态工具的兼容改动记录在[委派补丁](upstream-patches/native-agent-host-policy.patch)。
显式宿主启动接口记录在 [app-server 补丁](upstream-patches/app-server-host-runtime.patch)，
未启用该接口的官方服务保持默认流程。显式自定义会话来源筛选记录在
[会话来源补丁](upstream-patches/session-source-filter.patch)，不改写现有来源或默认筛选。
`verify.sh` 逐一核对限定补丁并拒绝范围外的上游修改。原 LangGraph 项目和数据
保持独立；本工作台不读取它的密钥或数据库。

Skills 发现/解析/选择/注入、受控插件生命周期、MCP 客户端、会话元数据/压缩、
文件读取/删除/建目录和命令/沙箱执行复用官方实现。stdio 与浏览器 OAuth 需显式授权。MCP 表单/URL请求复用现有交互，支持
类型回复、取消/超时和刷新草稿恢复；回复与工具审批独立。插件App可在隔离内容面板
读取资源、受控调用MCP工具并恢复结果；App可经审批保存后续聊天上下文或发送消息。
同步MCP工具/命令/prompt/只读agent型hooks覆盖工具前后及主聊天提交/结束，需按项目审核当前内容，
并接入会话、子智能体、压缩、模型请求、中断和权限请求，共14类官方事件。
复用官方事件分发/匹配、宿主审批、预算、沙箱和证据；命令、MCP及模型检查可异步处理，运行结束前统一收束并重新验收。
原生委托通过[限定补丁](upstream-patches/native-hook-host-delegation.patch)显式注入，保留普通上游默认行为；权限allow仍需原人工审批。
同步结束阻止最多修订一次；模型检查逐次审批、共享预算，刷新/重启不重放未确认调用。
后台结果按已审核的消费策略留证或注入后续轮次；App网络按已审核CSP来源（含受限WSS/子域通配）开放，设备需独立逐项授权且使用隔离来源；MCP取消后未知远端结果须核对。
Codex CLI 自带沙箱与审批策略；工作台保留自己的授权/审批交互、文件版本和恢复、
证据与预算规则作为适配层。原子写入、移动及现有精确替换契约继续由宿主管理。MCP 的有界流通过[小型构造接口补丁](upstream-patches/mcp-body-stream.patch)
接入官方解析器；同样纳入上游边界核对。当前语义见 [runtime.md](docs/runtime.md)。

## 启动

需要仓库指定的 Rust 工具链、Node.js 22.12 或更新版本，以及 Git。

```sh
cd /Users/wangjie/Documents/code/codex
workbench/scripts/build.sh
cd workbench/browser && npm run install:browser && cd ../..
workbench/scripts/start.sh
```

打开 http://127.0.0.1:8001 。在模型设置中填写自己的模型名称、API 地址和协议。
地址支持 API 根地址或所选协议的完整接口地址，不会重复追加接口路径。
支持 OpenAI 兼容 Chat Completions 和 Responses；使用自己的 API Key，不要求
OpenAI/ChatGPT 账户。无认证的本地服务可留空 Key。模型必须支持函数工具调用；
Responses 服务必须提供兼容 SSE 事件。Chat 可选择流式输出。

默认项目是本 fork，也可通过界面打开其他目录。开发界面运行
`cd workbench/web && npm run dev`，端口为 5175，代理 Rust API 8001。
数据保存在 `workbench/data`，启动参数 `--data`、`--workspace`、`--web`、`--port`
可以修改这些位置。不要让两个进程共用同一个数据目录。
Workbench包的dev/test默认裁剪符号表，避免大开发镜像在macOS首发加载时超过原15秒
就绪截止；保留原启动链路与断言，详见[验证说明](docs/testing.md)。
构建脚本将带内核的程序发布到 `workbench/bin/debug`（或 `release`），启动脚本
使用该副本并检查内核标志，开发测试不会覆盖正在交付的产物。可使用
`WORKBENCH_BIN=/绝对路径/codex-workbench workbench/scripts/start.sh` 选择其他已校验的构建。

## 当前功能

0.6.11对照原版REA静态代码及安装包内CLI的67次本地模型请求，移除普通运行固定64轮、重复结果次数暂停和默认总时长限制；新运行及恢复从第1次请求重新计数。明确设置的Token/时间预算、单次工具超时、取消和未知副作用核对保留。来源、证据范围及安装状态见[预算报告](analysis/budget-parity-20261102/report.md)。

0.6.10对照原版安装包恢复右上角摘要浮层的尺寸、无分隔线分组、彩色子智能体头像、来源详情与“查看全部”，补齐真实MCP成功来源记录。桌面打包成功后仅保留最新包。静态证据、验收和安装状态见[本轮报告](analysis/context-panel-20261101/report.md)。

0.6.8细化问答展示：用户消息靠右气泡、图标复制/编辑及局部反馈、统一阅读列/正文间距、紧凑工具摘要与有界明细、浅色和窄屏运行控件。原版依据为已核验安装包及用户截图；原版实时窗口被宿主拒绝，未声称动态100%复刻。来源、动态证据边界和安装状态见[本轮报告](analysis/conversation-fidelity-20261031/report.md)。

0.6.7对齐聊天过程交互：连续工具活动合成一条摘要，命令及输出手动展开；最终答复开始后默认折叠中间过程，保留独立结果与交付物。失败/取消、手动展开、历史重载和后台检查保留相应入口。0.6.6将命令生成文件接入聊天交付卡片，支持预览、下载、刷新恢复与正文文件引用；代码变更显示本轮保存的差异。旧聊天中的明确文件名也可经路径核验后打开。范围与上限见[运行合同](docs/runtime.md)，回归入口见[验证说明](docs/testing.md)。

0.6.2修正原生标题栏鼠标命中，右侧采用更多、聊天上下文、添加面板。上下文连接实际Git统计、子智能体状态和聊天来源，终端移入更多；实现与安装状态见[标题栏报告](analysis/header-interactions-20261030/report.md)。

0.6.1纠正语音入口：麦克风为草稿听写，内联取消/完成/发送；连续语音会话独立启动，提供真实静音/结束，配置保留在设置。沿用已配置供应商，未配置时提供设置入口。范围及验证见[语音报告](analysis/voice-interactions-20261030/report.md)。

0.6.0统一聊天、输入框、设置和菜单交互：高级配置按需打开，模型选择与供应商配置分开，保留面板/草稿并支持统一键盘操作。实现范围与原版验证边界见[UI报告](analysis/ui-interactions-20261030/report.md)。

0.5.0补齐PPT嵌套组合、富产物草稿冷恢复、跨项目语音、多目录/大仓库分块SSH迁移、外部编辑器、远程OAuth回调与嵌套窗口，并新增默认关闭的独立本地计算机历史。受支持范围、真实验收和安装状态见[当前报告](analysis/local-gaps-20261030/report.md)，外部条件及未完成的其他平台工程[单列](analysis/local-gaps-20261030/external-dependencies.md)。此前0.4.0的多目录/本地环境、Office对象/共享结构、HTML/Notebook、快捷多窗、多模型与插件交付见[历史报告](analysis/app-parity-remaining-20261029/report.md)。

上一轮0.3.0新增连续分段语音/授权帧引用、最多四内容区域、显式模型能力矩阵、
真实MV3选定标签接入、远程插件来源及恢复、公开图片检索、Office/公式/TeX与
本机共享草稿。精确支持面、Node与官方JS区别及新旧安装验收状态统一见
[对齐契约](docs/app-parity.md)和[交付记录](analysis/app-parity-20261029/report.md)。
共享草稿和Node以独立验收为准，不以功能名或构建通过代替可用证明。

- 结构化聊天附件：PNG/JPEG 与 UTF-8 文件快照贯穿首发、运行中补充、队列、草稿和历史预览；
  可选择本机或项目文件。图片2 MB、文本1 MB、每条最多5个/合计5 MB；图片须启用模型图片输入。

- 运行中补充指令、可编辑/重排的持久消息队列、多聊天后台任务与侧栏状态。
- 按 seq 自动重连、刷新挂接活动运行；输入框/文件草稿落盘及退出前保存。

- 文件代码编辑器：多文件草稿、搜索、高亮、快捷键保存与外部修改冲突保护。
- Git 差异/评审：整文件和逐块暂存/取消暂存、分支与提交比较、GitHub PR 关联快照、行级意见与 Agent 审查。
- 本机交互终端：真实 PTY、中文/ANSI、Ctrl+C、缩放与重连；Agent 可只读分页读取当前聊天输出。

- 原生工具调用和 PTC；文件读写、版本校验、恢复、搜索、Git、测试和命令沙箱。
- 审批与用户提问、Todo、持续目标、Token/时间预算、停滞检测、客观验收与审查。
- 持久化对话、运行记录、事件重连、取消、恢复和未知副作用核对。
- 分段流式对话：助手说明、工具操作及回答按执行顺序展示，输入/输出可展开，
  向上阅读时保留滚动位置，终态和刷新后保留同样的段落。
- Codex 内置多智能体 V2：创建、完整历史分叉、消息、后续任务、状态与打断；子智能体共用工作台审批、证据和运行预算。
- 项目管理、Git worktree 预览/初始化/合入、后台进程、独立只读计划及原聊天定时续办；支持预算/权限、完整编辑、忙时延后、通知和中断恢复。
- Skills、声明式插件、HTTP MCP、项目覆盖设置及有来源的项目记忆。
- 自建 TypeScript/Playwright 浏览器服务：导航、页面结构读取、填写、点击、滚动
  和关闭；原生工具与 PTC 共用审批、取消和证据记录。可用文本结构工具，启用图片模型后可把真实截图送入 Agent。

浏览器服务在第一次工具调用或人工导航时由 Rust 启动，默认后台运行 Chromium。
需要运行时 Node.js 22.12+ 及上面的 Chromium 安装步骤；纯编码任务不会启动该服务。
顶部“浏览器”可打开右侧画面；模型调用浏览器工具时也自动打开。预览和人工控制
使用模型的同一个页面。模型运行时仅预览，任务结束后点击“人工接管”，可打开
地址、点击/滚动页面，在页面输入框获得焦点后通过下方输入框发送中文及 Enter；
面板右上角可放大查看。
关闭面板保留页面，“关闭页面”结束该聊天的浏览器上下文。画面不传输声音。
模型服务失败后保留已完成的页面，供接管或继续任务；取消会中止当前操作并按回执核对现场，明确接管可取消任务后继续同一浏览器。
在聊天中要求“打开某网页、填写并提交，随后检查结果”，选择允许操作的权限模式，
再批准导航及 UI 操作。只读模式只能检查本聊天已有的页面，不能打开或操作页面。
按项目和聊天隔离私有持久profile；重启可恢复登录，撤销/删除profile为显式操作。
可设置 `WORKBENCH_BROWSER_HEADLESS=0` 打开外部调试窗口，或用
`WORKBENCH_BROWSER_EXECUTABLE_PATH=/绝对路径/Chrome` 指定独立浏览器可执行文件。
支持 Enter 提交搜索；批准的弹窗成为活动标签并保留原页，每个聊天最多 8 个标签。
支持 native/PTC/Responses 截图图像输入、多标签和项目文件上传。模型设置中启用“图片输入”后才向兼容模型发送截图；上传需审批，只接受当前项目文件（5 个、每个 10 MB、总计 20 MB）。支持受限iframe、真实下载及批准后保存新项目文件；另可通过显式MV3扩展配对或临时CDP授权接入选定标签。仍使用图像画面，不包含原生WebContentsView或浏览器声音。

实现与验证范围见 [runtime.md](docs/runtime.md)、[testing.md](docs/testing.md) 和
[migration.md](docs/migration.md)。测试使用本地假模型，未替你调用付费模型；换用
真实提供商后的质量与协议兼容性需要按该服务验证。旧 LangGraph 历史不会自动导入。

macOS 14+ 打开顶部“桌面”时会检测并引导缺失的系统权限，先辅助功能，再录屏与系统录音；
权限开关仍由用户确认，也可点击“申请 macOS 权限”重试。在面板中为当前聊天允许访问
正在运行的原生应用。可选择“允许当前聊天”或持久的“始终允许”，获准应用的常规
动作无需重复确认。Agent 可读取窗口文本/截图，随后聚焦、点击、输入、按键
和滚动；图片输入需在模型设置中启用。所有聊天共用本机桌面，一轮只能一个主聊天
操作，未知结果会全局暂停输入。工作台重启后保留始终许可、清除临时许可；未确认操作仍
须核对。真实桌面实测范围和使用步骤见 [desktop.md](docs/desktop.md)。

## 更新官方内核

```sh
workbench/scripts/sync-upstream.sh status
workbench/scripts/sync-upstream.sh merge
```

`status` 仅拉取并显示版本。`merge` 在当前产品分支合并上游，要求先提交本地改动；
随后编译并运行工作台测试，成功后提交同步记录。冲突或验证失败时保留合并状态，
修复后再验证，不自动丢弃本地工作。内核 API 适配集中在
`codex-rs/workbench/src/runtime/app_server.rs`。

官方没有承诺 Rust 内部 API 永远兼容。可以持续跟进上游，但不能保证每次更新
无需适配；本方案通过源码边界和回归检查控制这个问题。

## 打包

```sh
workbench/scripts/package.sh release
```

产物位于 `workbench/dist`，包含链接内核的原生程序、静态界面和启动脚本。
仅启动工作台无需 Rust、Node、Python 或另装 Codex CLI；浏览器功能另需 Node.js 22.12+ 和 Chromium，
可在解压后的 `browser` 目录运行 `npx playwright install chromium`。包内包含已编译
的浏览器服务及生产依赖，不包含 Node.js 或浏览器二进制。执行项目检查仍需对应的项目工具链。
使用相同操作系统与 CPU 架构的包。解压后可运行 `./start.sh --workspace /你的项目路径`。
当前验证平台是 macOS arm64；其他平台的打包与沙箱行为需单独验证。
