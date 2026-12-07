# 桌面客户端运维

2026-11-12已安装聊天文件链接修复，版本0.6.16，构建 `8cd01b525907`。签名候选在隔离资料中验证旧文件名和 Markdown 链接均可打开 PPT。原项目登记 `第1期/output` 为附加目录后，安装版后端解析了原聊天的 PPT 引用，重启后仍能读取六页，文件摘要未变。替换时保留原应用和资料备份，消息及模型配置摘要一致。Mac 锁屏时未在原聊天窗口点击复验。[macOS arm64 安装包](../dist/desktop-0.6.16-file-links-20261112/NEXUS-Workbench-darwin-arm64.zip)

2026-11-12已更新本机 `~/Applications/NEXUS Workbench.app`，版本0.6.16，构建 `bbd2a07582ee`。候选和实际安装路径均以隔离资料、本地假模型验证实时耗时、流式答复及刷新后的历史，也核对了 PTC 报错引导和回复语言补丁撤除。原16个聊天、110条消息、55次运行、13份草稿及模型配置通过内容摘要校验，旧应用、资料和桌面配置已冷备份。[macOS arm64 安装包](../dist/desktop-0.6.16-live-chat-20261112/NEXUS-Workbench-darwin-arm64.zip)

2026-11-04搜索浮层与创建项目弹窗已一起安装到 `~/Applications/NEXUS Workbench.app`，版本0.6.15，构建 `23b4e3988b25`。完整82组Web（8＋1＋32＋41分段）、88状态、Desktop默认及候选/安装路径专项通过；真实原资料启动确认两个浮层可见。原15聊天、106消息、53运行和模型配置/项目/集成内容摘要保留；替换时data/profile整树摘要一致，旧App和资料冷备份已核验。Space未连接时不显示其范围。范围、首次夹具失败及恢复记录见[交付报告](../analysis/search-release-20261104/report.md)。

2026-11-04侧栏时间排序修复已更新本机 `~/Applications/NEXUS Workbench.app`，版本0.6.15，构建 `50bec5991134`。原资料中“手动排序”已通过界面切换为用户要求的“最近更新”；正常启动恢复原聊天。15个聊天、106条消息、53次运行及模型配置通过内容摘要保留检查，旧应用/数据/profile冷备份均已核验。候选及实际安装路径的排序专项通过，Desktop默认检查通过；范围、首次测试失败和备份见[本轮记录](../analysis/sidebar-sort-20261104/report.md)。

2026-11-04用户提问卡片复刻已更新本机安装版 `~/Applications/NEXUS Workbench.app`，版本0.6.15，构建 `cbfb089dab76`。实际安装路径以独立资料验证选择/自定义回传/窄窗，签名和构建身份verified；原15个聊天、102条消息、51次运行及模型配置保留。正常资料已发起重新启动，最后屏幕确认时系统锁屏。备份与检查见[本轮安装记录](../analysis/question-ui-20261104/desktop-installation.json)和[验收报告](../analysis/question-ui-20261104/report.md)。

2026-11-04已将0.6.15安装到 `~/Applications/NEXUS Workbench.app`。原数据与Electron配置在原路径替换前后整树摘要一致；原13个聊天、92条消息、46次运行及模型配置在新安装版读取后再次通过业务内容摘要检查。实际安装路径的最小PATH主流程及真实SkillHub搜索/分类/详情/完整包预览、全局/项目安装、启停、卸载和冷重启恢复均通过；测试安装使用独立临时资料，未运行市场脚本或真实模型。正常Launch Services启动与CUA已确认原聊天历史和技能广场可见；应用留在技能发现页。冷备份和精确身份见[安装记录](../analysis/skillhub-integration-20261104/desktop-installation.json)及[验收报告](../analysis/skillhub-integration-20261104/report.md)。

当前源码为 macOS arm64 Electron 客户端，使用现有 React UI、Rust 产品适配层、
独立本地官方 app-server 和自建浏览器服务。每次对话运行监督同一交付二进制的
app-server 子进程，不依赖另装 CLI。浏览器仍为右侧 JPEG 画面
与人工控制，不包含原生浏览器视图或声音传输。
0.3.0继续加入四区布局、连续语音、选定标签扩展、原生文档与本机共享草稿；
源码实现与实际安装验收状态见[app-parity.md](app-parity.md)和
[交付记录](../analysis/app-parity-20261029/report.md)。默认JS协议客户端可以调用
本机可信且摘要固定的官方helper（不复制入包）；自建bundled-js-host才需完整V8
构建环境。Node REPL使用桌面自带Electron的Node模式及已验证OS沙箱，独立于官方JS。

