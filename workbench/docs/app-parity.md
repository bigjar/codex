# App 功能对齐契约

0.6.16“变更”界面的当前范围见[runtime](runtime.md#变更界面与仓库范围0616)；原版REA依据、真实安装验收及尚未验证的运行时等价边界见[交付报告](../analysis/git-review-parity-20261104/report.md)。

当前实现入口，2026-10-31。与 `runtime.md` 原有内核、审批、预算、证据和恢复契约一同
适用。这里描述受支持的范围；运行验收与尚未关闭的差距见 `migration.md`、`testing.md`
以及[UI实施报告](../analysis/ui-interactions-20261030/report.md)与[本地能力报告](../analysis/local-gaps-20261030/report.md)。原差距审计保留为当时基线，不再表示
当前源码缺项。

[0.3.0复审](../analysis/codex-gap-0.3-20261029/report.md)与[0.4.0交付](../analysis/app-parity-remaining-20261029/report.md)保留历史基线；0.5.0支持范围见下文，统一发行/验证状态由当前实施报告维护。

0.6的UI实施见[当前计划](plans/ui-interactions-20261030.md)，0.5本地能力见[历史计划](plans/local-gaps-20261030.md)。下文记录当前源码支持范围，计划及测试日志另行记录完成和发行状态，不把源码实现等同安装包验收。

0.3.0已完成统一源码构建、macOS arm64打包和实际安装路径的最小PATH/隔离资料Electron验收；0.2.0保留为回退包。完整默认Rust310项、独立原生运行库8项、协议15项及54组Web地图均已实际验证；Web按32+21+1分段，首次失败和fixture准备修复记录保留，不能表述为整入口一次成功。精确交付身份与验证范围见实施报告。

## 权限模式与额外授权（0.6.5）

“完全访问”启用前明确确认，启用后普通本地命令、文件修改及本地Hook命令不再逐次审批，命令使用关闭的沙箱。“请求批准”对应工作区模式：项目内普通文件修改、命令和检查自动执行，受限命令使用真正的OS文件/网络沙箱并支持shell。原生设备、外部服务、插件模型检查和工作区模式的插件Hook命令继续使用各自授权，不将本地执行模式当成外部服务许可。

额外目录/普通文件按只读或读写请求，网络按需请求；权限卡展示实际canonical路径及读写级别，由用户选择本轮或本聊天有效。获批权限共同用于命令、原生文件工具、PTC和主运行的子智能体；只读授权不授予写入，其他聊天、分叉或不同项目/工作树作用域不继承。本轮结束后撤销其临时权限，依赖它的命令停止；本聊天授权跨轮次保留在内存中，重启不保留。任务设置中可查看并撤销本聊天额外权限，撤销停止依赖权限的命令，也使尚未完成的授权请求失效。审批前后校验路径及完整项目作用域，替换目录不继承旧授权。受限文件工具继续保护内部数据、敏感路径及版本/CAS；UI编辑器/产物面板继续使用其项目作用域。

显式单命令升级须另行批准，仅改变该命令的实际执行权限，后续普通命令继续受原沙箱限制；不会把一次越界审批变成整个聊天的完全访问。只读模式保留不运行命令/修改文件的现有工具上限。模型问答和页面内容均不构成新增授权。wire合同见[runtime](runtime.md#权限预设与实际授权065)，原版静态证据及0.6.4故障基线见[复审记录](../analysis/permission-semantics-20261031/report.json)；0.6.5交付状态以migration.md与实施记录为准。

## 文件面板（0.6.4）

按用户截图及当前原版静态资源重做文件工作区：同一层文件标签、根路径/祖先面包屑、中央打开文件空态、右侧目录树、文件筛选及独立树显隐/全文搜索。树初宽250px，最小200px，最大面板宽60%；窄面板使用可收起的右侧覆盖树，选择文件后回到编辑。树显隐保留展开、筛选和滚动状态；空文件页主动打开树。有Git变更时显示真实状态颜色、已更改/所有文件分组及所有更改入口；删除文件打开当前scope的Git差异。

Codex App 26.1106.51428 的标签组件在 `961657.80cc563d2f.js` 中为激活按钮和尾部操作设置 `no-drag`，并按面板和标签 ID 激活。NEXUS 内容顶栏沿用其 32px 标签高度、紧凑的图标和文字间距及单层选中底色，配色与字体取自当前外观设置。REA 静态证据 `ev_285cef61f9de0030d8171435daa3cd2ae6118528030569bdd4316da74f7c08b7`。

单击预览替换干净的预览页，双击或编辑后固定；顶部支持文件选择、键盘切换、拖动排序、固定、关闭及关闭其他/右侧文件。关闭已修改文件须确认丢弃；关闭整个文件面板沿既有规则保留私有草稿。CodeMirror按scope及打开文件保存EditorState，跨文件和产物视图保留撤销历史；复用状态时重装当前回调/可编辑配置，关闭文件后清理对应状态。快速文件读取按代次忽略迟到结果。新建、刷新、TeX和外部编辑器移入菜单，保留既有保存/CAS、选区快照与产物恢复。

全文搜索采用既有模态对话框样式，支持文本、文件掩码、100匹配行、上下键/Enter打开并定位到行。原版静态代码只确认find-in-files派发及语言合同，未恢复其原生容器布局，因此不声称该对话框与原版逐像素等价。搜索范围/限制以[runtime](runtime.md#文件面板只读搜索064)为准；静态证据和本轮验收见[文件面板报告](../analysis/file-panel-20261030/report.md)。

## 终端显示（0.6.3）

终端自行管理字体和网格测量；默认明确回退到Menlo等系统等宽字体，避免Chromium把单独的`ui-monospace`解释成比例字体后按W宽度填格。默认14px、1.25行高，主题切换更新ANSI调色板和背景，字体变化重新拟合并同步PTY行列。全局代码字体CSS不再覆盖xterm的测量设置。

底部使用独立终端标签栏：新建紧随标签、右侧最大化/恢复与隐藏。最大化保留PTY、普通面板高度和草稿，并暂停隐藏内容区的可见性；打开内容入口时恢复。标签读取真实OSC标题，空标题回退Shell序号，保留路径提示和重停靠缓存。主机、工作目录、conda与Git提示符仍由用户Shell产生，不修改用户启动文件。测试及发行状态见[终端报告](../analysis/terminal-appearance-20261030/report.md)。

## 标题栏与聊天上下文（0.6.2）

整窗使用 44px 顶栏。macOS 窗口按钮右侧排列后退、前进和侧栏控制，聊天标题旁使用文件夹图标。右侧排列更多、聊天上下文和内容面板开关。右上角开关在没有标签时直接创建「新标签页」，收起后恢复同一项目与聊天上次选中的标签。标签栏的加号始终创建独立的新标签页。展开时文件标签与聊天标题共用顶栏及主题底色，标签区保留新建和收起入口。空白可拖动窗口，按钮可直接点击。后退和前进在当前窗口已访问的聊天、项目、管理页及设置之间切换，切换前等待草稿写入。

Codex App 26.1106.51428 的 `961657.80cc563d2f.js` 提供主标题与内容标签的顶栏槽位，`596268.298ae6627e.js` 按标签状态切换侧面板，`92243.7ae2a0b971.js` 接收后退和前进命令并移动路由历史。原版 `08001bfedda8.css` 定义主题底色混合、分栏和拖动区域。NEXUS 用自身的页面状态实现窗口历史，并以参考截图校准深色顶栏。REA 静态证据 `ev_8c415093182d9374db756c17c877e6db62c0dc3d572c701b3bfc87c29eec5208`、`ev_0bcfb1ec6f0d643e6f29c533927df6093022a19703a55da3aeed7b051cc628da`。

新标签页在同一个内容面板显示地址栏和工具入口。变更、文件和插件 App 打开既有面板，终端沿用停靠设置。提交网址或搜索词才调用内置浏览器，已有网页保留为浏览器标签。推荐来自当前项目与聊天近期浏览过的内置浏览器页面。Codex App 26.1106.51428 的 `602117.23717259b2.js`、`739301.37a39f26d6.js` 和 `929999.5babc10e55.js` 分别提供顶栏入口、新标签页与恢复状态、地址栏交互。REA 状态证据 `ev_867454f392f2c4a6207b014b857b6db4c9bb780f47f986195aecd1917f40722a`。

卡片显示当前项目、Git变更、当前聊天的子智能体及结构化来源。完成状态仅依据明确终态，不以工具或模型调用成功推断。来源来自附件快照及已记录的插件、连接器证据；查看全部按50项增量展示，附件可预览，添加来源进入输入框既有菜单，文件草稿阻止添加时明确禁用。关闭卡片时不扫描聊天事件，切换scope重建，迟到统计失效。支持外点、Escape、焦点归还、窄屏边界及附件模态预览。统计范围见[runtime](runtime.md#聊天上下文只读统计062)，本轮验收见[报告](../analysis/header-interactions-20261030/report.md)。用户截图是视觉参考，DOM触发不代替原生鼠标验收。

## UI入口与状态保持（0.6，历史结构）

主聊天常驻侧栏/项目与聊天标题、终端/内容面板开关及更多操作。更多菜单可打开内容标签、任务设置、运行记录、会话操作、远程交接、项目目录、本地环境、浏览器、桌面和运行轨迹。聊天工具对话框按主题导航，关闭和切换主题保留已访问表单；项目或聊天切换仍使用既有scope与草稿屏障，不复用错误scope。

输入框保留项目上下文、正文、添加内容、权限、持续语音、已配置模型和发送/停止。添加内容承接本机附件、项目文件、语音与图片和插件引用；运行中附件仍可用于排队/引导。模型菜单选择已配置模型，供应商接口/密钥继续通过原模型配置对话框管理。PTC/原生工具执行方式及预算等高级运行选项从任务设置进入。

设置为独立页面，提供返回聊天和搜索，分为常规、外观、模型、个性化、计算机历史、外部编辑器、键盘快捷键、语音与图片、远程主机、桌面与窗口、输入预测、本地用量、更新。新分类沿用已验证的general-settings路径及section查询参数，个性化保留既有路径；不扩大原生可信路由。访问过的面板保留表单，记忆和本地用量重新进入时读取当前数据。

公共操作菜单提供方向键/Home/End、Escape关闭和焦点归还、外点关闭和互斥展开；聊天工具/侧栏整理使用原生模态对话框，忙碌期间不丢弃操作。内容标签菜单同样支持键盘。内容面板隐藏/恢复保留原CodeMirror节点及未保存内容。持续语音在聊天外页面保留状态与停止入口；关闭语音控制面板不停止原聊天的会话。临时媒体录音离开媒体工具时停止设备与计时，回执及字段保留。

此交互结构参考已固定原版ASAR的标题栏、标签启动器、输入框和菜单模块；本地分类为项目设计选择。原版窗口受Computer Use工具限制，尚未逐像素及原版运行时全路径核验，不能将本节解读为完全等价。证据及实际回归见[UI报告](../analysis/ui-interactions-20261030/report.md)。

## 多目录项目与本地环境

项目以旧 `path` 作为主目录，并保存最多12个稳定ID的 `folders`。增加、移除或切换目录须审核，后端固定canonical身份；文件工具、list/glob/search/grep、原生命令沙箱、编辑器和产物共同解析 `@root/<id>/相对路径`。附加目录在工作树之间共享。AGENTS、Skills、Git/worktree和环境仅从主目录发现；切换主目录后开始新聊天，原历史保留。运行/收尾/后台命令和草稿屏障检查所有授权目录的重叠，不能通过另一项目绕过忙碌检查。

已完成后台任务保留输出与回执，但不再占用目录；删除它的旧目录不会阻塞无关项目重新审核目录。未完成任务仍须解析并检查完整目录授权，不能用失效目录绕过忙碌限制。

`POST /api/runtime/projects/projectless` 仅由宿主创建派生UUID下的私有scratch；普通项目接口不能授权数据目录例外。无项目聊天不继承默认项目配置/目录，拒绝FullAccess及Git worktree。`POST /api/threads` 可创建尚无模型输入的同scope聊天；首次提交再确定标题。

主目录 `.codex/environments/environment.toml` 支持版本1/name/setup/cleanup、darwin/linux/win32平台脚本及具名actions。scope下 `GET/PUT /dev/environment` 使用root和文件SHA/CAS，损坏文件可明确修复；保存撤销自动信任。`POST /trust` 仅将审核的source+SHA绑定自动setup，新工作树执行一次；源变化不继承信任。`POST /run` 执行setup/cleanup/action，保留owned job、日志、停止、幂等request与unknown回执。setup/cleanup限120秒，action限1800秒，使用现有文件/网络沙箱。没有TOML时保留旧 `.agent-project.json.setup`。环境草稿按项目/主目录持久化并参与退出保护。

## Git 与工作树恢复

工作树的创建基线和当前 HEAD 分开核对，合法新提交不再阻止管理。私有恢复快照用临时
Git index 捕获当前 HEAD、tracked 文件及非 ignored untracked；真实暂存区不被预览改写。
拒绝 gitlinks、嵌套仓库、路径重定向和纳入工作区的未忽略宿主数据。存在忽略文件时拒绝
归档，用户须先另行保存。不会自动保存被忽略文件或擅自删除用户文件。

`GET /api/runtime/worktrees/{id}` 返回当前预览及 recovery digest；POST 原入口 action
`archive`/`restore` 需 digest 和 operation_id。归档前创建有父提交的恢复 commit、持久
`refs/nexus/worktree-snapshots/` 引用和操作回执，再移除已核对的托管 checkout。恢复
要求原路径不存在、仓库 common_dir/恢复引用匹配；以 detached HEAD 恢复原路径并重建
托管关联。恢复后的原脏文件进入快照提交，原 staging 状态不恢复为 dirty index。

会话 workflow 的 handoff 请求可增加 `transfer_changes:true`。预览同时绑定整个源仓库
的 HEAD/index/working tree 与干净目标；分别传输 staged、unstaged patch，包含非 ignored
未跟踪文件。每次建立 `refs/nexus/handoff/` 下可恢复的 staging/working-tree commits；
官方 fork 完成、目标状态复核后才清理源修改。遇到后续外部编辑不清源；可复用已关联且
身份匹配的干净 checkout。此操作影响整个 Git checkout，即使项目 cwd 在子目录。

Git 交付位于 `/api/runtime/projects/{project}/dev/git/delivery`：POST `/preview` 接受
action `commit|branch|checkout|push` 与精确 root，执行 POST 原入口另需 digest、reviewed
和 operation_id。commit 只提交已暂存内容，默认本次禁用签名；`sign:true` 的预览包含
签名程序配置，确认后才调用。branch 建立并切换分支；checkout 要求干净；push 只推
HEAD 到已配置、单一推送地址的目标分支，不强推。不会自动暂存或后台推送。

所有相关仓库操作核对整个 checkout 的活跃 run、收尾 context、PTY 与后台命令，拒绝
用另一个子目录项目绕过；Git/worktree/workflow 的 executing/unknown 回执共同阻止新操作。
completed 请求保持幂等，未知结果不能自动重试。Git POST `/resolve` 需 observed_head、
reviewed、人工核对 note；工作树 action `reconcile` 也要求现场核对，只确认回执，绝不
重新执行原操作。Git 预览和快照关闭 repo hooks、fsmonitor、clean/smudge/process filters、
textconv 和 external diff；显式签名或真实 push 的外部程序另按所核对请求运行。

## 桌面注意力、发行与远程窗口

`GET /api/runtime/attention` 只返回任务状态/聊天标题、待审批/提问和计划通知定位，
不返回正文。桌面启动先建立已有事项基线，之后每5秒轮询、按稳定ID去重；可设置
never/background/always 与审批、问题分类。点击系统通知进入对应聊天。
`nexus://threads/{id}` 只接受有效ID，通过已存在的单实例定位；不接受任意本机文件URL。

设置页提供更新源和检查/安装入口。更新源须为无凭据HTTPS；开发与ad-hoc包不启用
自动更新。Developer ID 安装版通过 Electron autoUpdater 下载，只有 ready 状态可安装；
检查错误不能报告为最新。安装前须完成本地和远程窗口的草稿flush，再停止被监督后端。
尚无正式签名证书、更新feed或线上更新结果时，不宣称正式分发已验收。

`WORKBENCH_SIGN_IDENTITY` 默认 `-`，正式签名须为 Developer ID Application；
`WORKBENCH_NOTARY_PROFILE` 为本机Keychain已配置profile名称。打包入口可签名、公证、
staple和核验，不读取/传输私钥内容。构建清单绑定当前dirty源码摘要、Web所有资源、Rust
宿主、可选JS host、浏览器服务/锁文件、runtime配置、原生helper和app.asar。它证明随包
字节身份，不能替代业务/TCC/供应商验收。当前打包入口仍只验证 macOS arm64。
`build.sh`在构建前后核对同一限定产品输入摘要，写出`build-receipt.json`绑定编译版本、
profile、内核/Web/浏览器/helper/可选JS实际输出。打包前重新核对该回执与当前源码和
输出，拒绝把旧开发二进制标记为新源码；最终清单同时保留编译回执和签名后的包摘要。
它是可信本机构建流程的来源记录，不是第三方可重现构建或编译器远端证明。

远程工作区使用独立窗口和整站代理，模型、工具、审批、文件与终端都由远端 Workbench
负责。桌面仅接受当前后端登记的 profile/host UUID/generation/loopback origin；每代独立
非持久 partition、无preload/Node桥接。权限限定主frame及精确origin，仅显式音频请求可用；
跨源子frame不能继承。关闭前flush所有编辑草稿，未保存富产物阻止退出；关闭后只断开
原generation，不影响已替换的新连接。退出flush期间再次关闭窗口也不能绕过保护。
若远端已断开而无法flush，默认保留窗口；用户须先复制/下载内容，再明确选择已另存后
关闭，避免永久失效generation让窗口无法退出。该选择不向远端写入或重放请求。

自定义快捷键支持命令/按键搜索、重绑、OS占用冲突回退和重置；冲突按实际修饰键比较，Command/Super视为Meta，CommandOrControl按平台展开，同时保留用户配置字符串。quick/voice/appshot为全局命令，new/search/terminal在应用内生效。全局Appshot可选当前/新/quick目的地。无项目聊天、快捷窗口和聊天pop-out使用可信主frame、受控preload、独立窗口选择状态和退出草稿保护；最多8个附加聊天窗，可置顶。独立窗口不等同第一方ChatGPT账号会话。

## 搜索来源

`web_search` 保留原查询工具入口，使用结构化结果(title/url/snippet/source_id)而不是
整页标签剥离。支持数量、地区、freshness与allowed_domains过滤，解码结果跳转地址、
去重，限制响应体2MB。日期新鲜度为搜索引擎提示，未独立校验每条发布日期。
`web_fetch` 抽取可读DOM文本，排除script/style/template，返回title、最终URL、时间、
内容摘要hash与截断标识。网页内容仍为不可信数据；不提供第一方检索索引或付费搜索服务等价承诺。

另有`web_image_search`及BrowserPanel公开图片入口，查询固定Wikimedia Commons的
JPEG/PNG集合，最多8项，保留作者、许可、来源URL及内容版本。只有明确查询才联网；
预览另行读取固定允许来源的缩略图，经尺寸/内容核验后成为当前Scope的不可变附件。
供应商模型key不发送给索引，网页元数据仍不可信。Commons覆盖范围不等于全网或
第一方图片索引；实际公开服务可用性与许可适用性不由合成传输fixture证明。

## MCP stdio 关闭

显式shutdown必须等到拥有的直接子进程已wait/reap才返回。官方local transport与
process handle共享Child及关闭gate，并发/重复/中途取消的关闭不会提早声称完成。
Unix在持有未reap子进程PID的期间执行组TERM/grace/KILL，避免遗留裸PGID延时线程。
普通Drop仍为退出兜底，不能当作显式关闭完成的证据。窄补丁只改stdio进程寿命，
不改变MCP授权、协议、工具结果或外部未知效果语义。

## Typed project artifacts

All routes are under `/api/runtime/projects/{project}/dev`, with `thread_id` in query/body to resolve the current project/worktree Scope. Read paths are project-relative and use the existing protected-path policy. Mutation requests require the exact `root`, current source `version` (SHA-256), and an idle writable scope; stale content is rejected. Files are rechecked before atomic replacement; write symlinks are rejected.

- `GET /artifacts?path=...` returns kind/name/path/root/version/mime_type/size/editable/notice, immutable original bytes as base64 `data`, typed text `parts`, and format-specific rows/sections/content.
- `PUT /artifacts` accepts `{thread_id,root,path,version,content?,parts?,style_edits?,operations?}`; operations is a typed array of at most64. Edited XML members retain all other ZIP members; current UI retains conflicting drafts instead of overwriting changed sources.
- `POST /artifacts/export` accepts `{thread_id,root,path,version,target}` and creates a new `.txt`/`.md` extracted-text file, without overwriting an existing destination.

Maximum file size is 5,000,000 bytes. PDF extraction is bounded to 200 pages; selected Office XML parts 8 MB, ZIP expanded total 64 MB, 3,000 entries, 10,000 parts; extracted text is bounded to 1 MB. CSV/TSV are bounded to 5,000 rows/256 columns. Office XML DTD/entity declarations are rejected.

PDF uses pdf-extract and local PDF.js worker/canvas for real paging/zoom. PDF is read-only, without OCR; CMaps/fonts/WASM are local `/pdf-assets/` resources. Images and binary Office inputs are never generic UTF-8. PDF TextLayer supports selected text/rectangles and page/version anchors; optional rendered-region snapshots are frozen attachments, never silent screen capture. IPYNB v4 previews saved PNG/JPEG, Markdown, HTML, errors and execution counts (max1,000cells/100outputs per cell/1,000total/4MB); source edits clear edited code outputs/count. No notebook kernel executes. HTML/HTM and notebook HTML use GET `/artifacts/html-preview?path&version[&cell&output]`, frozen SHA, opaque sandbox scripts and independent CSP denying network/host APIs/frames/forms. HTML source/preview and selected-DOM annotations remain untrusted references, not authorization. Generated supported files may auto-open under a default-on preference without discarding dirty drafts.

XLSX/CSV/TSV now expose actual coordinates, sheets, cells, formula bar and computed values/errors through native IronCalc0.9.1. Draft calculation (`POST /artifacts/calculate`) does not write project files; version-checked save inserts new XLSX cells, recalculates supported formula caches across sheets and preserves unrelated OOXML/styles. Limits: 50 sheets, 10,000 used cells, 1,000 formulas, 5,000 rows/256 columns; cell input100KB/formula4,000B/depth64/aggregate reference area500,000. A bounded function allowlist rejects external workbooks, dynamic references, full rows/columns, arrays and string amplification. Shared/array formula XML is retained with unsupported evaluation disclosed. XLSX supports add/rename/delete_sheet, format_range, add/delete_chart with native bar/line/pie/area/scatter, 2–201rows/2–9columns. All saves recalculate allowed formulas, rewrite references and refresh native chart caches. Pivots, all Excel functions and exact Excel equivalence remain outside this bounded editor.

DOCX supports paragraphs/tables/run styles, font_family and insertion of paragraphs/images/charts. PPTX supports add/delete/move slides (max200), native text/image/chart objects, frame/fill/order, deletion and speaker notes. Blank/title/title-body/two-column layouts and same-canvas PPTX template import (<=2MB) retain package-local resources/masters. Nested group geometry uses affine off/ext/chOff/chExt, scale, rotation and flips; rendering retains the full transform, and frame edits inverse-map the global bounding box into the original local geometry. Non-unique inversions (including applicable45° cases) and damaged geometry refuse frame edits in UI and backend; supported fill/delete/same-parent layer operations remain available. Empty/duplicate object IDs refuse structural operations. PNG/JPEG insertion is <=2MB/8192edge/16Mpixels. Bold/italic/underline/font size/family/RGB/alignment modify original OOXML while retaining unrelated resources. Optional genuine LibreOffice26.8.1 renders saved DOCX/PPTX/XLSX to actual PDF layout without saving its rewrite back to the source. Macros/ActiveX are rejected; the private profile disables Python/automation/network. Private render snapshots replace only correctly namespaced/UUID-bound slidenum and datetimeFigureOut PPT fields with their single saved text run, without evaluation; the source remains unchanged and receipts disclose frozen_presentation_fields/render_input_version. Passive native chart loading is enabled only after the resulting frozen package passes strict internal-relationship/namespace and XML/image eligibility; fields/PI, DDE/OLE, external relations, embedded subpackages or opaque resources retain stricter DisableActiveContent. Font/feature differences from Microsoft Office remain.

TeX supports new scoped project/main.tex creation, deterministic main selection, explicit dependency preparation, offline compile, diagnostics/PDF, cancellation and owned shutdown. Frozen supported inputs are bounded to1,000files/20MB total/5MB each, excluding protected/hidden/link paths. Genuine Tectonic0.17.0 runs `--only-cached --untrusted` in a deny-default file/network sandbox, without shell escape. Setup warms only generic article/math resources; missing packages/fonts produce real diagnostics, never silent networking or source submission.

Native tools install only after reviewed setup into private `app.data/artifact-tools/`; they do not depend on this repository or a developer workspace-runtime path. Official archive/binary identities are verified; setup/render/compile use scoped idempotent jobs and preserve unknown interrupted outcomes. Office installer mounts an exact private read-only image, copies the unmodified bundle and detaches only its owned mount. A cold interrupted setup permits explicit reviewed cleanup only after `hdiutil info -plist` matches both image identity and mountpoint; absent mount is an idempotent no-op. It never repeats installation or unmounts other volumes. Status exposes compact historical job receipts.

Entry families are `/artifacts/latex/{status,project,create,main,setup,compile,jobs/:id,jobs/:id/cancel}` and `/artifacts/office/{status,setup,render,jobs/:id,jobs/:id/cancel,jobs/:id/cleanup}` under the same scoped dev prefix. Mutation bodies bind current root, source/main selection digest, reviewed and request_id as applicable. Native jobs have isolated env/stdin, bounded logs/deadlines and an owned process limit of2. macOS arm64 native execution was tested; equivalent Linux/Windows restricted executors are not implemented, and x86_64 assets are not execution-verified.

Local immutable version history is project/root/path bound and includes actor chat/time. Before/after candidates are captured, confirmed saves labeled, unconfirmed candidates distinguished; bounded retention is64versions/320MB. `/artifacts/history` lists versions, `/:id` reads one and `/:id/restore` requires reviewed plus current source SHA. Unsaved UI drafts block restore. Same-source conflict detection/history is distinct from simultaneous CRDT merge. Opt-in `/artifacts/sessions` local sharing retains Yrs text CRDT and multi-value cells, adding a separate typed object-operation journal with per-object/collection multi-value candidates; sync and preview never write the source. It is not a cloud account/remote collaboration service.

Model `artifact_open` and writable `artifact_edit` use the normal dispatch approval, Scope, run budget/evidence and observed-version checks; typed editing never uses the developer panel's idle-only bypass. Reads omit raw binary/layout and paginate structure/text with Unicode character offsets; edit requires an earlier open of exactly the current version. `edit_restore` checks its confirmed edit receipt, original snapshot retention and unchanged after-hash. Reads expose object_operations_version:1, operation signatures and stable entity IDs; writable operations use the same native editor. Model insert_image may bind a current-scope immutable attachment_id (history preview alone cannot grant reuse), keeping image bytes out of model arguments/evidence. Actual dispatch/approval and negative scope/version fixtures are required; parser-only tests are not substituted for this evidence.

Shared-session API is authenticated POST-only: `/artifacts/sessions` joins after reviewed, clean personal draft and exact source version; `/:id/{sync,preview,commit,leave,close,reconcile}` binds current root, actor chat and revocable member token in the body, never URL. Text updates are bounded to128KB and CRDT snapshots4MB; spreadsheet multi-value conflicts need an explicit selection. Sync does not write project files. Commit requires reviewed, exact shared revision/base source SHA and writable scope; external changes refuse overwrite. Cold committing/unknown requires actual-source reconciliation and never automatic write replay. Sync adds objects:[{id,operation?,seen,known_revision,key?,action?:adopt|merge|discard,candidate?}]; response.objects contains supported/entries/candidates/registers/notice and candidate.needs_review. Preview requires exact revision and returns draft_artifact/source_written:false from the real OOXML editor. Independent objects merge in stable order, competing candidates require explicit adopt/merge/discard; destructive operations with later text/cell/object edits require renewed review. Limits:64entries/512candidates/8branches per key/12MB service snapshot/8MB IndexedDB queue. New entities require save/rejoin before stable-ID edits. Offline object queues remain exportable; discarding them is explicit and leaves text/cell queues intact. These local windows share host data/authority, not cross-account cloud permissions.

Rich-artifact personal drafts use private host CAS persistence under `/dev/artifact-drafts` and `/file`, bound to project/thread/canonical root/path and source SHA. Text, cells, style and object-operation drafts survive cold restart; sessionStorage is only an immediate backup. Revision conflicts, source changes and failed persistence preserve the draft rather than overwrite it. Explicit discard leaves a revision tombstone against stale resurrection. A successful close flush saves only the private buffer; unavailable/conflicting storage blocks close. Recovery lists default to the current root; opt-in `include_prior_roots=1` lists prior private buffers for the same project/thread. `draft_root` selects a prior snapshot for GET/export or CAS DELETE with exact current root; prior-root PUT and live source reads are refused. Removed/revoked source paths have the same export/discard-only exception. Standard FileEditor/composer durable drafts share the close registry. No close flush automatically writes project source files.

## 外部编辑器与文件处理器

可信桌面桥 `desktop:editors` 支持本机已知编辑器、用户审核的可执行文件/argv模板、项目偏好和行列跳转。配置有修订CAS；命令固定绝对路径及SHA，每次准备/执行再次核对；直接spawn且不经过shell，进程环境不带模型key或桌面token。`GET /dev/editor-target?path&thread_id&line&column&expected_root&expected_project_fingerprint` 在当前Scope内解析文件/目录与inode身份；必需的期望根和完整目录授权指纹来自已显示文件/目录的GET响应，变化要求刷新。支持内部编辑器大小限制之外的文件，不读取正文。脏文件与忙scope拒绝打开以免丢失编辑。

SSH编辑器仅允许显式声明支持SSH的 `json_stdin` 处理器。固定 `/api/remote-hosts/:id/editor-target[s]` 绑定profile修订、host UUID与connection generation，返回经过远端Scope验证的路径或项目/聊天元数据及公开host/user/port；选择目标先读取固定target元数据，再按同一root/授权指纹准备，不提供token、私钥或ProxyCommand。原生窗口只接受受信主frame桥。launch operation_id和持久launch_epoch先认领，冷在途标unknown，仅检查/人工核对，不自动再次启动编辑器。清已确认历史会轮换epoch，缺回执的旧请求不能重放；未知回执保留。此入口不保证第三方编辑器自身的SSH插件已安装。

## Attachments and selected context

Same dev prefix:

- `POST /attachments` receives `{files:[{name,data(base64)}]}`. Project file routes may also create verified scoped snapshots through existing upload helpers.
- `GET /attachments/{id}` provides typed immutable preview; `GET /attachments/{id}/metadata` returns metadata without rereading the mutable original source.
- `POST /attachments/selection` receives `{path,version,start_line,end_line}` and validates SHA against actual scoped UTF-8 source, then freezes 1-based inclusive whole lines (at most 5,000). Metadata records `source.kind=project_selection`, path/version/start_line/end_line. Later file edits do not change the snapshot.
- `POST /attachments/cleanup` with exact root previews candidates. Adding `confirm:true` deletes only scoped snapshots older than 30 days that have no attachment claim and no reference in persisted draft/user_input/run_request or any run. No automatic historical-evidence deletion.

Images remain max 2 MB each; ordinary text max 1 MB; typed documents max 5 MB, with combined attachment input max 5 MB and existing count limits. PDF/DOCX/XLSX/PPTX/CSV/TSV/IPYNB/TeX become `document` attachments. Model input is bounded extracted text with a notice, never binary bytes disguised as text. Composer drag/drop, file clipboard paste and line selection attach the same immutable snapshots and preserve normal authorization/scope checks. The frontend `nexus:attachments-added` event is consumed only by the active scoped composer.

## Local plugin packages

`POST /api/integrations/plugins` preserves existing `{manifest:...}` and catalog installs and additionally accepts `{package:{files:[{path,data(base64)}]}}`. Remote sources additionally use the explicitly reviewed acquisition contract below.

A package requires `.codex-plugin/plugin.json`, validates the official plugin manifest/skill metadata, and snapshots all accepted resources under private `plugins/packages/<digest>`. Limits: 500 files, total 5 MB, each file 2 MB. Absolute/traversal/backslash/duplicate paths, `.git`, `.env*`, auth.json and credentials.json are rejected before snapshot creation. Original content digests are checked again during native materialization; symlinks or tampered resources are rejected. Native materialization copies resource paths into the private native package and emits a controlled skills-only manifest; package hooks/MCP are not automatically activated by importing files.

Declared skills (default `skills`), inline/file/multiple hooks component JSON and MCP declarations (inline/file/`.mcp.json`) are supported. `${CLAUDE_PLUGIN_ROOT}` and `${PLUGIN_ROOT}` hook placeholders resolve to the immutable captured package. Hook definitions still need normal host trust/approval. MCP declarations are displayed as templates with header/token/environment values stripped and env key names retained; launch/credentials review is still required. One active MCP service per plugin remains the current limit; additional services require separate MCP plugin configurations.

Private ancillary resources now use the existing Workbench `skill` / native `wb_skill` tool with `{name,resource?}`. `resource` is relative to the selected skill directory, or an explicit `package:<relative>` path from the returned package resource index. Initial skill read appends that index and access instructions. Every read rechecks current Scope/root, skill/plugin enablement, confirmed integration lifecycle, captured vs current package digest/path/content, snapshot index digest, SKILL.md content, requested file size/SHA and no symlinks. Reads support NUL-free UTF-8 <=1 MB only and never execute scripts. Hidden configuration paths, credential filenames and manifest-declared MCP/hook configuration files are rejected; binary assets are listed as possible resources but their bytes are not exposed as text. All dispatcher evidence retains the existing skill call identity. The native provider callback accepts another package-contained resource id and forwards it through the same dispatcher gates.

Protocol boundary: the official Skills provider trait can read arbitrary resource ids, but upstream `skills.read` explicitly omits Custom source kinds from its tool authority selector. This is therefore a real Workbench skill resource bridge, not a claim that upstream `skills.read` supports Workbench Custom packages. No upstream protocol/ambient filesystem/execution permission was widened. Arbitrary ecosystem execution and a full external marketplace remain outside this feature.

## Reviewed plugin sources and native recovery

`/api/integrations/package-sources` lists local source snapshots, operations and installed fingerprints. POST `/preview` downloads an explicitly reviewed final HTTPS ZIP/TGZ (optional archive SHA256); no redirects, URL userinfo or inherited credentials. Literal loopback HTTP is limited to local services/tests. ZIP validates raw central entries before the library filename index, rejects duplicates/split/oversized archives, links/special files and protected/traversal paths; compressed5MB, per-member2MB, extracted5MB/500files, archive inventory1,000 entries. TGZ is also bounded and accepts only regular members.

Native marketplace local paths and separately selected Git/npm entries are parsed through the official marketplace policy for Product::Codex, retaining authentication/products/installation policy. Unavailable entries stay unavailable. Market names are unique legal host aliases, with original package names retained for review. npm supports explicit versions/tags and common SemVer ranges (partial, caret, tilde, comparator conjunction, OR, hyphen and x/wildcard), selects the highest matching published version from bounded metadata and verifies metadata name/version plus SHA512 tarball integrity. It never runs npm scripts. Git may use an explicitly reviewed archive (archive SHA only, `git_commit_verified:false`) or opt-in Git-object acquisition: isolated `/usr/bin/git` fetch/fsck, fixed commit and subdirectory tree, deterministic archive without checkout, hooks, credential helpers or inherited Git config. Object identity does not prove author signature. GitHub archive URLs remain available. POST `/:id/check` requires reviewed/source_digest, re-reads the recorded descriptor and returns unchanged or a new immutable preview; it never auto-installs an update. The previous snapshot remains intact. Arbitrary marketplace/ecosystem compatibility is not claimed.

GET `/:id/files` binds plugin_id/digest/path to the immutable indexed snapshot, rechecks size/SHA/no links and previews up to240,000 NUL-free UTF-8 characters; binary content has metadata only. Preview never executes files. POST `/:id/apply` requires reviewed, package digest, installed fingerprint/absent CAS and operation_id. Existing global/project switches and connector authorization are retained. The claimed source operation ID/digest is rechecked inside the native gate, so ordinary import/configure/delete cannot race past an unresolved source claim. Owned jobs survive client disconnect; same IDs never repeat installation, and unknown receipts cannot be bypassed with a new ID.

Native operation records retain private previous/desired snapshots, projected inventories, phase and digest; public records omit those private snapshots. Cold executing becomes unknown, without unlocking/replay. POST `/api/integrations/operations/:id/inspect` reads the private official catalog and actual cache version/content/enabled state, closes/reaps its process and returns bound observation evidence. Query failure is not no-effect. `/resolve` requires reviewed+observation_id, re-reads evidence and atomically adopts verified completion or confirms exact prior state. Repeating the same resolved request returns its receipt without another RPC. `/repair` only restores a known snapshot's original enabled state, or disables uncertain content while keeping the lock unknown; it never reissues install/uninstall. Missing legacy evidence permits inspection/quarantine but cannot invent completion. Source wrapper resolution is separate; explicit no-effect permits a fresh user-requested operation ID, never automatic retry.

## MCP Apps declaration network and external links

- `GET /api/mcp-apps/{id}/network-policy?project_id=...&thread_id=...` returns `{view_id,policy_digest,requested,approved}`.
- `POST` to the same path accepts `{project_id,thread_id,view_id,policy_digest,enabled,reviewed}`. Enabling requires reviewed=true; disabling does not. Grant digest binds view id, HTML SHA and normalized declaration. Reload/new HTML clears prior grant.
- `GET /api/mcp-apps/{id}/proxy?project_id=...&thread_id=...&view_id=...` returns trusted proxy HTML with exact response CSP and `Cache-Control:no-store`, after scope and connector authority checks.

Resource `_meta.ui.csp` supports connectDomains/resourceDomains/frameDomains/baseUriDomains, max16 canonical sources per list. WSS is accepted only for connect (loopback WS/HTTP permitted). Reviewed HTTPS/WSS subdomain wildcards require a registrable DNS base; PSL checks reject public/private suffix, IP, localhost and unknown-TLD wildcards. Paths, credentials, query/fragment, control characters and CSP injection are rejected. `_meta.ui.permissions` accepts standard empty presence markers camera/microphone/geolocation/clipboardWrite. Declarations never grant device access.

Default denies external network. After explicit review, resourceDomains permit script/style/img/font loading, connectDomains permit fetch/connect, and frameDomains permit declared frames. The outer and nested App stay opaque sandbox `allow-scripts` without same-origin or desktop/API credentials. CSP is `default-src 'none'; script-src 'unsafe-inline' <resources>; style-src 'unsafe-inline' <resources>; img-src data: <resources>; font-src data: <resources>; connect-src <connects or none>; frame-src blob: <frames>; object-src 'none'; form-action 'none'; base-uri 'none'`. Blob frame permission applies to this isolated proxy only, not the host page. ui/open-link accepts only validated credential-free http(s), displays a host-owned link, and waits for user click/reject; it does not automatically launch a browser. Already-loaded remote resource revocation cannot undo requests already sent.

Device permissions require a separate reviewed subset at POST `/:id/device-permissions`, bound to project/thread/view and the same HTML/declaration policy_digest. POST `/:id/device-view` creates a renderer-instance-specific service, GET `/device-status` rechecks its exact generation, and POST close stops that instance. Services bind only loopback, use `http://nexus-mcp-<generation UUID>.localhost:<port>` secure origins, allow no host API/credentials/cookies, expire within5minutes and cap at8. Only these separate origins receive same-origin sandbox and selected Permissions-Policy delegation; ordinary Apps remain opaque. Host authority is checked every250ms; hide/scope/navigation/expiry/reload/revocation unloads the iframe and closes/unregisters it. Electron grants require a trusted main-frame registration followed by fresh backend validation for every device request. Physical device and OS permission acceptance remain separate verification.

## Reviewed asynchronous hook context

`POST /api/runs/{run}/hook-jobs/{job}/context` accepts `{reviewed:true}`. Source run must have ended; job must be completed/failed with known effect, match scope/root, still pass the current plugin digest/trust Proof, and have result <=60 KB. It creates idempotent `hook_result_context` keyed to job, with status pending. It never reruns the hook or rewrites the already accepted input.

Before the next main-chat turn (not agents or special operation runs), `for_turn` takes only records created before that run, up to 8 entries/~64 KB. It revalidates Proof, marks revoked results revoked, and compare-and-puts pending->consumed bound to that run BEFORE provider submission. Data is labeled untrusted external reference, not instruction/authorization. A crash or unknown provider response therefore does not resend it automatically; this is at-most-once delivery, not a guarantee that the provider saw every claimed result.

## Model

- Saved settings add `variants` (max16, same provider/base/key with optional reasoning/context/output/image overrides) and default-false `agent_model_selection`. Empty/default fields preserve legacy private fingerprints. Per-run `model` selects only this catalog, fixed at start; runtime/options supplies safe catalog metadata. Explicit agent opt-in exposes model/reasoning choices through official delegation and validates every gateway request against the same catalog and effort enum. This is host configuration, not a discovered first-party model catalog or guarantee of vendor acceptance. All agents retain shared host permissions, approval and token budget.
- A plugin may retain legacy `connector_id` and add deduplicated `connector_ids` (max16). POST/DELETE `/api/integrations/plugins/:id/connections` requires reviewed and an idle/known lifecycle; deleting unlinks the service without deleting credentials. `/connections/:cid/...` configures/tests only a bound service. Active tools use distinct connector identities and revalidate each authorization. Legacy single-service hook fingerprints remain unchanged; multi-service bindings invalidate prior trust.


- `GET/PUT /api/model-settings` adds nullable optional `reasoning_effort`. Old settings without it deserialize to `None`; null clears. Accepted strings: `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `ultra`, `persistent`.
- Explicit settings project to Chat `reasoning_effort`, Responses `reasoning.effort` (preserving other reasoning fields), official app-server `model_reasoning_effort`. Unset leaves the previous request shape/default unchanged.
- UI supports provider/base URL/key, Chat/Responses, streaming/usage, images, token limits and reasoning. New `chat_output_tokens_field` explicitly selects `max_tokens` (old default) or `max_completion_tokens`. Main/subordinate gateways remove the other field and retain the same host-reserved total output ceiling; Responses keeps max_output_tokens. No model-name guessing or token-budget expansion.
- `GET /api/model-capabilities` only reads local state. POST `/check` requires reviewed, saved-configuration fingerprint, operation_id, selected1–6 features, output16–512 tokens and time1–30s per sample; overall90s/response256KB/one active check. POST `/:id/cancel` stops only that check. Endpoint/key come only from saved configuration, whose fingerprint includes private key identity and output-field selection; provider I/O holds no configuration lock and follows no redirects/proxy. Config changes cancel the old check and keep old results separate.
- Status is unknown/verified/rejected/error. Text/image/structured checks validate random nonce or generated digits, tools additionally require usable Chat id/type or Responses call_id and exact named nonce arguments without executing them; stream needs semantic deltas/SSE terminal order; reasoning needs configured effort and reported reasoning evidence. HTTP200 alone is unknown; authentication/rate failures are errors rather than unsupported. Verified describes one sample, not universal capability or billing compliance.
- Durable phase/receipt precedes I/O; owned jobs survive lost client responses, same ID never repeats a request, cancellation/timeout may still be charged and stays uncertain. UI has explicit target/budget/review/phase/cancel and does not probe on opening or auto-enable runtime flags. No real provider check has been run in this batch.

## 预测、外观与本地活动

输入预测跟随当前聊天的最新已完成回复。建议在空输入框内显示为灰字，Tab 接受为可编辑草稿，发送由用户单独触发。Nexus 通过现有供应商生成建议，运行和额度边界见[输入预测契约](runtime.md#输入预测)。

外观支持深浅/系统主题、颜色、界面/代码字体、本地显示名及受限JSON导入导出。`GET /api/runtime/activity` 从本机运行记录聚合次数、tokens、峰值、最长时长及最近30个活跃日，可保存活动卡；包含估算且不代表供应商账单，日期UTC。可选Mini/小猫默认关闭：浏览器使用页内浮层，Electron使用独立透明置顶窗口及固定assets/专用窄preload，仅接收运行/等待/失败计数；没有正文/凭据/任意API桥。命令仅显示、快捷聊天、语音和关闭，位置/模式本机保存。

## Search/sidebar

- `GET /api/threads/search?q=<text>&limit=50` -> `{matches:[{thread_id,snippet}],truncated}`. Sidebar debounces 200ms/aborts stale requests; matches historical visible user/assistant text in backend. Existing title filtering remains usable with fixture APIs.
- `GET /api/runtime/sidebar` -> `{revision:number,sort:'updated_at'|'manual',pinned_order:string[],project_order:string[],thread_order:string[],sections:string[],thread_sections:Record<string,string>}`.
- `PUT` submits full preferences with current `revision`; missing revision fails, concurrent revision returns 409. Optional command `rename_section:{from,to}` updates legacy project sections and prefs atomically; client also submits updated sections/thread_sections.
- Mixed pinned IDs use `project:<id>` / `thread:<id>`. Manual moves preserve unrelated IDs in saved ordering. UI manages custom sections, section ordering, chat movement, rename/delete, project/chat pinning and manual up/down controls.

## Messages/references

- History user/assistant records carry optional `run_id`. Copy uses original visible text. Edit/resend and regenerate invoke native workflow fork with `{action:'fork',isolation,before_run_id}` after preview + explicit reviewed confirmation; original thread/history/evidence/files remain intact.
- Retry sessionStorage journal records operationId/text and confirmed resultThread. Uncertain fork requests never auto-replay; explicit reconciliation reads workflow operation receipts. Confirmed fork can retry attachment preparation without creating a second fork.
- Before fork, exact immutable attachment bytes are read from scoped attachment preview. Images, text and document artifact.data snapshots become Files; re-upload to new chat mints new IDs. No old attachment IDs or original paths are reused. Office/PDF/IPYNB document snapshots are included.
- On preparation, select the fork and send once only after its scope renders. Navigation clears pending retry. Reload does not automatically restart a fork/send. Run transport uncertainty still uses existing durable client request machinery.
- Browser/Computer/Media onReference use `(text,attachments?:{id:string}[])`; Composer merges only current scope draft refs and deduplicates IDs with 5-attachment bound. Artifact `nexus:attachments-added` listener belongs only to AttachmentEditor. Media transcript adds draft text, never automatically sends.
- Desktop onOpenThread opens the requested chat through existing selection path.

## Terminal

- View cache key is JSON `[projectId,threadId,sessionId]`; it preserves the same Terminal/FitAddon/DOM, cursor selection, viewport, output sequence, finished marker and unknown input error when panels hide/reopen.
- At most 16 inactive cached views; active views not evicted. Explicit close dispatch disposes its matching cache. Hidden views resume from the saved sequence, avoiding duplicate output.

## 最多四个独立内容区域

v1 Scope布局兼容可选split，保留secondary/ratio/focus并增加有界others/focusedId/rowRatio/lowerRatio。最多四个不同route组成两行两列，底部终端仍独立；不会静默驱逐已有区域，同一route只有一个槽位所有者。焦点决定下一次标签切换替换哪个区域；收起区域保留原标签与草稿，关闭标签沿用真实文件/PTY关闭语义。

唯一FileEditor/CodeMirror与持久草稿、唯一review/browser/apps控制器使用稳定portal/DOM宿主；不同终端保留各自xterm/PTY、选区/滚动/seq。原生focusin跟随实际区域；行列比例支持键盘/拖动并按project+thread持久化。窄宽/矮高只显示焦点区域，恢复后保留原网格。支持的桌面Chromium在React mutation前将connected宿主moveBefore到稳定离屏transit，再于layout阶段放回最终槽位；仅在layout effect重排旧已删除slot是不够的。它用Element.moveBefore保留iframe浏览上下文及物理focus；旧浏览器降级append可能重载iframe，不承诺同等对象保留。

隐藏Browser停轮询/控制；隐藏Apps保留iframe对象，停列表轮询并拒绝新的host工具/context/message/open-link写请求，已有授权调用继续收尾回执。CSS隐藏不冻结第三方iframe自身脚本。多个文件标签仍共享唯一编辑控制器；最多四区不等于无限分区或多份互相竞争的文件草稿。真实0.3预验已覆盖四区、输入/DOM身份、零iframe导航、窄屏与focus、隐藏host写拒绝；统一source-identity的54组Web地图已分段执行，实际安装包也已通过生命周期验收。

## Git forge

- Scope prefix `/api/runtime/projects/:project/dev/forge/...`, `thread_id` query/body and current `root` for mutations. Dedicated private `<data>/forge-<sha(project)>.json` stores `{provider:'github'|'gitlab',api_base,repository,token}` with revision, project/root binding and redacted public Token metadata.
- HTTPS API endpoint required; HTTP allowed only loopback fixture/dev endpoint. GitHub official `https://api.github.com` may use GH_TOKEN/GITHUB_TOKEN fallback; enterprise/GitLab always require explicit project token. No credential forwarding on API redirects; no automatic external retry.
- Routes: GET/PUT `config`; GET `operations`; POST `operations/:id/reconcile` `{root,reviewed:true,outcome:'applied'|'not_applied'}`; GET `comments?source_id`; GET `prs/:number` (optional head); POST `snapshot` `{root,number}`; GET `prs/:number/checks?head&page`; GET `checks/:id/annotations?head`; GET `runs/:id/jobs?head`; GET `jobs/:id/logs?head`; POST `preview` `{root,request}`; POST `execute` `{root,request,digest,reviewed:true,operation_id}`.
- Request action `create_pr`: `{action,title,body,head,base,expected_head,draft}`; local HEAD + source remote branch must match expected_head. `publish_review`: `{action,number,body,expected_head,comment_ids}`; selected comments must belong to current immutable scoped diff and head/source identity.
- Preview digest includes scope/config revision/wire target/request/current head. Execute journals before remote POST. Completed same operation returns original result. Unknown/executing operation blocks further writes for same project/API/repository until manual reconcile records a conclusion; reconcile performs no remote mutation.
- GH check-runs plus statuses; GL MR pipelines/jobs. All diagnostics bind requested head SHA and validate platform IDs. Pages/arrays are bounded, annotations/jobs at 100, log text 256KB. Signed GH log storage redirect is HTTPS known blob/githubusercontent domain without the platform token; arbitrary redirects refused.
- PR snapshots up to 1000 files/6MB with protected paths hidden, per-file limits, and second head/base/diff_refs/updated_at consistency check.
- Publishing is a COMMENT/summary note containing selected local line comments; no remote approve/request-changes state and no remote inline discussion/reply support. Large/truncated diff is not claimed complete. Real platform credentials/hosts were not exercised.

## Whole remote host

用户已指定沿用现有模型配置、远程按SSH设计。新主机表单默认SSH；已保存的HTTPS
配置保留。桌面只把本机SSH_AUTH_SOCK传给自有后端用于本地SSH认证，SSH命令仍
禁止ForwardAgent，不把本机agent转发到远端。未提供真实目标时使用假SSH进程验收。

- `GET /api/remote-hosts` -> `{profiles,revision}`; public profiles omit token and expose `has_token` plus live `connection:{profile_id,host_id,generation,origin}` without ticket/cookie.
- POST collection / PUT `/:id`: `{revision,profile,clear_token?}`. Profile fields: `{id,name,transport:'https'|'ssh',url,expected_host_id,token,ssh_host,ssh_user,ssh_port:22,remote_port:8774,identity_file,use_ssh_config:false,proxy_jump:''}`. Server assigns IDs. Missing create/update revision fails. Editing/removing invalidates live generation. Blank token retains only for same target tuple; changed target clears it.
- DELETE `/:id` `{revision}`; POST `/:id/probe` `{revision}` -> identity; POST `/:id/connect` `{revision,reviewed:true}` requires pinned UUID and returns `{profile_id,host_id,generation,origin,url:<origin>/?ticket=...,scope:'whole-remote-workbench'}`. POST `/:id/disconnect` `{generation}` cannot close a newer generation.
- Probe authenticates private remote WORKBENCH_DESKTOP_TOKEN and protocol1 persistent UUID. HTTPS root URL (HTTP allowed only for literal loopback), no userinfo/path/query/fragment, no environment HTTP proxy or credential-bearing redirects. SSH uses trusted local executable and argv, no shell, strict existing host key, BatchMode, no agent forwarding, explicit 127.0.0.1 local+remote forward to an already running full remote Workbench. It never starts a remote kernel with local host tools.
- Each connection listens on its own loopback port with a generation-derived `nexus-remote-<SHA256(generation)[0..32]>.localhost` hostname, one-time120s ticket and host-only HttpOnly SameSiteStrict cookie. Literal127/localhost and other generation hosts never receive this cookie. Exact Host/port required, any supplied Origin must match. All responses use no-referrer and Origin-Agent-Cluster. Service-worker registration is rejected; authenticated WebSocket Upgrade retains the same authority checks. Request body cap16MB, receiving cap30s, upstream headers cap60s; SSE streams without whole-body timeout, with cancellation.
- Ticket returns local-only CSP bootstrap, no authorized cookie yet. Bootstrap clears origin local/session storage, service workers, CacheStorage and IndexedDB before POST `/__remote/ready` with one-time bootstrap secret and exact Origin; then server issues HttpOnly cookie. Failure/blocked old DB fails closed. This prevents OS port reuse from carrying a prior host's browser drafts into a new host. Reload after initialization does not clear current drafts.
- All page/API/static/image/iframe/MCP content forwards to fixed remote origin with remote token and `x-workbench-expected-host-id`; local credentials/cookies/Authorization are stripped. Remote middleware must validate expected UUID before ALL content, including static JS. Old generation cancellation never falls back to local or another host.
- API/profile edits, disconnect and app shutdown cancel streams and kill+wait SSH. Native remote window is parent's independent generation partition with no preload/Node, backend registry verification, bounded window count, draft flush before normal close and disconnect on closed.
- Nested connections use authenticated fixed `/api/remote-relay/:profile/:generation/:expectedHost/` hops and independent local child proxies, cookies, tickets and native registry entries. HTTP/SSE/WebSocket retain the exact pinned origin and normalized relay prefix; no remote loopback URL is treated as directly reachable local authority. Ancestor UUID loops and chains exceeding four remote hops (five unique hosts including local) refuse connection. Encoded aliases/trailing slashes on control routes refuse before guards/adapters; ordinary encoded opaque IDs remain supported. Parent invalidation immediately revokes descendant local authority. This is an explicitly configured remote Workbench deployment, not hosted Codex cloud work.
- Explicit disconnect/profile edit revokes the proxy immediately; the independent page can no longer flush pending drafts. Normal native window close flushes first; before explicit disconnection users must allow draft save/copy pending offline text. No claim of offline cross-generation draft migration.

SSH supports explicit ProxyJump and optional reviewed user SSH config (which may execute ProxyCommand); default remains isolated `-F /dev/null`. The generation-bound authenticated proxy relays bounded WebSocket frames and closes both peers when disconnected. Local profile revision/digest changes invalidate its generation.

For nested POST-connect operations, the local host journals ownership of the exact remote generation; listing a pre-existing connection does not transfer ownership. Explicit parent close/shutdown revokes local descendants first, then attempts owned remote disconnects in descending lineage depth, parallel within each depth and within one global4s deadline. Confirmed disconnects close owner receipts; unavailable/changed generations remain unknown. Cold active owners become unknown and never replay cleanup. A local crash/network partition cannot prove remote SSH exit; users must inspect the remote receipt. Shared/pre-existing and newer generations are never closed on this host's behalf.

Remote OAuth retains the native provider redirect URI. The outermost proxy alone binds the current native operation's literal127.0.0.1/::1 callback listener, exact port/path/Host/state/revision and original180s issue window; occupied ports fail without disturbing another process, and repeated status reads do not renew expiry. Fixed authenticated `POST /api/integrations/connectors/:id/oauth/callback` accepts `{operation_id,connector_revision,query}`, claims a digest before exactly one native loopback delivery and returns only a compact no-replay receipt. Both relay/destination journals retain digests rather than authorization codes; interruption/cold claimed becomes unknown. Failed local bind suppresses the actionable authorization link and displays a callback error. No generic URL-forwarding endpoint exists.

Cross-host handoff v2 uses `/api/threads/:id/remote-handoff/stream` and fixed peer `/api/remote-handoff/stream` routes. The reviewed manifest binds source/target UUID, operation/profile/generation, all source roots and new target-container root mappings; source files/chat remain. Content-addressed disk blobs transfer1,000,000-byte chunks with per-chunk/full-object SHA and missing-chunk resume. Limits are4GB total,1GB/object,50,000 files and12roots; expanded checkout sizes also count. The default UI uses v2 rather than increasing the16MB request cap. Legacy v1 caps/receipts remain for inspection and old clients.

V2 preserves Git HEAD/history, index/staged/unstaged/binary untracked state, ordinary roots, safe internal relative symlinks and locally checked-out submodules. Source Git operates through private shadow metadata/index/config and a frozen worktree, with isolated HOME/env and no source/global/system hook/filter/fsmonitor/credential/signing/network execution. Metadata reads walk all ancestors without following links; foreign pointers/alternates, unsupported sparse/SHA256 Git and escaping links refuse. All roots are checked against host-private data before creating/enumerating a spool, with only exact host-owned scratch/current managed-worktree exceptions. Destination checkout is self-contained and does not inherit credentials, model settings, tool grants or unsaved drafts. Paused upload resumes only the same reviewed manifest and operation after current-generation checks; unknown native import permits inspection/manual reconciliation, never another blind fork. Cancel removes only owned temporary state, and does not clean source changes.

`node workbench/scripts/remote-package.cjs <package.sh output directory> [out.tar.gz]` creates a SHA/size/executable headless manifest without Electron/data/local secrets. `/api/remote-hosts/:id/bootstrap` exposes review/install/inspect/stop/resolve and separate model-preview/copy-model/model-check, all POSTs bind profile revision and operation ID. Reviewed10minute snapshots stream via SSH stdin, verify bounded package/version/OS/arch, install under the fixed private remote HOME and identify the loopback service. Stop closes the owned stdin lease and waits instead of killing an arbitrary PID. Interrupted SSH is unknown and blocks another install until same-ID inspection/manual resolution. No automatic GC or login startup is provided.

Optional current-model copying defaults off, requires a separately reviewed pinned host UUID, fresh private source fingerprint and5minute review; key/config travel via stdin only, never package/argv/public receipt. Dedicated GET/POST `/api/remote-bootstrap/model-settings` rejects any existing settings/configured target and returns only a matching opaque transfer receipt; older runtime404 fails closed. Upgrade reuses remote data. Matching remote runtime assets/system dependencies, authorized host key/account and real SSH/network remain deployment prerequisites.

## Structured schedule monitoring

- Optional boolean `monitor_state_enabled` added to schedule create/update UI and both tool schemas. Default false preserves old text-result SHA behavior. Explicit mode change/prompt edit clears monitor baseline/error.
- Enabled scheduled run appends strict final response contract to existing prompt, without additional tool/permission/budget: `{"monitor_state":{"key":"stable business key","status":"watching|completed|error|action_required","summary":"evidence and explanation"}}`. Parser requires whole JSON and denies extra fields. key nonempty <=512 bytes/no control chars; summary nonempty <=8000 bytes.
- Fingerprint uses only key+status. Summary wording does not produce change notices. `changes` first watching result establishes silent baseline; later state change notifies. Action-required/error notifies when state changes; error or invalid structure pauses future runs. Completed stops future runs; completion notification honors policy (failed_runs_only still suppresses successful completion). Existing runtime failures/cancel/timeout notices/pause remain.
- `all` still notifies every observation; `failed_runs_only` still permits failure/attention. In structured mode stop_on_success never treats a successful check as goal completion: watching continues even with the legacy flag true, and only business completed stops. The UI disables that legacy switch while structured mode is selected. Once schedule frequency still limits execution to one occurrence. Invalid output is not interpreted as business completion.
- Persisted `last_monitor_state`, `last_monitor_error`, `last_fingerprint`; actual `last_run_status` remains runtime status. User-visible monitor statuses distinguish goal complete, attention, observation/change, and check failure. State is explicitly model-reported evidence, not a deterministic external business sensor.


## Browser ownership and persistence

The trusted Rust host passes `WORKBENCH_BROWSER_DATA_DIR` under the Workbench data
directory to the Node browser service. Each SHA-256(project:thread) session owns
its private persisted Playwright storageState (cookies, localStorage, IndexedDB)
and downloads. Directories are mode 0700 and atomic files mode 0600, with symlink
checks. No Chrome profile, account, or external browser cookies are imported.
State is saved after commands/manual input and on close; clearing a profile
removes only its owned state/download files. External profiles cannot be cleared.

Downloads from owned Chromium are recorded before streaming. Limits are 10 MB
per file, 64 MB reserved per chat, 100 records and a 30-second receive deadline.
Opaque IDs, digest/size checks and session ownership gate read/delete. A cold
`receiving` record becomes failed rather than restarting the download. External
browser downloads remain the external owner's responsibility.

DOM snapshots enumerate at most 16 visible frames. Targets carry frame_id and
frame_url; navigation in any frame invalidates the snapshot revision. Target
click/fill/upload can address iframe elements. Coordinates use the current
viewport, including externally attached tabs with a different viewport size.

Manual takeover marks the lease before draining the command queue and cancels
the current Workbench model run while retaining the page. Manual input remains
available. Release invalidates old targets and does not resume the cancelled
run or resend an uncertain action. The user sends a new continuation in the
same chat. This is cancel-and-continue, not seamless kernel suspension.

## Browser API additions

All public routes verify the thread/project scope. `GET /api/browser/:thread`
returns the current view and manual/external/download/profile status. The
following POST routes require `workspace_id` in the body:

| Route | Body/action | Result/boundary |
| --- | --- | --- |
| `/api/browser/:thread/control` | action takeover/release | Manual lease; release rejects an active run |
| `/api/browser/:thread/downloads` | action list/read/delete; download_id for read/delete | Only this chat's opaque download IDs; deletion requires idle chat |
| `/api/browser/:thread/profile` | action clear; unique input_id | Idle owned browser only; external profile rejected |
| `/api/browser/:thread/capture` | view_id, frame_seq | Exact bytes from a recently presented frame become a real immutable image attachment; no fresh resnapshot |
| `/api/browser/:thread/selection` | view_id | Selected text and URL/title/frame offsets/time metadata become immutable browser-selection.json attachment |
| `/api/browser/:thread/external` | list/attach/detach; extension_pair/extension_status/extension_attach/extension_cancel; mutating actions use input_id | Explicit scoped tab selection and two-sided extension grant; attachment requires idle chat |

The PageView keeps the last eight presented frames. Capture rejects an expired
or different view/frame. Selection is capped at 20,000 characters per frame;
source metadata is scope-bound evidence rather than trusted instructions.

External attachment uses real Chromium CDP. The endpoint must be a plain HTTP
loopback origin (localhost is normalized, IPv4/IPv6 loopback accepted), with no
credentials, query, path, fragment or redirect. Both /json/list and /json/version
are bounded to 128 KB/5 seconds; the returned browser WebSocket must match the
same loopback port. Discovery creates five-minute session-bound candidate IDs
for exact URLs, and attaching requires an explicit candidate. One external tab
cannot be attached by two chats. No defaults/viewport/routing overrides or
global popup handlers are installed. Model tab-open is rejected; tab-close,
close, detach and cancellation only disconnect the owned CDP connection, never
close the owner's browser, context, or existing tabs.

A real unpacked MV3 extension is served at `/browser-extension/`. BrowserPanel actions
`extension_pair/status/attach/cancel` create a five-minute one-tab capability; the
extension selects the tab and the Workbench separately confirms attachment. Only
that tab's bounded CDP messages cross the ephemeral loopback relay. Global cookie/
profile/download mutation and unrelated tabs are denied; disconnect/revoke never
closes the owner's browser, tabs or workers. No owner profile is copied. Pairing
keys are not browser-service/desktop credentials. This is explicit single-tab
sharing, not general Chrome extension or device permission equivalence.

## Media configuration and receipts

`GET/PUT /api/runtime/media-settings` stores a separate media configuration.
All five capability flags default false: transcription_enabled, speech_enabled,
image_generation_enabled, image_edit_enabled and realtime_enabled. Realtime adds realtime_model and realtime_max_seconds (30–900, default300), and also requires a voice. Enabled capabilities require a
configured model; speech also requires a voice. An empty base_url explicitly
inherits the current chat provider address/key. A supplied media base_url uses
only the independent media key, even when the URL happens to equal the chat
provider. Keys are never returned; public settings expose has_api_key. URLs
reject credentials/query/fragment and request redirects are disabled.

Media routes use `/api/runtime/projects/:project/dev/media`, with thread_id in
the query/body. GET lists scoped receipts (without large results), GET /:id
reads a receipt, POST /:id/cancel stops only that active request, and POST
/:id/delete deletes private audio/source results while retaining an idempotent
tombstone. Generated immutable image attachments survive receipt deletion.

POST /transcribe, /speech, /generate or /edit requires a matching root, explicit
confirmed:true and unique request_id. UI calls require an idle project; model
image calls use the active RunContext instead. Configuration/scope preparation
and the sent receipt are protected by a short configuration gate. Provider I/O
does not hold that gate, so receipt reads/cancel remain available. At most one
media request is active in each scope, and settings cannot change while active.

The receipt is written before the network request, with immutable fingerprint,
scope, endpoint/settings snapshot and source digest/size. A completed duplicate
returns the prior result; sent/unknown/deleted duplicates never resend. Network
failure, cancellation, invalid result or process interruption preserve unknown
outcome. Service execution and billing may still have occurred. Cancellation of
an older receipt cannot stop a newer request. The UI handles stop-before-send
and the short sent-receipt registration race without repeating provider calls.

Transcription sends reliable reqwest multipart to audio/transcriptions using a
synthetic filename and configured model. Inputs are <=10 MB and declared <=60s;
the UI measures actual selected/recorded audio duration, while the service does
not decode the true duration of every compressed format. WebM/WAV/MP3/Ogg/M4A
magic/MIME checks apply. Speech sends <=4000-byte text to audio/speech, requests
WAV and validates RIFF/WAVE, <=10 MB. Generation requests one 1024x1024 image;
editing sends a scoped immutable PNG/JPEG source via multipart to images/edits.
Both accept exactly one base64 PNG/JPEG <=2 MB and validate actual image decode;
URL-only or unsupported/oversize output is not fetched or silently transformed.
PNG transparency is retained. Legacy response_format=b64_json is opt-in.

MediaPanel uses explicit user buttons only. Opening/configuring/refreshing makes
no provider calls. Microphone acquisition happens only after Start Recording;
tracks are released on stop, close, scope change, unmount or error, with 60s/
10 MB limits. Transcripts require an explicit add-to-draft button; speech is
disclosed as AI-generated and has controls without autoplay. This is the
recording -> transcription -> chat -> speech flow, not a Realtime endpoint.
Scope epochs reject late microphone, file/attachment or service responses.

## 语音输入与会话入口（0.6.1）

输入框麦克风是单次听写：点击直接进入准备/录音，横向录音条提供取消、波形、完成和明确的“转写并发送”。完成只将文字加入草稿，Escape在录音/已录制状态同样完成并插入；准备/转写阶段Escape取消。60秒上限停止采集后等待确认，不自动上传；取消、离开当前scope/页面或退出草稿屏障释放设备，迟到授权/旧录音/旧租约回调不能停止新录音或写入新草稿。插入保留已有文字/附件/插件，并在有明确发送动作时核对未再次编辑的草稿再提交。

听写不创建聊天，允许无聊天和模型运行时编写草稿；配置只要求已启用转写，不依赖朗读或Realtime。具体接口与租约purpose、根/授权指纹合同见[runtime.md](runtime.md)。线程为空时仍可在媒体工具查看/恢复转写回执；普通媒体的写入/忙碌/聊天门禁保持。

独立语音会话入口直接启动已配置能力：显式启用Realtime时使用Realtime，否则使用已启用的转写+朗读。主语音卡仅显示连接/聆听/回答状态、真实麦克风/扬声器静音和结束；配置缺失以友好说明跳转设置。传输协议和模型在设置内管理，不自动启用配置、换供应商或失败降级重试。原所有权/跨项目审阅/恢复/画面能力保留在更多选项，未知状态和审阅会自动展开。

此入口分离及内联录音参考当前26.1027.30824原版完整静态来源；图标及确切像素位置仍是本地实现，原版运行时未能操作。证据与验证范围见[语音纠偏报告](../analysis/voice-interactions-20261030/report.md)。

## Continuous voice、Realtime与屏幕上下文

Composer语音可先建立无模型输入的聊天，再明确开始。既有分段模式继续使用MediaRecorder/WebAudio VAD（3×50ms起音、900ms静音、最长30秒），依次STT→原聊天/工具→WAV播放；新增默认关闭的Realtime配置沿用同一供应商地址/密钥，Rust以GA `/realtime/calls` multipart SDP+session建会话，浏览器仅收SDP，不接触服务key。实际RTCPeerConnection/音轨/datachannel提供增量音频和自然打断；固定七个宿主工具run_task/list_projects/list_tasks/read_task/create_task/followup_task/switch_voice，不接受供应商指定任意本机工具。无自动重连/重新发起SDP。

窗口内hub在切聊天/隐藏面板时保留原语音目标、mic与连接，可返回目标或明确停止后转移；原聊天提交使用独立单POST和不可变run回执，不借当前可见聊天的运行控制器。宿主 `GET/POST /api/runtime/voice-lease` 序列化独占代次：acquire返回仅拥有者可见的token，heartbeat/verify/release/transfer验证token、generation与scope；心跳2秒/TTL10秒，过期或host epoch变化为unknown，不能静默抢占。明确核对resolve需同generation、reviewed及说明。Electron登记实际webContents，第二窗口可请求旧拥有者stop，关闭仅释放精确代次。长SSH操作不占voice lease锁。

自然任务可发现合法项目（含无项目）并跨项目分页列出聊天、读取最多8条近期消息。固定只读 `GET /api/runtime/voice-targets?kind=projects|tasks|target&project_id&thread_id&offset` 每页50项，拒绝已归档/关闭/子任务及失效目录。创建、指定任务跟进和切目标先冻结目标、正文、权限、canonical根、完整目录授权集合指纹及requestId，显示宿主确认卡；批准并持久化恢复记录后才单POST。提交前再次在配置gate内核对指纹，授权变化拒绝且不产生模型/线程副作用。目标使用自己的run_options，不继承来源聊天历史或插件提示；权限取目标与原语音上限交集。未保存普通文件或富产物草稿、运行权限越界或未确认影响均拒绝；已有运行跟进走独立input_id队列。共享文件工具仍各自走正常审批。目标转移更新host lease，继续同一物理连接；恢复元数据跟随目标project/thread/root，unknown不重发，lost回执只GET核对/取消精确run。

## 本地记忆

项目已有独立的本地记忆实现：全局使用/生成开关、每聊天偏好、官方writer抽取/整合、取消/预算/租约、后续对话检索及删除重置。默认不自动启用学习；手写项目事实与学习记忆分开。它不等于ChatGPT网页账号的云记忆，也不等于计算机历史活动采集。当前原包REA模块、官方文档与现有源码的对应证据见[记忆核对](../analysis/local-gaps-20261030/memory-alignment.md)。

## 独立本地计算机历史

NEXUS另有独立本地AX观察/时间线，明确不冒充第一方Computer History、Chronicle/Skysight或云账号服务。默认off，冷启动保持paused，必须显式审核允许的应用/精确网站并开始。独立history-only helper进程与computer任务租约分开；只检查已有Accessibility权限，不自动请求TCC，不截屏/录音/存键击。只读前台允许来源；editable/secure子树先排除，网页正文先验证唯一主WebArea/精确host，所有嵌套frame跳过，读取前后再次核对前台PID/窗口/raw URL。未知网页上下文或超元数据限额整条拒绝。记录URL移除query/fragment；允许应用的可见只读文本仍可能含敏感内容，AX覆盖和完整交互语义不作保证。

可信human UI API位于 `/api/computer-history`：GET状态、PUT审核配置，POST `inspect/start/pause/stop/clear/delete`，GET `timeline`，GET/PUT `grant`，POST `export/reference`。控制绑定配置revision与reviewed，清除/删除另核timeline revision。配置变化、暂停或停止先取消并等待旧进程；generation、timeline epoch和shutdown fence拒绝迟到写。默认状态查询不启动helper或读取AX正文。

时间线最多48小时、2,000条、8MB；每条正文12KB/title512字节，driver帧256KB、每批最多8项。应用运行时每60秒维护，启动/查询先裁掉过期项；应用关闭期间不会运行清理，不承诺磁盘安全擦除。搜索有界分页；导出最多50条/500KB，聊天单次引用最多250KB。导出及已发送聊天是独立副本，清空本地时间线不能追溯收回它们。

采集授权不授予任何模型自动读取。项目使用grant另行审核，绑定canonical root及完整目录授权指纹；用户选择记录后再明确创建当前聊天的冻结附件。每次预览/提交/队列/steer重新验证grant修订、根、timeline epoch、来源版本及48h资格；原生导出marker重新上传也重新核对。没有新增全局history模型工具或自动注入。实际native input前强制history来源污染隔离，即使generic外部上下文排除开关关闭，也不会据该来源自动生成记忆；已发送内容不能撤回。测试只用合成driver/AX树和本机fake provider；真实用户活动、OS权限及各应用AX覆盖需显式现场验收。

Appshots显式全局入口在聚焦工作台前检查实际前台应用及已有授权；不自动授予TCC或应用访问。引用同时冻结截图和最多20k AX文本，绑定project/thread、窗口revision及host观察时间；语音引用30秒过期，下一次utterance重新检查，过期不进入模型。普通界面、无项目新聊天和quick chat可作为明确目的地。

真实供应商Realtime/模型工具协议、物理麦克风/回声/语音质量和前台业务应用覆盖需现场验收；本地合成音频与两个真实RTC peer证明传输/权限/状态机，不证明外部服务质量。所有语音路径均明确说明AI语音；unknown媒体执行/计费会暂停，不盲目重试。

## Model imagegen tool

`imagegen({action:'generate'|'edit',prompt,attachment_id?})` is main-chat only.
It is advertised only when an image capability is enabled and the chat model
supports image input; readonly mode removes it. The action enum reflects enabled
capabilities. Both native and PTC paths use ordinary tools::dispatch approval,
mutation serialization, evidence and unknown-effect handling. Editing requires
a current-scope immutable image attachment. The tool never calls the developer
panel writable guard during a busy model run.

Before network I/O, the image tool reserves 8192 + prompt_bytes/3 tokens from the
shared root budget and refuses an insufficient reservation without a request.
Provider reported usage replaces the reservation; missing usage or unknown
outcome charges the full estimate. This is conservative token accounting, not
a monetary price guarantee. Root cancellation propagates to the request, and
usage is charged at most once per media operation. Original validated image
bytes are projected through browser_image evidence as typed model image content;
the text result retains an attachment ID/media receipt usable for user preview.

## JavaScript official host and separate native Node

Default features are `app-server,js-runtime`; js-runtime builds the official protocol client without V8. `WORKBENCH_JS_RUNTIME=0` disables it. Only `bundled-js-host`/`WORKBENCH_JS_BUNDLED_HOST=1` additionally builds/packages the selfbuilt host. The normal external installed helper is referenced in place, never redistributed. Missing/untrusted helper hides run_js without disabling other features.

The default installed macOS arm64 helper `/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex-code-mode-host` is signature/Team/Authority/SHA pinned and was actually exercised (see testing.md). An alternate WORKBENCH_JS_HOST requires operator-supplied SHA256; no HTTP/model argument can choose it. Native path/owner/permission/symlink/hash checks run again before each spawn. Selfbuilt bundled host is bound to the adjacent successful build receipt or package manifest. The protocol accepts only the observed optional u64 Result timing field via an exact upstream patch; unknown fields/objects remain rejected, and other private versions are not implicitly trusted.

Each project/thread/root/agent gets an owned private process, serialized cells, up to32 scopes/30-minute idle TTL. Only JSON store/load persists between cells/runs; functions, native Node imports and opaque CUA handles are not run_js persistence. No ambient fs/network/require/process/fetch. Delegated tools preserve original approval, budget, evidence and cancellation, without run_js/run_code recursion; supported tool images retain typed scoped projection. Direct cell media is not forwarded.

Code<=32KB, timeout1–60s/default30 bounded by root wall budget, <=64 tool calls/100 notifications/64KB text. Timeout/cancel discards the owned scope without replay. Callback drain failure blocks that scope and preserves pending mutation uncertainty; transient unpublished startup timeout/cancel/transport loss can be revalidated on the next explicit cell, while real protocol/capability mismatch disables the helper.

Actual installed-host3 tests and strict V1 protocol15 tests passed. Advertised resource-limits and requested heap bytes do not establish hard memory enforcement: this exact host completed a finite ~32MB JS array despite a16MB requested heap. Status/tool description disclose heap_memory_hard_limit:false and os_memory_limit:false. Wall/output/tool/session bounds were tested; no OOM/hard-memory test was performed. The optional selfbuilt sandbox V8 remains blocked by missing pinned archive/full Xcode, which no longer blocks the tested default client path.

## Native Node REPL and mediated CUA

In native-tool mode (selectable from the default PTC composer mode), separate `node_repl` uses Node's native REPL: variables/functions/objects, top-level await and native redeclaration semantics persist across cells of the same root RID. Worker identity also binds project/thread/canonical cwd/agent. Root completion/cancel/shutdown destroys the process and opaque heap; cross-root heap persistence is intentionally unsupported because unrestricted Node can forge its own IPC/callback provenance. Cross-run transfer must be explicit serialized data through approved tools, without automatic replay.

The verified macOS boundary is OS deny-default sandbox-exec, with exact native executable identity, readonly loader resources and a private0700scratch; no network, child execution, unrelated process signals or ambient user/project file reads. Node --permission is a secondary layer, not the authority boundary. Desktop supplies its own Electron/Node via operator-only path+SHA; models/APIs cannot choose executable. Unverified platforms fail closed. Fixed builtins expose scratch fs/path/url/util/crypto/buffer/streams/zlib; there is no arbitrary package install/registration.

Mediated browser/tab and authorized computer app/window handles retain real stable IDs/latest revisions and use existing scoped tools. Listing apps does not capture the screen. Document handles use typed open/edit, observed versions and ordinary mutation approvals; partial previews are labeled, Unicode source and original current-run evidence are paginated. Delegated tool calls retain fresh dispatch, original approval/budget/evidence/cancel and immutable root authority, even if code forges same-root messages. Duplicate public call IDs are rejected; unfinished/unknown mutable calls terminate/block that root and never replay.

Limits are32workers/64cells per root/64nested tools per cell/64KB output/256KB IPC and root+cell wall deadlines. Healthy idle<=300s; stalled heartbeat reclaims the owned process. Per-file16MiB is an actually tested RLIMIT_FSIZE; scratch64MB/2048entries is monitoring, not atomic quota. Old-space256MB is a setting, not a heap/ArrayBuffer/process hard limit; no OOM guarantee. Quota scanning now pins directory FDs and uses openat/NOFOLLOW; a deterministic real sandbox stat→symlink replacement test rejects outside access. This closes that specific scan race without turning monitoring into a hard quota or proving every Node risk closed.

Four real Node integration fixtures passed: native objects/doc approvals/root isolation; deadline/drain/hostile IPC/unknown non-replay; raw OS denial without Node permission flags; real temporary Chromium download→approved save→typed document edit/restore plus fake-authorized computer handles. Physical microphone/user Chrome/desktop/provider were not accessed. Development Electron two-cell object/function persistence, result42 and root-completion PID reap passed; the packaged0.3 actual installed path also passed minimal-PATH temporary-profile Electron acceptance, including native objects/functions across two cells, result42 and owned PID cleanup.

External service requirements and local support constraints are maintained in [external-dependencies.md](../analysis/app-parity-20261029/external-dependencies.md); neither unimplemented local code nor unrun acceptance is an external-environment blocker.