## 开发启动

```sh
workbench/scripts/build.sh
workbench/scripts/start-desktop.sh
```

开发依赖 Node.js 22.12+、仓库 Rust 工具链与 Playwright Chromium。Electron 和
打包器版本固定在 desktop/package.json/package-lock.json。缺少浏览器时运行
`cd workbench/browser && npm run install:browser`。

客户端首次使用 `~/Library/Application Support/NEXUS Workbench/backend` 保存数据，
默认项目位于 Documents/NEXUS。打开项目使用原生目录选择。窗口关闭在 macOS
隐藏客户端，任务和草稿继续存在；Dock 点击恢复。Cmd+Q 退出并停止所拥有的后端、
运行任务和浏览器，取消与未知副作用仍走原运行契约。

复用现有 Web 工作台配置、聊天与项目时，先停止使用该数据目录的 Web 服务，再运行：

```sh
workbench/scripts/start-desktop.sh --data /你的项目/workbench/data --workspace /你的项目
```

成功启动后，将这两个目录绑定在 userData/desktop.json。之后从 Finder 打开同一
客户端继续使用该目录，不复制模型密钥或数据库，也不删除原数据。工作目录绑定
失效时用上述参数指定现有目录。`--user-data` 可创建独立客户端配置用于测试；
`--thread` 可在首次打开时定位到指定聊天。默认第一次接入打开最近的未归档聊天。
单实例锁按客户端配置目录隔离；Rust worker.lock 阻止两个后端共享同一数据目录。

启动失败页提供“重新确认原数据目录访问”：使用现有原生目录选择器定位已配置数据目录，
确认后重试启动；取消不重启，选择其他目录会被拒绝，不迁移、清空或改写目录绑定。
此入口不申请完全磁盘访问，也不修改系统权限开关。系统访问限制仍由macOS决定，
不能把选择目录等同于保证所有访问均已获准。

## 打包与启动产物

```sh
workbench/scripts/package-desktop.sh debug
```

可传 release 构建优化后的 Rust 程序。打包入口目前拒绝跨平台/CPU 混装，产物位于
workbench/dist/desktop/NEXUS Workbench-darwin-arm64/NEXUS Workbench.app 与
NEXUS-Workbench-darwin-arm64.zip。包内包含 Rust、静态 UI、服务生产依赖、
Playwright Chromium、许可证和上游版本记录；浏览器服务使用 Electron 自带 Node
模式，运行不要求安装 Rust、Node 或另行下载 Chromium。项目自身的开发工具仍需
按项目安装。

0.6.10起只保留最新桌面交付包。默认输出及`workbench/dist/desktop-版本-说明`输出在构建、签名、清单、ZIP全部完成后，清理同级可识别的旧桌面包目录；失败时不清理旧包。不会清理运行数据、分析证据、未知目录或符号链接。`WORKBENCH_DESKTOP_OUT`位于其他目录时不自动清理其他输出。

首次绑定现有目录时可使用：

```sh
open "workbench/dist/desktop/NEXUS Workbench-darwin-arm64/NEXUS Workbench.app" --args --data /你的项目/workbench/data --workspace /你的项目
```

默认包使用本机 ad-hoc 签名。设置`WORKBENCH_SIGN_IDENTITY`为本机Developer ID
Application身份可启用正式签名，`WORKBENCH_NOTARY_PROFILE`指定已有Keychain公证
profile；打包器会核对签名、提交公证、staple并验证。未提供配置时不调用公证服务。
设置页提供HTTPS更新源，仅正式签名的安装版可检查、下载与安装；错误不代表最新。
本批未验证真实证书、公证或线上feed。Windows/Linux 的客户端代码路径尚未
完成平台验证，不提供这些平台的安装包。

### 构建身份与安装核对

打包器在 `Contents/Resources/workbench/build-manifest.json` 写入 schemaVersion 1
的构建记录；原有 `runtime.json` 继续仅承担运行路径配置。记录包含构建时间、版本、
profile、Git revision、dirty 标记、限定产品输入的 SHA-256、包内 Web 全文件摘要与
index 摘要、实际签名后的 Rust/helper 二进制摘要、浏览器生产依赖/Chromium等完整
runtime资源树及桌面`app.asar`摘要。允许的内部符号链接记录目标，越界链接拒绝。
产品输入
范围包含 Rust source/Cargo/build 文件、前端与浏览器 source/配置、桌面 source/assets/
打包脚本、原生 helper source/build 脚本及工作台构建脚本；不读取运行数据、用户设置、
`.env`、分析资料、缓存或编译输出。打包期间产品输入变化会拒绝该次交付。

`build.sh`在构建前后核对同一限定源码摘要，写出`bin/<profile>/build-receipt.json`，
记录实际build-info及内核/Web/浏览器/helper/可选JS输出。直接运行`npm run package`
也必须有匹配当前源码和输出的成功回执，旧二进制或中途改动会被拒绝；最终清单保留
编译回执与签名后的实际产物摘要。仍应使用上文`package-desktop.sh`完成构建并保留
验证记录。这是可信本地流程的来源绑定，不是第三方编译器证明或可重现构建保证。
当前后端 `--build-info` 提供名称、版本、engine=app-server、app_server/desktop_host
标志、js_runtime能力及 embedded=false，不包含
源码 revision 或编译输入摘要。

指定 `WORKBENCH_REFERENCE_FILE=/绝对路径/reference.json` 可把本次核对的原版
`version`、`asarSha256` 及可选 `build`、`nativeHelperSha256` 固定进记录；只保存这些
已验证格式的身份字段，不把参考文件的其他内容或本地路径带入安装包。未指定时
reference 为 null。更换原版基线应另建参考文件并保留此前验收记录。

现有“关于 NEXUS 工作台”显示构建 ID、源码 revision/dirty、构建时间及参考版本；
现有 preload 的 `getInfo()` 返回 `build` 对象供诊断。开发运行返回
`verification: development`。安装版启动时核验记录本身与实际包内资源，成功为
`verified`；资源变动为 `mismatch`，记录或必需文件缺失为 `unavailable`。后两者
停在已有故障页，不启动后端，须重新安装完整验证通过的包。安装核对使用启动时
读取的身份快照，不能代替运行后持续的文件监控或系统代码签名验证。

打包器先严格校验已有 helper 签名，将其移出待签父包后深签其他嵌套代码，再恢复
helper 的原始已签名字节、生成记录并只重签父包；最后比较完整 helper 文件树摘要、
核验构建身份并执行 codesign 深度严格检查。此流程保持 helper 原有字节和 designated
requirement，不承诺更新父应用后 macOS 的 TCC 记录必然仍有效；实际安装版权限
仍需重新检查。

针对构建身份的最小检查是 `node --test workbench/desktop/tests/unit.test.cjs`，使用
临时仓库/文件覆盖源码 dirty、未跟踪与删除输入、私有运行数据排除，以及 Web/index、
Rust/helper/ASAR 的变动、额外陈旧文件、缺失和记录被改写的检测。真实安装包仍须
完成 testing.md 中的 Electron 与权限验收。

## 原生桌面使用

macOS14+ 的构建脚本编译自有 `NEXUS Computer Use.app`，桌面包将其放在
Contents/Resources/workbench/computer-use，固定 bundle ID 为
com.nexus.workbench.computer-use。Rust 通过已验证的运行路径启动自己的 helper，
不连接官方 Codex 的 computer use 进程。手工选择其他已构建副本可设置
WORKBENCH_COMPUTER_HELPER；该变量只决定宿主启动文件，不是模型工具参数。

建立聊天后点击顶部“桌面”，选择正在运行的应用，可选“允许当前聊天”或“始终允许”。
当前聊天许可在工作台退出后失效；始终允许跨聊天和重启生效，并在“始终允许的应用”
列表中随时撤销，应用没有运行也可撤销。
打开“桌面”会自动检测并打开缺少的 macOS 授权页，依次处理辅助功能与录屏与系统录音。
在系统设置中核对 NEXUS Workbench 和 NEXUS Computer Use 的实际权限归因记录并开启；
系统可能要求重启服务/工作台。每项自动引导在 helper 生命周期内只尝试一次，
可点击“申请 macOS 权限”重试；面板可展开查看 Computer Use 的内嵌应用位置。
启动应用或后台轮询本身不申请，权限按钮也不会自动勾选系统设置。
当前 Electron → Rust → helper 启动链在本机 TCC 日志中归因到主程序
`com.nexus.workbench`；只允许独立 helper 不保证主程序链路获准。以面板实际
status 为准，而非系统列表中勾选的程序名称。
“刷新应用现场”显示所选窗口截图和文本，多窗口时可选择窗口再刷新。
“引用到聊天”只预填读取要求，发送后 Agent 使用同一授权应用。
模型设置启用图片输入后截图以图像发送；其他模型仍获得窗口文本和元数据。

应用访问获准后，聚焦、点击、拖拽、文字、组合键、滚动不再每步重复确认。桌面全局共享，模型占用时
人工刷新与授权更改暂停。未知动作后在来源聊天刷新同一个应用的现场、确认结果，
再点击“已核对现场，解除暂停”。工作台重启清掉临时许可，始终许可和 pending 未知记录保留。
详细工具、权限和退出契约见 runtime.md，验证范围见 testing.md。

产物仍为 ad-hoc 签名；修改包内 helper 并重签整包后，macOS 可能保留旧签名授权，
列表显示允许但实际检查失败。2026-10-14 日志确认 `Failed to match existing code
requirement`；需在系统设置移除旧 NEXUS 记录，再选择实际安装版添加、重启。
反复点击申请或重复添加已有记录不能保证更新旧 requirement。正式发行仍需稳定
的 Developer ID 签名。2026-10-14 较早的安装版曾通过两项权限并完成 QQ 只读窗口捕获；
更新签名后的版本须重新以实际 status 核对，不能沿用旧版验收结论。
独立 Cocoa 测试窗口已实测原生点击/输入/拖拽/组合键的接受结果；最小化恢复及
所有第三方应用仍未逐一验证。验证范围见 testing.md。
2026-10-15 当前安装版已重新确认两项系统权限均有效，并通过16项虚拟指针隔离验收，
包括主动移动系统鼠标时虚拟拖拽保持独立、取消时释放已按下的键和鼠标；
证据见 `../analysis/automatic-permissions-20261015/report.md`。这不是所有应用/外观的官方完整一致性结论。

开发时可通过 `WORKBENCH_DESKTOP_OUT=/绝对路径 npm run package` 将新版产物放到
独立目录，保留正在运行的旧包。目录只改变打包输出，不改变用户数据绑定。


## 诊断与恢复

后端日志为 userData/logs/backend.log，窗口尺寸/目录绑定为 desktop.json。
日志不记录桌面凭据，2 MB 后轮换。后端离线时显示可读启动页，可重试；菜单
“视图 → 重启后端”重新启动自己的 Rust 进程，不连接或杀死其他程序。重启会取消
自身的活跃运行与关闭浏览器。数据目录已被占用时应先关闭占用它的工作台，再重试。

界面为固定 app://workbench origin，与随机后端端口无关，因此界面偏好、当前
聊天在重启后保留。API 通过主进程代理并注入仅主进程掌握的随机凭据；协议、
权限和 IPC 边界的当前契约见 runtime.md，验证入口见 testing.md。

## 开发面板

顶部“文件”打开多文件代码编辑器：选择文件或“新建”，Cmd/Ctrl+S 保存。
修改冲突时保留草稿；先复制需要保留的内容，再“重新读取”合并外部改动。
“Git / 评审”按暂存侧展示差异，点击旧/新行号添加意见，可暂存或取消暂存整个文件。
“交给 Codex 审查”将请求放进输入框，发送后执行实际审查。
顶部“终端”打开底部面板，“新建终端”在当前聊天实际目录启动本机 Shell；
打开时复用已有会话，没有时创建；标签栏加号另建。右键标签可引用输出或移动到
左/右内容面板及底部，关闭标签结束对应会话，下箭头仅隐藏。Ctrl+C 中断，模型运行
期间暂停手工输入。文件、评审和浏览器共用左右内容面板，未保存文件保留持久草稿。
新 worktree 在首次模型任务创建之前不提供这些目录操作。契约及边界见 runtime.md。

运行中可在输入框选择“立即补充”或“排队”；队列支持编辑、删除、上移/下移，
成功结束一轮后自动发送下一条。失败/取消/重启会暂停队列，核对后恢复。任务在
后台继续，侧栏可切换聊天；断线自动重新订阅，刷新也会接入当前活动运行。
输入框和文件草稿自动落盘，状态显示“草稿已保存”后可恢复。退出先等待保存；
存储失败时窗口保留。草稿不会写入项目文件，恢复后仍需“保存”或关闭草稿。
两个写入任务须使用不同目录/独立 worktree；只读聊天可以共享目录并行。


## 三批能力收敛后的安装验收（2026-10-20）

当前安装版已通过完整产品回归、候选/实际安装路径的最小 PATH 生命周期、
严格签名与构建清单核对。原数据、草稿、聊天与模型/桌面配置经内容摘要核验保留；
旧应用、完整数据和 Electron 配置保留冷备份。此次保留了 helper 的已签名字节，
但父应用 ad-hoc 签名改变仍导致旧 TCC requirement 失配；用户完成系统认证，经
正常移除/重新添加同一安装路径并按系统要求重启后，实际权限回读两项均为 true。
详细身份、备份路径与限制见
`../analysis/capability-regression-install-20261020/report.md`。这不保证未来重签免重绑。

### 后续收敛安装版权限复核（2026-10-21）

构建 `882418c3242e814037abcfd97823914a70b988ff46568cb82d65c4048d60fb86` 的旧
ScreenCapture/Accessibility 绑定再次出现 code requirement 失配。通过系统设置为
同一安装路径移除旧记录并重新添加、完成认证及系统要求的重启后，实际面板两项
均为已授权，并成功捕获合成测试窗口的图像与文本；验收临时许可已撤销，原持久
许可保留。两次正常应用启动进入原聊天；此前超时本轮未复现，确切根因仍缺历史
阶段证据。产品和安装包字节未更改，无需重新打包。用户解锁后，最终正常启动约
5.1秒恢复原聊天与草稿，重启后两项权限保持有效；原数据和模型配置冷态摘要一致。
外部 Playwright 启动的权限检查归因到调用方，断言失败保留；正常应用启动的现场
才是系统权限验收依据。补充发现当前聊天终端 Shell 启动失败，尚未定位，不宣称
全应用验收无问题。当前证据见
`../analysis/startup-permissions-20261021/report.md`。

## 当前源码的多窗口、全局入口与独立浮层

“快捷键”设置可重绑本地入口与全局快捷键；冲突或系统注册失败时回滚原绑定。
默认快捷聊天为 Cmd/Ctrl+Alt+N、语音为 Cmd/Ctrl+Alt+Space、应用快照为
Cmd/Ctrl+Shift+2。快捷聊天与指定聊天可打开独立沙箱窗口并切换置顶；最多8个辅助
聊天窗口。关闭辅助窗口和退出均先刷新草稿，失败保留窗口。全局命令返回最近聚焦
的本地聊天；应用快照不会先聚焦工作台。前台截图与AX文本仍只取原聊天已经授权的
应用；引用后冻结为原聊天附件，不能因全局快捷键绕过授权。

外观可选原生 mini/cat 浮层，默认关闭。它是独立透明置顶窗口，专用固定文件来源、
窄 preload、无网络与工作台API；仅接收运行/待处理/失败数量，按钮进入工作台、
快捷聊天、语音或隐藏。浮层不接收聊天ID、标题、正文或凭据。关闭/隐藏保存为off；
正常退出保存现有模式和位置，下次按明确开启过的偏好恢复。

## 语音模式与多个窗口的所有权

分段 STT/TTS 与 Realtime/WebRTC 共用原模型供应商配置；默认均不开启。Realtime
采用兼容 GA 的 SDP 交换和音频轨道/数据通道，固定宿主工具配置，服务密钥留在
Rust；不是 GPT-Live 私有会话服务。单次连接默认300秒，设置可限定30–900秒；
网络断开、未知请求、宿主重启不会自动重连、重放录音或恢复麦克风。停止会释放
本地媒体轨道，但不能证明供应商服务端计费终态。

同一Rust宿主的主窗、快捷聊天、独立聊天和浏览器标签只能持有一个语音租约。
开始录音前领取绑定聊天/目录/窗口实例/代次的短租约，并持续心跳。第二窗口显示
原目标，可返回或明确请求旧窗口停止；原生窗口销毁后只释放其已验证的同代租约。
心跳过期或冷启动留下的unknown仍阻止新麦克风，必须停止旧窗口或人工记录核对结果；
超时不是旧录音已经停止的证据。租约私密token不出现在其他窗口的只读视图。

Realtime支持本项目内列聊天、读最近进展、提议创建任务、向明确聊天跟进及切换
语音目标。列举最多50项，读取最多8条近期消息且标记为非可信参考。创建、跟进、
目标切换均先显示冻结目标和正文的本机审阅卡，人工批准才产生写入。运行中目标
采用单次消息队列提交，拒绝高于原语音权限上限的运行和未保存文件草稿；full access
语音降至workspace-write，read-only不提升。未知写入保留请求ID和目标供核对，不盲重放。
切目标保留物理连接和既有音频会话上下文，但不会复制原聊天的native历史或授权；
自有任务仍运行时须先等其结束或明确打断。语音恢复文字单独按绑定聊天目录持久化，
不覆盖另一聊天的输入草稿。

## MCP App设备与远程会话

设备App使用按view/代次分配的独立 `nexus-mcp-<generation>.localhost` 来源。
preload登记仅接受可信本地主frame，主进程从自己的后端重新核对精确view、digest、
代次、到期时间和已批准能力，每次设备请求再核对。缓存permissionCheck不直接授予
子frame设备；允许的Blob子frame仍受同源和逐能力审批。设备来源不含Workbench API
或凭据；隐藏/换scope注销，其他窗口的同App视图不受影响。打包器提供相机、麦克风、
位置用途说明和签名entitlement；声明不会自动批准设备。真实系统设备/TCC仍须安装版现场验收。

远程连接支持严格SSH主机密钥、显式ProxyJump、默认隔离SSH配置以及用户明确开启
的现有SSH配置。后者可能执行用户自己的ProxyCommand/Match exec；界面需先审阅。
远程代理按代次派生独立 `nexus-remote-<SHA256前32位>.localhost` 主机名，仍仅监听127.0.0.1；
浏览器授权cookie为精确host-only，不向普通127/localhost或其他代次发送，所有代理响应
强制no-referrer并校验精确Host/Origin。远程窗口按主机UUID、连接代次、私密令牌和短期
票据绑定，转发HTTP/SSE与WebSocket；
断开关闭所属隧道和连接，远程草稿未刷新不能静默换目标。既有字面loopback HTTP
端口转发可接入，非loopback必须HTTPS。自动部署包与收据流程见远程面板和runtime.md。

跨主机聊天交接先预览，再将Git历史、暂存/未暂存补丁、未跟踪文件和自包含官方
rollout复制到目标已登记项目的新目录，通过官方ThreadFork导入历史。源目录/聊天
保留供恢复；未迁移模型/SSH配置、应用工具授权和额外目录授权。用户确认会传输Git
历史与聊天正文中原本包含的文本。native历史若含无法移植的本机图片/文件依赖会拒绝。
当前payload15MB、Git bundle4MB、rollout6MB、补丁合计2MB；拒绝子模块、符号链接和
已有目标目录。次级项目目录需在目标重新登记授权。请求失联保留操作收据和源锁，
只能查询同原目标及内容摘要，不重复创建；明确查到远端原操作不存在后才允许记录
人工核对解除源锁。外部真实主机、代理、签名和供应商兼容性仍需现场联调。

针对上述边界的定向入口：`desktop/tests/shortcuts.test.cjs`、
`mcp-device-grants.test.cjs`、`voice-owner.test.cjs`、`companion.test.cjs`；
真实Electron入口为 `mcp-devices-electron.cjs`、`companion-electron.cjs`、
`voice-lease-electron.cjs` 和主 `electron.cjs`。语音协议注入测试位于
`web/tests/voice-realtime.cjs`、`voice-tasks.cjs`，真实浏览器双WebRTC与原聊天工具链
位于 `voice-realtime-browser.cjs`。这些均使用临时数据、合成音频和假服务，不能替代
真实付费供应商、物理设备或用户SSH验收；统一测试选择见testing.md。
