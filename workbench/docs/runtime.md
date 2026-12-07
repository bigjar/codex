# 当前运行契约

## SkillHub 原生技能目录

“自定义 → 技能”提供发现/已安装、来源、关键词搜索、分类、分页及侧边详情。SkillHub 安装后进入同一技能目录，可全局或仅当前项目使用，沿用全局停用优先、项目覆盖和卸载；项目安装不出现在其他项目。显示名与 SKILL.md 的运行时 name 分开保存，不按显示名合并不同命名空间。

宿主接口位于 `/api/integrations/skillhub/`：GET `categories`、`catalog?query=&category=&page=`、`details?coordinate=`；POST `prepare` 接收 `{coordinate,version}`，下载固定版本并返回 `{preview_id,item,content,files,archive_sha256}`；POST `install` 接收 `{preview_id,workspace_id:null|string}`，确认安装范围后原子发布技能记录。预览不会启用技能，列表不返回正文。SkillHub 详情和下载均使用裸 slug 加 namespace query，关键词与分类组合走上游 `/api/skills` 的 keyword；公开 `/api/v1/search` 的排名结果不是分页目录。精确外部响应与探测证据见[接口实测](../analysis/skillhub-integration-20261104/live-host-verification.json)。

远端 JSON 上限2 MB，ZIP压缩/解压总量上限5 MB，最多499个原始文件、单文件2 MB，SKILL.md上限240 KB。复用已有 ZIP 索引、路径、重复成员、链接及内容快照校验；安装前核对所有实际文件的大小/摘要。只接受含根 SKILL.md 的独立包（允许一个共同外层目录）；包内版本信息存在时必须匹配请求。原始脚本、二进制资源、参考文档完整存入内容寻址快照，生成的本地描述只导入 SKILL.md，不激活远端 MCP、hooks 或安装脚本。现有运行时 skill 工具可按同一身份只读读取 UTF-8 辅助资源，沿用1 MB文本上限和运行中授权重验，不引入额外执行权限。

下载显式跟随最多5次重定向，只允许配置的API源及明确限定的腾讯 COS 主机（本次实测 accelerate 域名），不携带账户令牌、不保存临时签名URL。重复安装相同快照保持原开关；不同版本不覆盖旧安装，当前需移除后安装。卸载撤销目录/运行时可见性，共享不可变快照按既有资源策略保留，不修改项目源码或用户技能目录。

默认源为 `https://api.skillhub.cn`；可信宿主环境变量 `WORKBENCH_SKILLHUB_ORIGIN` 可指定纯HTTPS源或loopback HTTP测试源，API请求不能覆盖。客户端遵循标准 HTTPS/ALL_PROXY 环境变量；macOS无此变量时读取现有系统HTTPS代理，loopback测试源直连。外部请求30秒超时、连接10秒；错误和重试在当前页显示。公开接口的可访问性已经实测，不表示腾讯承诺长期兼容。

## 问答展示（0.6.9）

桌面问答阅读列最大768px，用户消息靠右，气泡在宽屏与窄屏均以上限70%排版；支持的浏览器使用superellipse(1.5)边角，其他浏览器保留圆角降级；长词break-word并裁剪边界。默认蓝色气泡对照用户给定原版主题，
不代表所有Codex个性化主题。用户时间戳只读取真实有效created_at；缺失时不编造。复制/编辑为带明确名称的图标，
用户操作在悬停、键盘聚焦和触屏时可见，气泡下方间距4px，助手操作保留入口。复制结果/失败在对应消息内反馈，迟到的旧结果不覆盖新操作，切换聊天不继承反馈；编辑/重试仍遵循既有分叉和草稿保护流程。

过程说明使用紧凑段落，最终正文独立排版；组内工具明细上限224px并可滚动，具体命令及原始输出仍须手动展开。用时入口仅文案/箭头可点击，全宽分隔线不触发折叠。工具摘要使用正文60%透明混色，单项图标按已有工具种类区分（Lucide字形是宿主适配）。
手动切换用时/工具组/单项明细时，最多350ms保持所选入口的阅读位置并暂缓跟随底部；释放时按当前底部距离重测跟随意图，防止下一段流式内容把正在阅读明细的用户拉走。滚轮、触摸、指针或键盘新操作立即取消，返回底部及切换聊天/视图主动清理。滚动范围端点可能限制精确保持，不改运行数据或持久配置。返回底部为带名称的居中圆形箭头。
浅色主题使用可读的正文/详情与选中行，减少动画设置禁用相应过渡；窄屏运行中的补充/排队使用带名称的图标而不竖排文字。
此为展示行为合同，不宣称原版动态动画/滚动或全局UI100%一致；原版窗口自动读取被宿主明确拒绝，不能通过其他工具绕过。

## 聊天过程与最终答复（0.6.7）

聊天以同一事件投影处理流式及历史记录，按item/turn/source/seq保持正文、补充输入和工具证据。
连续工具区段合成一条活动摘要，参数、具体命令、输出默认隐藏；展开活动组后可逐项展开原始调用。
PTC包装调用保留在明细，但摘要类别和失败计数避免与内部调用重复。集成使用结构化来源名称，
不从命令字符串臆测操作。用户补充输入或助手说明会分断活动组。

只有明确的`final_answer`阶段或持久结果形成最终答复；没有最终结果的commentary不补造成答案。
最终答复开始后，先前过程默认折叠进“用时”入口，最终正文、交付文件/变更和后台检查动作独立保留。
处理中显示独立的计时文字，每秒刷新，工具执行或等待确认时也可见。最终正文出现后，
“用时”使用这段最终答复的起始事件时间，完成和刷新沿用该值。旧记录缺少起始时间时回退到已保存耗时。
主聊天在最终正文出现前，以及失败/取消/中断时保持过程展开，不显示可提前折叠的用时按钮；空final started事件不触发折叠，继续工作后的旧final不作新最终答复。取消状态覆盖此前的收起偏好。显式activity展示可允许提前折叠，但运行中默认展开；普通聊天不自动采用activity参数。旧记录的诊断/无事件元数据降级保留，是宿主兼容行为。手动展开/收起在同一页面的live→history转换中按
项目/聊天/run保持（最多200条暂存偏好）；刷新恢复默认规则，不改运行记录。旧记录没有完整事件时
保留旧notes/tools/output降级；原始用量/轮次/Hook元事件移至过程内的“运行诊断”，展开后才投影，
不重复生成第二份助手正文或工具调用。用量按已记录的输入和输出显示，缺失值显示“未记录”，
网关标记估算时显示“含估算”，并兼容旧用量字段。批准、提问、MCP表单和需操作的后台检查仍在折叠区外。

原版对照范围及实施证据见[报告](../analysis/conversation-interaction-20261031/report.md)。

## 聊天文件交付（0.6.6）

可写会话可用 `create_presentation` 在已有项目目录中创建可编辑的 16:9 PowerPoint。输入新文件路径和有序的标题、正文列表，正文按换行分段。生成器随 Rust 内核交付，离线运行。重名目标保留，另存使用新路径；已存在文稿可用 `artifact_open` 和 `artifact_edit` 按版本编辑。创建回执支持通过 `edit_restore` 撤销尚未被修改的新文件。

本地主任务执行前/终态前对当前工作树及授权附加目录做有界文件比较，覆盖命令生成的
普通文件及非Git/未跟踪文件。不会从命令字符串或模型回答推断“已经生成”。比较只能
说明本轮期间变化，不能排除其他进程同时修改。移动按旧路径删除、新路径新增记录。
不跟随符号链接，沿用宿主敏感路径边界，排除`.git/node_modules/target/.venv/__pycache__/.agent-state/.agent-tmp`。
单次扫描最多30000项、深度40，并检查2秒预算（底层I/O不构成硬实时保证）。1MB以内
文件在合计32MB额度内散列，其他按文件身份/大小/时间戳比较；只保存单文件32000字节、
1000行以内及合计1MB的完整UTF-8文本前像。单文件diff最多128KB、合计256KB；清单最多200项。
达到扫描/清单上限须返回`limited`；基线不完整时不把未观察文件推断成新增，终态扫描
不完整时不把未观察文件推断成删除。大文件/二进制/未保存前像的变更不伪造文本统计。

`run_complete.delivery`为`{version:1,run_id,project_id,thread_id,workspace,fingerprint,files,changes,limited}`。
`files`项为`{path,name,size,change:created|modified}`，只含终态扫描仍存在的普通文件；
`changes`另含删除项和可用的`diff/additions/deletions`。`files`旧字段投影为交付路径，
不再使用包含删除路径的`Progress.files`作为可打开清单。失败/取消终态也保留可核验文件。
前像存为临时`delivery_baseline`实体，终态保存`run_delivery`后删除；历史消息API回填
`delivery`，即时消息与重载使用同一数据。没有旧基线的历史任务不追溯推断生成文件。

交付卡的「文件验收」可在本轮结束后或重新打开聊天时查看。项目开发接口
`GET delivery-checks?thread_id=…&run_id=…` 按已保存的变更清单区分交付文件与输入文件，
关联原工具调用的验收结果，并检查当前文件的 SHA-256。打开已验证版本和下载都会再次核对摘要。
同一个输出已通过验收时，其他文件的失败仍有独立条目。当前文件已改动时会注明旧版本的结果。
「仍需处理的任务操作」显示原任务中未解决的其他操作及其原因，例如文档生成命令退出时的错误。
任务级错误单独显示，文件的验收结果继续按当前字节计算。
`POST delivery-checks/retry` 在原项目、聊天和运行范围内按 `check_id` 重验一条已保存的
Office 只读断言，记录对应的文件版本。命令型检查保留原始结果，重验产生的记录独立于原任务终态。

聊天末尾显示文件卡片及本轮变更索引；默认列出前三项路径及已记录的增删行数，可折叠索引或显示其余文件。每文件差异须单独展开，二进制/未保存差异不编造行数，删除项不可打开，不提供没有真实回滚闭环的撤销按钮。未知二进制提供下载，PPT/PDF/Office等复用
现有产物查看器，普通文本复用编辑器并支持行列定位，PNG/JPEG/GIF/WebP使用隔离图片
对话框。旧回复或明确正文链接中的文件名只提供“请求打开”动作，点击后才由宿主验证，
模型文本不构成存在性证明或新增权限。同名多目录文件不猜测归属，完整相对路径优先。
正文中的 Markdown 文件链接与反引号文件名优先匹配本轮已记录的文件路径。无对应交付记录的裸文件名
仅在当前主目录与已登记附加目录各自的顶层查找，唯一匹配后打开。正文使用完整项目相对路径或附加目录路径时直接核验目标。
项目外生成的文件须将所在目录登记为附加目录后才能在聊天中预览。
未保存编辑草稿时禁用跨文件入口，切换聊天/项目后丢弃迟到的打开结果。

`GET /api/runtime/projects/{id}/dev/file-target?thread_id=&path=&run_id?`返回当前
`path,name,size,kind,version,mime_type`；`file-download`接受同样参数及可选`version`，
返回额外base64 `data`，最多20MB。二者沿用配置门禁和项目范围：接受项目相对路径、
`@root/<id>/...`及处于授权目录内的绝对路径，拒绝URI、越界、敏感路径、非普通文件及链接。
已记录的交付文件及变更提供`run_id`，核对原运行/可见历史、原工作目录和保存的目录授权身份。
未匹配交付记录的正文引用按当前项目授权核验。下载版本变化或
读取期间路径/目录身份改变会拒绝。正文`file:`链接仅由客户端解析成本地路径后走该入口，
不会把任意`file://`交给浏览器或系统。HTTP(S)外链行为保留。

不提供自动回滚、二进制diff或凭模型文件名补造旧交付清单；已有文件的打开/下载不代表
原任务通过验收。源文件被删除、目录授权撤销或工作树被替换时，历史保留记录而打开失败。

文件面板打开 XLSX 时默认显示连续滚动的工作表，工作表标签位于底部。预览读取
产物接口返回的工作表 `column_widths`（按从 1 开始的列号记录 XLSX 宽度），
省略宽度的列使用默认值。编辑从文件操作菜单进入，重算按钮随编辑模式显示。
PPTX 默认使用演示画布，文件树可从产物菜单打开。左侧页标与方向键切换幻灯片。画布可完整容纳当前页时，上下滚轮也可翻页。放大超出画布后，滚轮平移当前页。顶栏提供适应窗口、缩放、全屏放映、编辑和下载。请求修改把当前页或所选对象加入提问。版式 PDF、版本历史和共享编辑通过高级操作访问。宽屏分栏中聊天标题与文件标签共用顶栏。Markdown 默认以独立文档样式渲染正文，文件树可按需展开，宽表在表格内横向滚动。显式行号跳转和查看源代码打开编辑器。

文件面板按路径保留已打开的产物标签。切换标签会保留已加载的预览状态和未保存草稿，关闭当前标签后选中邻近标签。HTML 默认在文件面板全高显示互动预览，和 Markdown 共用文件工具栏样式。顶栏可切换源码和文件树，文件菜单提供编辑、下载、预览引用及高级操作。预览沙箱继续隔离网络和宿主接口。

## 文件面板只读搜索（0.6.4）

`GET /api/runtime/projects/{id}/dev/files/search`沿用开发面板认证、`thread_id`和工作树/附加目录授权。`q`必填，去首尾空白后为1–500 UTF-8字节；`kind=path|content`默认path；`limit=1..500`默认200。可选`glob`文件掩码最多500字节，匹配相对路径或文件名；content支持`case_sensitive=true`、`word=true`、`regex=true`，默认字面、不区分大小写。path为忽略大小写的按空白分词子序列匹配，覆盖未展开目录。

返回`root,query,kind,results,limited,scanned,skipped`；path结果为`path,name`；content结果为`path,line,column,end_column,text`，行号和UTF-16列从1开始，text最多600字符。UI内容搜索取前100个匹配行。读取范围仅限当前已授权主/附加目录，跳过软链接、受保护路径以及`.git/node_modules/target/.agent-state/.agent-tmp`目录；不读取真实模型凭据或运行模型。遍历深度40、最多30000项、文本单文件240000字节、总读取32MB，并在迭代间检查2秒预算；目录/底层I/O不构成硬实时保证。结果或扫描受限须返回limited，不能据此声称“没有其他匹配”。结果按路径和行排序，文件系统不写入。

搜索复用当前scope解析及配置门禁，以阻止目录授权修改穿过正在执行的读取；在阻塞任务池中扫描。该HTTP入口只供用户面板，不注册为模型工具。UI取消/切换scope丢弃迟到结果；服务端已开始的有界读取不会因浏览器取消而中断系统调用。

2026-10-29 新增的工作树/Git交付、浏览器、富产物、插件包、远程、媒体、导航及
桌面发行契约集中在 [app-parity.md](app-parity.md)。下文保留原有基础运行协议；新增
支持范围及替代旧限制以该文档为准，验收状态见 migration.md 与 testing.md。

可选RunRequest.expected_workspace用于经审核的语音/任务目标：在配置gate内、创建执行目录或发起模型请求前与当前thread的canonical root精确比对；变化拒绝。省略字段保留旧客户端行为，幂等指纹仅在提供时包含该约束。原始请求及历史证据保留该字段，返回的run_options和后续普通聊天默认选项不继承它。

跨项目语音另可提交 `expected_project_fingerprint`，绑定canonical主目录、完整附加目录授权及目录身份。与 `expected_workspace` 一同在运行副作用前核对；线程创建与队列输入也各自验证。旧客户端省略时保持兼容，目标后的普通run_options不继承这项审核约束。当前产物草稿、外部编辑器和远程拓扑协议以 [app-parity.md](app-parity.md) 为单一范围说明。

语音输入使用独立 `POST /api/runtime/projects/{project}/dev/dictation`，正文为 `thread_id`（可省略、null、空字符串或现有聊天ID）、`root`、`expected_project_fingerprint`、`request_id`、`confirmed:true`、base64 `data`、`mime_type`、`duration_seconds`。这是固定转写的宿主入口：在配置gate内重新核对canonical根与完整目录授权指纹，才可跳过普通媒体的文件写入忙碌屏障和聊天必填条件；不会创建聊天、模型运行或修改项目文件。转写仍默认关闭，沿用媒体模型/当前供应商配置、10MB/60秒界限、不可重放请求ID及未知回执规则。响应为既有媒体回执，增加 `purpose:"dictation"`，保留 `kind:"transcribe"`；无聊天时回执 `thread` 为空，可用相同空scope的 `GET /dev/media`、`GET /dev/media/{id}` 与 `POST /dev/media/{id}/cancel` 查询/停止。普通 `/dev/media/*` 不接受正文开关绕过原有屏障。

主机语音租约 acquire 的 `purpose` 缺省为 `voice`；显式 `dictation` 才允许空 `thread_id`，并强制提供当前 `expected_project_fingerprint`。两种用途共享一份独占租约，公开回执包含purpose但不返回token；仅首次获准的拥有者获得token，后续控制仍验证实例、代次、token及根/授权身份。dictation租约不能transfer，voice租约也不能通过transfer改变用途或转到空聊天；必须先停止并释放再重新获取。

## 聊天上下文只读统计（0.6.2）

0.6.10摘要浮层沿用当前聊天的附件、子智能体和Git统计；统计口径可从变更行提示或卡片更多菜单查看。来源项展开本聊天的工具列表，“查看全部”在有任意来源时提供，不直接跳转插件管理。MCP宿主在已核对当前能力、实际调用成功且`isError != true`后追加`tool_source`事件，携带`call_id`、`source.{plugin,connector,remote_tool}`及`connector.{id,name}`，不包含认证头、参数或返回正文；拒绝、连接失败、未知结果不会生成成功来源回执。来源与历史事件一起保存，刷新可恢复，旧事件仍兼容。

`GET /api/runtime/projects/{project}/dev/git/summary?thread_id={optional}`沿用开发面板的聊天、项目及根授权解析。返回`root`、`branch`、`files`、`additions`、`deletions`、`binary_files`、`untracked_files`、`hidden`、`basis`。有HEAD时`basis:"head"`，按工作目录相对HEAD的净变更计算，不重复相加暂存与未暂存；首次提交前`basis:"index"`仅统计已暂存行数。未跟踪和二进制文件不猜行数；保护路径排除并计hidden。沿用Git进程、输出及时间上限，禁用external diff/textconv。统计不作为写入授权，评审重新解析scope；非仓库或超限显式报错，不伪造零值。

## 开发宿主首发

Cargo会在准备测试时刷新宿主可执行文件的inode，内容/mtime相同也不代表已执行过。
Workbench单体宿主包含官方app-server，未裁剪开发镜像的大符号表会显著增加macOS
新镜像加载成本。工作区Cargo配置对codex-workbench包的dev/test采用现有dev-small
同样的 `strip="symbols"`，保留优化级与debug assertions；其他包及release/profiling
配置保持原样。运行仍走原Tokio启动、监督和回收链路，不靠预热、重试或放宽截止。

原附件首条就绪消息仍限制15秒；新增startup用例复制未执行过的镜像，要求包含spawn、
就绪消息和真实health API的总时间小于15秒，并核对回收。需要符号排查时可以临时
覆盖对应包的strip设置，例如 `cargo build -p codex-workbench --config
'profile.dev.package.codex-workbench.strip="none"'`（测试对应profile.test）。
该调试选择会恢复大镜像，不用于首发性能门禁；默认开发/回归产物保持裁剪。验证与历史失败见
[首发修复报告](../analysis/host-first-start-20261028/report.md)。

## 内核与模型

对话运行路径为 Electron → Rust 产品适配层 → 独立本地官方 app-server → Codex
内核。唯一对话 facade 位于 `runtime/app_server.rs`：以同一二进制的 `app-server`
模式启动官方 `codex_app_server::run_main_with_transport_options`，通过私有 stdin/
stdout 的 JSON 行协议调用 initialize、thread/start/resume、turn/start/steer/
interrupt、动态工具/用户提问响应与记忆模式设置。官方协议源码位于
`codex-rs/app-server-protocol`；产品层不再直接创建主/子对话 ThreadManager。

官方服务负责推理循环、上下文、rollout 和原生 Agent Controller；工作台保留 UI、
产品数据、授权审批、工具执行、证据、预算与验收。后台记忆学习仍使用宿主独立
调度的官方 writer API（没有等价的官方手动运行 RPC），并保留原任务/租约/预算
契约；不同时启动 app-server 的自动学习流水线。命令与沙箱辅助进程继续由官方
执行器创建。

每次运行拥有独立 app-server，绑定原 kernel-home 和 rollout 映射。启动先通过
私有管道传递无提供商密钥的宿主快照，子进程再进入官方 JSON-RPC 服务；不接受
任意 PATH 二进制、外部监听端口或隐式用户 CLI 账号。模型目录临时文件在私有
`data/app-server-runtime` 下，正常结束清理，不迁移/重写旧聊天及配置。

必要的显式宿主接口以精确补丁跟踪：启动时安装扩展、在每次根/子任务/冷恢复前
应用白名单并与既有上限取交集，保留隔离内部会话的原规则。普通官方服务未安装
该宿主接口时行为不变。生命周期回调使用每运行内存 token 绑定的 loopback 入口，
保留 Host/Origin 校验；token 不进入工具环境、模型上下文或命令行。回调不可用
时子进程停止，不能脱离宿主继续执行。JSON 行帧上限32MB，未知响应 ID、截断帧、
断线及超时均失败，不重连重放已发送操作；取消/退出先收束宿主调用并停止、回收
子进程。成功主任务的已启动后台服务仍保留原宿主生命周期。

内核使用独立的 `data/kernel-home`。内部 provider 指向当前运行的本机网关，
`requires_openai_auth=false`。真实密钥仅由网关发送给所配置的提供商。网关将
Chat 消息、函数调用、输出和流式结果转换为 Responses 事件；按调用 ID 保存
提供商返回的 `reasoning_content`，供后续工具轮次使用。Responses 按原协议转发。
模型地址支持根地址或同协议的完整 Chat Completions/Responses 接口地址，主任务和
审查使用同一解析函数；完整地址与所选协议不符时拒绝保存。模型请求超时与连接
错误分别报告；这些错误不撤销已经执行的工具操作。
提供商失败响应保留标准 Retry-After（秒数或 HTTP 日期），供内核重试路径遵守
等待期限；不转发上游私有错误详情。429 单独说明模型接口限流，终态保留既有工具
证据，不将模型重试解释为再次执行桌面操作。持续限流仍会结束本轮，不能保证恢复。
托管搜索和非函数工具不在工作台能力声明中；浏览器图片通过本地动态工具返回，模型图片能力需显式启用。

工作台通过官方 `ContextContributor` 在每个 turn 注入本次运行的规则与能力快照，
包括当前权限、执行模式及 PTC 工具目录。恢复旧聊天时也重新注入，升级新增工具或
权限变更不依赖历史中的开发指令；保留原 rollout 和对话历史，指令注入复用官方扩展。

模型配置与角色模型在运行开始时固定；运行中拒绝修改。MCP schema 和授权生成
能力快照，调用前重新核对连接/插件版本。停用或变更权限不会给既有运行增加权限。
Key 和 MCP Token 不从配置查询 API 返回。数据目录权限为 0700，配置/数据库为 0600。
服务绑定本机地址；检查 Host/Origin，允许工作台地址与开发界面 5175。

## 结构化附件

聊天首发、steer、消息队列和 composer 草稿均支持可选 `attachments: [{id}]`；旧客户端
省略该字段继续按纯文本处理。输入可以只有附件。选择本机文件或项目文件后由宿主保存
不可变快照，字节放在私有 `data/attachments`、元数据放在现有 entities；请求、草稿和
队列只保存 ID，不复制 base64 或在发送时重新读源文件。移除附件仅移除引用，不删除已留证
快照。当前没有快照自动垃圾回收；其生命周期随工作台数据目录保存。

用户 API 复用 developer scope：`POST .../dev/attachments` 接受 `files:[{name,data}]`
（标准 base64）或 `paths:[项目相对路径]`。项目选择复用浏览器上传的路径/敏感文件/软链接/
读取版本检查；附件本身不调用浏览器或远程服务。支持 PNG/JPEG 和有效 UTF-8 文本；图片
每个最多2 MB、文本1 MB，每条输入最多5个、合计5 MB。图像真实解码、限制尺寸和分配；
不支持 PDF/Office 专用解析格式；HTML/SVG 等UTF-8源码只按文本预览，不渲染执行。媒体类型由快照验证
产生，不信任客户端声明。

附件绑定项目、选择时的聊天和规范目录。新聊天草稿的未绑定附件只能被首发使用，绑定与
创建运行在同一SQLite事务完成；拒绝请求不消耗附件。已有聊天不能用steer/队列认领另一个
新聊天草稿。首次worktree创建可保留项目草稿快照的来源身份；不会把它当当前工作目录中的
实时文件授权。`GET .../dev/attachments/{id}/metadata` 和 `GET .../{id}` 提供有scope校验
的元数据/文本或内联PNG/JPEG预览，后者核对快照摘要。分叉/回退后的可见历史可以查看原
附件证据，不能借历史继承获得在另一聊天重新提交该附件的权限。

发送前再次核对范围、字节、总大小和模型图片能力。文本文件作为带名称/摘要/ID的JSON参考
数据映射到官方 `UserInput::Text`，图片映射到官方 `UserInput::Image` 内联data URL，复用
当前Chat/Responses网关。用户附件不授予工具操作权限。首发、steer使用同一投影；图片能力
关闭时拒绝接受新图片输入，草稿仍可保留。队列覆盖旧run的附件字段，不能继承上一条消息的
附件；编辑/重排继续用原revision，幂等指纹包含非空附件ID和顺序。发送结果未知时保留原
未知/暂停规则，不自动重放。

UI复用项目文件picker与持久草稿hook，提供附件预览/移除及队列附件编辑；退出前flush同样
包含附件引用。提交前先保存草稿，只在接收成功后清除对应快照，期间新编辑不被清除。
新聊天仅在首发接收后激活，模型拒收时原项目草稿仍显示。历史首发从对应run request投影
附件，已接受steer从原事件回放附件。预览使用纯文本`pre`或已验证的内联图片，不执行HTML。

## 会话协议与状态权威

当前对话及会话查询复用版本匹配的 `codex-app-server-protocol` 类型。initialize
核对实际 home 后记录回执。已有绑定先 thread/read 校验真实 ID、持久路径与
NEXUS home，再按 ID resume，不传会覆盖 ID 的 path。新 legacy rollout 延迟到
首轮创建；首建只允许隔离目录内的合法路径及祖先，恢复时要求已有路径真实匹配。

| 接口 | 当前契约 |
| --- | --- |
| `GET /api/threads/{id}/session?cursor=&limit=20` | 官方 thread/read 元数据 + thread/turns/list 完整 item 分页，降序、1–100条；返回官方 opaque next_cursor/prev_cursor，不拼接/重写历史 |
| `GET /api/runtime/sessions?cursor=&limit=50&archived=false` | 官方 thread/list 持久数据库索引分页；已绑定会话不在不同inspection进程间切换文件/索引游标精度；只返回已知产品聊天绑定，不自动导入原生子任务/孤立会话；过滤后可出现空页，须按 next_cursor 继续 |
| 原 `GET /api/threads`、`GET /api/threads/{id}` | 原 UI 契约保留；附加 kernel_session 元数据观察，标记 observation_only。未绑定旧聊天返回 null，不伪造官方历史 |

宿主聊天/项目 ID、导航归档/置顶、运行与 UI 消息/事件、授权审批、预算、验收、
未知副作用为宿主权威；原生 thread/turn/item 与 rollout 为官方权威。
`kernel_session` 只缓存官方元数据/初始化回执，`kernel_turn` 保存 run 对应的官方
turn IDs；它们不生成第二份原生 transcript。内核 idle/notLoaded 不能覆盖宿主
failed/interrupted/needs_attention 或解决 unknown，UI 回放继续使用原证据事件。
宿主导航归档不移动 native rollout；查询 archived 参数指官方存储归档状态。

活跃聊天查询使用该运行的连接；空闲查询启用隔离 home 的受控短期 app-server，
不加载动态工具/writer，其初始化钩子拒绝 start/resume 推理。产品只暴露固定只读
查询，拒绝服务端工具/交互请求；不向 UI 暴露任意 RPC 转发。关闭/取消回收查询
进程。持久观察始终不表示进程仍存活，独立查询的 notLoaded 也不改变另一运行的
宿主状态。查询失败显示错误，不隐式启动一轮、重新提交用户输入或重放工具。

`thread/list` 添加显式 custom source kind，连同官方生成的 TS/JSON 和两种预计算
导出由 session-source-filter.patch 精确跟踪；
普通来源默认筛选不变，NEXUS 仍保留 Custom(nexus)，兼容旧 Exec 绑定。目录查询
可能遍历到没有产品绑定的记录，这些记录被过滤，不能借查询成为可执行会话。
native archive 仍是独立存储动作，宿主导航归档语义不变。

## 会话开发工作流

当前会话界面的“会话分叉、回退与工作目录”提供显式预览和确认：

| 接口 | 当前契约 |
| --- | --- |
| `GET /api/threads/{id}/workflow` | 当前视图的运行检查点、持久操作记录与未确认状态；保留原始证据 ID |
| `POST /api/threads/{id}/workflow/preview` | `{request:{action,isolation,before_run_id?}}`；action 为 fork/revert/handoff，isolation 为 shared/worktree；返回当前原生历史、宿主状态和 Git 提交/脏状态对应的 digest |
| `POST /api/threads/{id}/workflow` | 同一 request 加 `digest,operation_id,reviewed:true`；过期预览拒绝，同操作标识不同参数拒绝；已完成重试只返回既有结果 |

分叉、上下文回退与目录衔接都复用官方 `thread/fork`，按 ID 指定父会话，不提供
覆盖 ID 的 path/history。回退选定某宿主运行的第一个官方 turn，传 beforeTurnId，
再切换当前宿主聊天的原生绑定；分叉创建新聊天，目录衔接保留全部上下文并指定
目标 cwd。当前 Legacy 历史不支持官方原地 thread/revert，采用官方带边界分叉可
同时保留原 rollout，不手工改写历史，也不把“回退”解释成撤销文件或外部操作。
没有官方回合映射的旧运行不能猜测截断位置，未绑定旧聊天继续保留原数据。

准备连接是独立受控 app-server：无真实提供商凭据，provider 指向不可用的本机
端点；关闭 goals/协作/记忆流水线、清空动态工具并受只读策略限制，不能加载 MCP。
仅由宿主固定调用官方分叉，不发送 turn/start；确认退出后才发布新绑定。下一次
明确用户任务重新应用当前工具、权限、审批和能力快照，审批授权不随历史复制。

宿主 messages/runs/calls/events 和用量保持原样。`thread_history` 只保存前缀运行 ID
和本聊天后续运行边界，API 将原消息/轨迹投影到当前视图；未复制执行证据或删除
被隐藏运行。完整原始运行仍可查看；已隐藏的失败运行不能通过 resume 重放，原
completed resume 仍只返回旧 ID。新上下文首次明确运行继承最新安全进度、验收与
review 要求；已通过检查需重验，历史用量不重写，新任务按明确预算单独计量。
本地记忆偏好/版本绑定随分叉固定，目标文件版本和工具授权均重新观察/申请。

工作流在原生/Git 变更前登记 `workflow_operation` 和源/目标锁，原生结果、托管
目录和阶段持续留证，成功时用一个 SQLite 事务发布聊天/视图/原生绑定和完成回执。
断线、超时、错误或进程中断后未完成记录阻止再次变更及推理，不自动重放、导入
孤立会话或认定成功；操作记录保留供人工核对，读取原聊天/原生历史仍可使用。
存在未知工具副作用、未完成运行/后台服务、相关终端、未保存草稿或待发送/未确认
补充输入时拒绝操作，不能用改历史规避原有核对流程。

新 worktree 的创建、布局、所有权元数据和删除复用官方 WorktreeManager，根目录
仍位于原 `data/worktrees`，自动清理关闭；保留并校验原扁平绑定，不迁移旧目录。
官方库负责禁用 Git hooks/filters 与选择仓库；宿主继续管理显式审批、登记、源仓库
身份及路径校验。保留仓库内相对 cwd，新布局为 bucket/repository，执行根与
checkout_root 分别记录。普通首次隔离运行也复用同一分配器，未确认分配不自动重试。

目录衔接按预览中的执行目录 HEAD 创建独立目录，只取已提交状态；原目录的未提交
和忽略文件保留，不复制、不自动初始化或合入。切回项目目录保留旧 checkout，重复
衔接时旧登记转为独立 retained 记录。UI 成功切换后重挂文件/终端面板以更新作用域。
官方目录仍被任何聊天引用时不能删除；清理继续要求预览 digest、无活跃任务/终端、
无修改/未跟踪/忽略文件。旧扁平目录保留已有显式清理契约。

## 工具、质量与预算

所有动态工具通过 `tools::dispatch`；除原生协作工具和按配置启用的记忆读取工具外，
其他内核工具被启动策略排除。本地文件变更、命令、检查及服务进程按当前权限自动执行或申请额外权限；非只读 MCP及外部服务继续使用工作台审批。命令使用`/bin/sh -c`支持shell语义，实际权限由官方执行器的OS沙箱强制约束；完全访问启用前必须明确确认。文件工具仍保护工作台数据与敏感路径。

## 权限预设与实际授权（0.6.5）

`permission_mode=full-access`仍要求`full_access_approved=true`，普通本地工具和本地Hook命令不再进入宿主逐次审批，命令映射`PermissionProfile::Disabled`。`workspace-write`在项目授权目录内自动执行本地修改、命令和检查；网络默认Restricted。`read-only`保持既有工具上限：可读工具及额外读取申请，不允许写工具或命令。外部服务和原生设备独立授权不变。

输入框中的权限选择保存为当前执行项目的默认权限。`PATCH /api/runtime/projects/:id/permissions`接收严格的`{permission_mode:"read-only"|"workspace-write"|"full-access",full_access_approved:boolean}`，完全访问必须明确确认；无项目聊天不支持完全访问，关闭/不存在的项目拒绝保存。保存使用项目配置互斥门和既有SQLite实体，不依赖浏览器存储；`GET /api/runtime/projects`在每个项目的`permission_preset`返回规范化预设，旧项目缺省为`workspace-write`且不批准完全访问。保存成功后才启用；读取/保存期间禁止新任务，失败保留原选择。新建或切换聊天按实际执行项目恢复，刷新、独立窗口和宿主重启后保留；同源窗口收到设置变更后重新读取宿主预设，不采用通知中的权限值。不从侧栏归类项目或历史运行请求推断权限。跨项目迁移仍对迁移聊天执行现有首次降级，不改写任一项目默认值；普通API运行仍须显式提交所选权限并通过原验证。以下额外权限的turn/session有效期独立，临时目录/网络授权不会因此持久化。

`wb_request_permissions`（PTC名`request_permissions`）接收`{reason?, permissions:{file_system?:{read?:string[],write?:string[]},network?:{enabled:boolean}}}`，复用官方`RequestPermissionsArgs`解析。最多16个现有绝对普通文件/目录；显示前canonical化并固定dev/inode或平台创建身份。拒绝、取消、路径替换、项目目录集合/工作树身份变化或审批期间撤销不会创建授权。受保护路径仍经过宿主检查。

沿用`approval_required`/`POST /api/approvals/{id}`，权限事件增加`permission_request:true`、`risk:"permissions"`、`permission_paths:[{path,access:"read"|"write"}]`、`network`及标准化`permissions`。客户端只提交`{approved:boolean,scope:"turn"|"session"}`；兼容`once`为turn，拒绝旧工具审批的run范围混入目录授权。服务端仅采用冻结请求中的实际路径与权限，审批回复不能扩大它们。返回实际`permissions`、`scope`和`granted`；持久化`permission_decision`仅作证据，不在重启时恢复授权。

受限模式的额外权限请求先执行`PermissionRequest` Hook，再取得人审互斥许可；Hook拒绝会阻止请求，Hook允许仍须用户在权限卡批准，不替代用户授权。

turn授权属于当前工作台run及其子作用域，结束后撤销；session授权绑定聊天、项目、执行根及完整项目目录身份指纹，保留在内存，不传给其他聊天/分叉，不在重启后复原。命令沙箱和文件读写共同消费同一权限快照；只读模式不使用旧写授权。命令的权限撤销令牌覆盖前台与后台进程，撤销/本轮到期会取消依赖它的执行。工具修改仍校验observed版本、CAS和未知结果，扩展目录不引入AGENTS/Skills/项目配置。

`GET /api/threads/{id}/permissions`查看临时授权；`DELETE`撤销本聊天所有额外授权并记录`permission_revocation`，不改变用户选择的完全访问模式。任务设置提供同一入口。`wb_run_command`另接受`sandbox_permissions:"use_default"|"require_escalated"`及`justification`；受限模式显式升级必须经工具审批，批准只给该次命令及其后台执行关闭沙箱，不改变后续默认权限。完全访问不重复审批该参数。

受限执行仅为正常系统工具增加公共DNS/SSL配置与证书读取；macOS `/var`、`/tmp`、`/etc`别名只允许相应符号链接inode和祖先元数据，不授予其他目录内容。OS的TCC和组织限制仍独立于应用审批。

文件与命令的执行适配位于 `src/execution`。前台命令与后台服务共用官方
`build_exec_request` / `execute_env`，由官方选择和执行 OS 沙箱、回收进程组及截断
输出；工作台映射权限档案、过滤环境变量、维护 scratch、审批和服务端口授权。
受限 macOS 服务仍只添加所选 localhost 端口的 bind/inbound 例外。显式根策略
另外复用官方 minimal 中对根目录 inode 本身的 literal `/` 读取许可，以支持
系统 dyld 启动；不授予根目录子路径读取，也不引入 minimal 的其他系统路径、
平台 syscall 或 scratch 授权。超时从官方带输出的错误中取回结果，
保留 exit/输出及未知效果；信号终止也按未知效果留证并阻止同类重放。

Codex CLI 本身也提供沙箱、审批策略和命令执行策略；这些不是工作台独有能力。
当前工作台以动态工具白名单配合宿主审批，因此内核的 `AskForApproval::Never`
不等于绕过工作台审批，也不授予退出沙箱的权限。不能单独开放官方 Shell/补丁工具
来替换动态入口，否则会绕过本产品的版本、恢复、留证和预算契约。

文件读取/搜索正文、删除和建目录复用官方 `LOCAL_FS`。文件工具继续使用
`safe_path` 宿主范围检查，不把进程沙箱误称为原生文件 API 的保护机制；全访问
仍拒绝工作台数据和敏感路径。普通文件读取同时校验元数据与流实际字节，最多
1,000,000 字节。`grep` 可先定位行号，`read_file` 从指定行默认读取 240 行，
最多 400 行、240,000 字节，窗口读取成功后登记整文件版本。精确替换的旧、新片段
各限 240,000 字节，结果文件仍限 1,000,000 字节。无效 UTF-8、目录/设备、读取
失败或窗口超限不能登记新版本，只有 NotFound 可视为新文件。规则文件超限会跳过，
搜索超限文件继续跳过。目录遍历仍保留现有排除项和
不跟随链接语义；官方 walk 尚不能表达这些剪枝规则。原子替换继续复用宿主
`atomic_write` 的临时文件、权限保留、fsync 和 rename；移动保留 rename。官方文件
接口没有同等原子提交/移动语义，不能用普通覆写或 copy/remove 替代。
`apply_patch` 仍为唯一 `old_text` 精确替换，保留 CRLF、Unicode 和末尾无换行，
不隐式改成官方的行补丁格式。

文件修改要求读取当前版本；恢复拒绝覆盖后续修改。读文件返回有限行范围及适用的
AGENTS.md。完整结果保存为证据，大结果向模型提供预览和分页读取引用。PTC 只支持
有限 AST，代码最多 8000 个 Unicode 字符（含空白、注释和字符串，不按 UTF-8
字节计数），最多 40 条顶层语句、240 个解释器计数节点、12 次底层调用（串行与
并发合计）；限制同时出现在 `run_code` schema/描述和运行时校验中。
`call_tool('工具名', {参数对象})` 和 `tool_call` 恰好接收两个位置参数；后者仅构造
供 `parallel` 使用的描述，无参数工具也须传 `{}`。禁止 import、属性/方法调用、
循环、函数定义、关键字参数及任意 Python 函数（包括 `open`），不允许嵌套 `run_code`。
批量读取已知文件时，逐个列出 `tool_call('read_file', {参数对象})` 并交给 `parallel`；
需要按顺序执行的操作逐条写 `call_tool`。工具说明和 `for`/`while` 校验错误均提供批量读取示例；
循环校验失败时整段程序尚未执行，可以改写后再试。
需要执行 Python 脚本时，将脚本保存为文件，并通过本次目录中可用的 `run_command` 在现有权限下运行；
工具说明和 `open()` 校验错误会提示这一写法。
非法函数、方法、关键字参数和工具调用参数数量在整个程序执行前检查；错误返回
具体原因和正确写法。工具名称和参数对象的类型在求值时检查；不要据此重放先前已成功的操作。
超长代码错误仅返回计数与拆分建议，不回显整篇文档；长文应分次受控编辑，每次修改
前读取当前文件。字符串拼接/重复最多 40000 字节，列表拼接/重复最多 40000 项。
并发只允许无副作用工具；原生并发上限 8。
PTC 的 JSON 返回预算以 40,000 字节为基础，叠加本次底层工具已返回且已保存的
原始结果字节数，整体最多 4,000,000 字节；串行和 parallel 使用同一计数。
正常大页面/文件结果可直接返回，完整证据保留，向模型仍使用既有紧凑投影。
表达式/序列构造的限制不放宽；超出工具实际数据额度的重复扩张仍拒绝。

模型完成一个 turn 后，另行检查 Todo、失败操作、未知副作用和验收项。
`file_exists`、`file_contains`、`file_equals`、`check_passed` 为客观检查，`manual`
保持未验证。已有验收不能被工具覆盖或削弱。修改使旧测试通过证据失效。审查最多
两次，中间允许一次修订；审查不能覆盖客观失败。未解决事项终态为 `needs_attention`。

纯文件任务可在最后一次前台 `run_command` 传入 `delivery_check`。模型提供全部交付路径和预期标准输出，命令需读回实际文件、检验用户要求并输出计算结果。expected_stdout 匹配全部标准输出；测试逐项记录日志时可改用 expected_last_line，精确核对最终一行。两种模式均要求成功退出。宿主核对真实退出码、标准输出（忽略末尾换行）和校验前后的 SHA-256，结算时再次读回文件。版本或范围变化会反映在终态事件的 `delivery.verification` 中。校验回执也保留在工具记录里。

单个 Office 交付也可在 `artifact_open` 传 `delivery_check`。其中 `contains` 检查解析后的正文或公式，XLSX 的 `sheet` 和 `scenarios` 指定工作表、各场景的输入及预期显示值。公式引擎在内存中重算。调用方已经给出全套精确文件内容（`file_equals`）时，宿主可直接比对全部实际字节。

`create_presentation` 的每页可用 `table` 提交等宽的二维字符串数组。首行是表头，表格和文字均可在 PowerPoint 中继续编辑。PPTX 交付检查会定位表格中的不可见文字，以及前景和背景均为确定 RGB 且对比度低于 3∶1 的文字，返回页、行和列。主题继承、渐变和文字特效等情况仍需在目标 Office 客户端验看。

Office 验收后清理本轮临时文件，或代码验收后删除该次命令直接运行的临时测试脚本时，宿主会再比较原始基线、全部变更和交付版本。只有交付文件字节一致且变更清单由已核验文件完全覆盖时才可完成。未清理的额外输出、删除原始输入和改写交付物都会阻止这一收束。

修订稿的同一份回执可以同时核对输入原件、第一版与新交付。宿主复验回执所列每个文件，并检查实际变更是否都在已验证的路径中。

代码验收支持从项目目录运行测试脚本并过滤输出。宿主对识别的 `grep -v`、`tail` 管道检查各段退出状态。取得回执后，清理该脚本并用受支持的 `git status`、`git diff --stat` 等命令查看变更，仍可按最终文件指纹结算。

代码任务的正式命令检查按命令、完整断言、路径集合及可取得的验证脚本摘要分别记账。同文件上的其他断言通过，原失败仍独立保留。宿主可从同一轮前台记录识别两种等价补验。一种是 Node 加载项目模块时误把相对路径当作包名，同一脚本改用该文件的绝对路径后通过原断言。另一种是旧 Python 解释器在原件已有的语法上报错，随后兼容解释器成功解析全部原目标，宿主还能按回执复验最终文件。等价补验在 `delivery.verification.recovered_checks` 记录失败和通过两次调用的编号。整包导入、行为断言和测试套件仍须各自有对应证据。

代码已有实际改动且存在失败检查或失效回执时，宿主可在审查前给同一对话一次补验机会，提供当前改动、回执覆盖情况及可定位的失败调用。补验沿用原权限、审批、时间和 Token 预算。终态取决于补验后的文件与执行记录。历史任务保留原始终态。

Office 交付覆盖本轮全部变更时，宿主还会对照工作区基线和工具回执，识别已被成功交付取代的生成器启动失败、可选环境探测及临时清理失败。识别出的历史失败保留在执行轨迹和 `delivery.verification.superseded_failures` 中。实际验收断言、待审批事项与未知副作用仍参与终态判定。

本轮新建的 Python 生成器如果在解析阶段失败，修正并成功运行后可与随后验证的同一产物对应。临时脚本在全局临时目录创建、启动均被明确拒绝时，宿主可对照项目内等价生成器的成功执行、文件校验与清理记录。两条路径都保留原始失败审计。若已验证全部交付文件但仍有必需检查失败，最终说明会同时显示文件验收结果和未通过的操作数。

受限命令通过每次调用独立的 `TMPDIR` 运行临时测试和生成脚本。同一命令内可以创建和清理嵌套目录，命令结束后由宿主回收。Python 默认不在项目内写入导入产生的字节码缓存。需要跨调用复用的文件应按其用途显式安排位置。

声明为 `probe:true` 的可选环境探测若返回确定的非零退出码，仍留在运行轨迹中。当校验回执覆盖本轮全部文件变更时，该探测可由最终验收收束。必需检查、未知副作用和人工验收各自约束最终状态。对于本轮已完整验证的纯文件交付，如果仅下一次主模型请求超出 Token 预算，工作台可直接交付文件并在终态保留预算原因。时间到期、用户取消、需要审查或仍有未完成事项继续使用原有状态；旧运行的终态保留。

Token 请求先预留预算，提供商 usage 可用时按实际数记账，缺失时估算并标记。
内置子智能体与主任务共用本次运行明确设置的网关预算和时间期限；普通运行不设置模型请求总次数上限，也不因相同工具结果的次数自动暂停或注入额外指令。模型是否继续请求和何时压缩上下文由官方内核决定；取消、模型上下文窗口、供应商限流/重试及具体工具的单次超时继续生效。
并发请求的 usage 快照与预算扣减串行提交，模型请求归档使用各自的唯一轮次；
停滞计数仅保留为诊断，子请求仍计入本次运行的总请求次数。插件检查agent仍受项目已审核的专用max_turns约束，该约束不用于普通主任务或子智能体。
主任务连续四个工具回合只检索、读文件或查看 Git 时，宿主给下一次模型请求补充一次行动建议。
一次 PTC 批量读取归入同一个回合。命令明确非零退出且报告缺少依赖时，会建议核对环境并运行覆盖实际实现的局部检查。
这些提示保留原权限、预算及已有失败记录，分别陈述局部检查与整体验收的结论。
`budget_tokens:null`为不设置宿主累计Token上限；`budget_seconds`省略或0为不设置宿主总时长上限，正数为调用方明确设置的秒数。定时任务、媒体/App或插件检查的专用时限保持各自合同，不转换成普通聊天上限。未设置总时限时普通审批等待可持续到回答/取消，MCP等明确的交互时限仍生效。
聊天输入框发送新消息时不携带从历史请求回填的`budget_seconds`；旧运行记录及显式恢复中的正数时长保留，不改写历史配置或用量。
每次发送或恢复都会重置运行轮次、停滞窗口和当前轮标志，重新计算本次Token/时间预算；原任务、已设验收、待核对副作用和历史运行用量不清除，旧检查通过记录仍须重验。修正依据与原版证据见[预算对照报告](../analysis/budget-parity-20261102/report.md)。

### Todo 与用户提问

主模型在 native/PTC 模式均可直接使用内核官方 `update_plan` 和
`request_user_input`，由官方注册 schema、解析参数、执行控制工具和等待回答。
只额外放行这两个内核工具，不开放官方文件、Shell 或权限工具。默认模式显式启用
官方提问工具；该工具的 default-mode `isBlocking=false` 不改变工作台现有等待卡片。

`runtime/app_server/host.rs` 通过官方 ToolLifecycle 回调在真实开始/完成时记录调用，
把成功的 plan 转为原 `todo` entity 的 `items[].content/status`，发送原 `plan_update`
事件；未完成 Todo 仍阻止任务标记完成。运行说明包含当前已保存 Todo。最多50项、
单项1500字节的边界保留；超出宿主边界或持久化失败时暂停运行，不继续提交状态。
官方控制工具生命周期观察接口不能返回可恢复的宿主校验错误，因此此类 native
输入失败会停止本轮；兼容 dispatch 仍返回工具错误。调用结果、进度快照与证据
继续使用宿主存储，模型请求继续由同一网关预留/结算 Token 和共享时间预算。

官方 `RequestUserInput` 事件映射到原 `user_question` interaction、问答卡片和
`/api/questions/{id}`。卡片仍支持选项或自定义文本；UI 的单个文本回答映射为官方
`answers[id].answers` 数组，按官方 server request 的 **id** 返回；由服务映射回
对应 turn，证据仍用 **call_id / itemId** 关联。回答必须覆盖已展示的全部唯一问题 ID，空回答、未知
问题和错用审批端点在取走等待通道前拒绝，允许修正后重试。提问不是审批，不新增
授权；子智能体不能向主聊天提问，官方 handler 的 root 限制保持有效。

等待回答继续计入运行时间；取消/超时先使 interaction 落为 interrupted，再停止
内核。刷新保留同一 pending interaction；冷启动将旧 pending 标为 interrupted，
不自动重放问题或回答。`update_plan/request_user_input` 属宿主只读控制类，不因冷
恢复被误判为未知外部副作用。仍可能保留未收到完成回调的 executing 调用证据。

旧 `todo_write/read` 和 `ask_user_question` 的 dispatch/PTC 名称、已有 Todo 数据
保持兼容，并共用官方协议类型到宿主存储/UI 的适配。新模型不再收到 `wb_todo_write`
动态工具；同步官方提问要求非空选项，故纯文本问题继续用 `wb_ask_user_question`
（PTC 中用原名）。这不是把兼容入口也迁入官方 handler，亦不启用异步提问工具。

检查与服务可在 `.agent-project.json` 配置可信 argv：

```json
{
  "tests": {"backend": [["cargo", "test"]], "frontend": [["npm", "--prefix", "web", "run", "build"]]},
  "diagnostics": {"backend": [["cargo", "check"]]},
  "services": {"frontend": ["npm", "--prefix", "web", "run", "dev", "--", "--host", "127.0.0.1", "--port", "{port}"]},
  "setup": [["npm", "--prefix", "web", "ci", "--offline"]]
}
```

项目命令继承有限运行库读取权限，写入限于工作区，网络受限；依赖应先在工作区
准备好。普通沙箱不承诺支持所有工具链的全局缓存。macOS 服务进程只开放指定的
localhost 入站端口；Linux 隔离网络目前不转发入站端口。

## 自建浏览器服务（第一阶段）

Rust `browser::BrowserService` 按需启动 `workbench/browser/dist/server.js`，由
TypeScript/Playwright 执行浏览器操作，推理仍在嵌入内核。Node 进程仅继承明确列举的
运行环境，不继承模型密钥；监听 `127.0.0.1` 随机端口，每次启动生成内部 Bearer
Token，拒绝带 Origin 的请求。浏览器不连接 app-server；没有 Python 运行时。

内部 POST `/command` 接收 `session`、`run`、`call`、`tool`、`args`；身份由 Rust
从项目、聊天、运行及调用 ID 派生，模型不能指定会话。回复为 `ok/result` 或
`ok/error/outcome_unknown`。`/cancel` 按运行取消，在串行队列之外关闭该运行的
上下文并拒绝其后续命令；`/shutdown` 关闭浏览器和服务。父进程 stdin EOF 也触发
关闭。Rust 不会重试已发送请求；服务暂存最近 256 个调用的结果以去重。

工具为 `browser_navigate`、`browser_snapshot`、`browser_fill`、`browser_click`、
`browser_scroll`、`browser_press_key`、`browser_close`，具体参数以 `tool_catalog.json` 为准。导航只
接受无凭据的 HTTP(S) URL。除 snapshot 外均经过工作台审批；只读运行只能检查
已有页面，所有子任务均不可使用浏览器。浏览器网络与项目命令沙箱独立，导航及
页面脚本可能访问其他 HTTP(S) 地址，第一阶段没有按站点持久授权或网络隔离。

浏览器上下文按项目和聊天隔离、每个上下文串行执行、最多 8 个标签并选定一个活动标签；登录状态在
内存中。同一聊天的正常后续运行可继续检查已有页面。最多保留 32 个会话；
30 分钟空闲后关闭并移除。重启不恢复浏览器现场，也不重放操作。
每个快照含 URL、标题、可访问性树、`revision` 和元素 `target`；填写/点击/按键必须
携带最新 revision。树最多 24,000 字符、最多 150 个元素，截断会标记，大结果
完整存入工作台证据。模型收到的长页面投影保留 revision、可操作元素，优先保留
表单控件，整体不超过 8,000 字节；正文与遗漏元素明确标记，不能用通用字符串
预览替代操作字段。`browser_snapshot` 的 filter 按元素名称、标签、类型或角色
筛选，获取新 revision 与匹配 target。执行后返回新快照；点击返回成功不等于
目标业务已完成。批准的点击/按键打开新页面时自动跟随，关闭旧页面，继续保持单一
活动标签，保留原页；其他自行弹出的页面关闭。Enter 可提交搜索或表单。

操作默认超时 15 秒，可用 `WORKBENCH_BROWSER_TIMEOUT_MS` 在 100–60,000 毫秒内
设置。取消、超时或服务失联会收束页面操作；已开始的导航/UI 操作保守标记未知
结果，禁止盲目重放，未知结果阻止任务完成及后续浏览器可变操作（关闭除外）。
需核对目标系统的实际结果，并通过现有只读证据/恢复机制处理。主动取消/预算中断
仍关闭该运行的浏览器现场；浏览器操作本身超时同样收束。模型/提供商失败通过内部
`POST /finish {run}` 拒绝该运行的后续/排队调用，关闭仍在执行操作的上下文，但
保留已经完成、空闲的页面供预览、人工接管和新运行 snapshot。不自动重放操作。
终态失败文字会说明已确认保留的页面，并拆出网关 JSON 错误的可读信息。
正常完成保留页面；工作台正常关闭时主动关闭子服务。

默认后台 Chromium；`WORKBENCH_BROWSER_HEADLESS=0` 可打开独立调试窗口。
`WORKBENCH_BROWSER_SERVICE`、`WORKBENCH_BROWSER_NODE` 和
`WORKBENCH_BROWSER_EXECUTABLE_PATH` 可覆盖编译入口、Node 和浏览器可执行文件。
模型工具支持文本结构、可选截图图像、多标签与当前项目上传；仍不包括 iframe、
任意页面脚本、外部浏览器登录复用或原生桌面浏览器视图。

### Web 工作台画面与人工控制

右侧面板显示同一聊天的活动标签。Node 在需要预览时启动 CDP JPEG screencast，
缓存最新一帧；静态画面或导航后无新帧时补一次截图。固定视口 1280×800。
前端约每 250 ms 获取当前帧，以 frame_seq 跳过重复图像。页面/操作变化会更新
view_id，人工输入必须绑定已显示的最新页面身份。画面不传输音频，不等同于原生
浏览器标签页；普通预览帧不自动作为模型输入，也不存进聊天或数据库。显式截图工具的图像证据见下文。

`GET /api/browser/{thread_id}?workspace_id=...&after=...` 仅查看已存在会话，
不启动 Node/Chromium、不修改工具 revision，返回 ok/result，包括 open、busy、
url/title、view_id、width/height、frame_seq、tab_id/tabs、上传框摘要 uploads 及有新帧时的 JPEG base64 image。
响应不缓存。关闭面板/隐藏页面停止轮询，服务超过 3 秒无观看请求后释放画面通道；
浏览器上下文本身仍遵循 30 分钟空闲清理。切换聊天不沿用旧画面或输入请求。

`POST /api/browser/{thread_id}/input` 接收 workspace_id、input_id、action、
view_id 及该动作参数：navigate(url)、click(x,y)、scroll(x,y,dx,dy)、text(text)、
key(key)、back/forward/reload/close。navigate 可创建页面，其余使用已有页面。
人通过“人工接管”直接操作，区别于模型工具审批；模型活动运行期间 API 拒绝
输入，仅可预览。输入与启动运行共用配置门，服务与模型工具共用串行队列。
项目/聊天身份由 Rust 查验并派生，不向前端暴露服务 Token、地址或 CDP 连接。
子任务/已关闭项目/已归档聊天不能接入面板。仍执行本机 Host/Origin 限制。

人工操作使旧模型 revision 失效，下一轮模型必须先 snapshot。输入 ID 去重，
可变动作不自动重试；超时收束上下文并报告未知结果。SQLite 的 browser_input
记录仅保留动作类型、身份、发送时间、状态和去重结果（上传另存请求指纹），省略输入文本、键值、地址
与图片；发送后中断的记录不允许重发同一 ID。正在运行时取消仍关闭浏览器现场，
本阶段不实现“暂停模型并保留页面”的中途接管。

### 浏览器图像、多标签与上传契约

模型设置增加 supports_images（默认 false，持久化并公开能力标志，未自动探测提供商）。
启用后主会话目录才提供只读 browser_screenshot；内核 metadata 声明 text/image，
官方 core 保持不变。截图是当前活动标签 1280×800 viewport JPEG，≤500 KB、
每运行最多 16 张。工具返回同一活动标签的新结构快照、tab_id、browser_image；
JPEG 原始字节以 0600 写入 data/browser-images，SQLite 绑定 run/thread/project/root、
SHA 与页面信息，UI 事件仅保存引用与元数据，不携带 base64。原生/受限 PTC 共用
验证过的证据引用，内核 facade 在文本工具返回后附加 DynamicTool InputImage；
最多 4 张/工具返回，引用必须来自本运行且文件摘要匹配，不能伪造跨运行图片。
长输出投影保留活动标签、所有标签 ID、可操作控件及图片引用。右侧预览仍不会自动
送入模型；“截图交给助手”预填自然语言要求，发送后模型通过截图工具读取现场。

Responses 保留 typed input_image；Chat 网关把图像转换为 image_url 内容，先连续
提交所有配对 tool 输出，再附加带来源说明的 user 图像消息，避免打断工具配对。
不支持的媒体类型明确失败，不静默压成文本。关闭图片能力时禁止发送带图片请求。
图像按 4096 输入 tokens/张做保守预算估计，base64 不作为文本 tokens，实际用量
以提供商 usage 为准。内部 gateway body 上限 32 MB 供图像历史使用，其余 API
保持 8 MB；模型上下文和运行预算继续生效。截图意图明确时才保存图像证据，普通
实时预览帧仍为瞬态。截图/页面内容均为不可信证据，不构成进一步操作授权。

browser_tabs 是主会话只读工具；browser_tab_open(url)、browser_tab_select(tab_id,
revision)、browser_tab_close(tab_id,revision) 均按可变操作审批。tab_id 只能来自
本聊天 context；切换/关闭后返回新快照，旧 revision/元素不能跨标签复用。第一
个显式标签不留下空白页，批准的 click/key 弹窗保留原页并成为活动标签；未批准
弹窗关闭。关闭单个标签保留其他标签，browser_close 关闭整个 context。超时或
取消关闭整个 context，阻止所有在途/排队动作迟发；成功结束仍保留全部标签。
预览返回 tabs/活动 tab_id，带 tab_id 的 after 只跳过同一标签帧；切换重建 view_id。
面板人工模式可新建/切换/关闭标签，运行中仍只预览。

browser_upload(revision,target,paths) 只接受当前 snapshot 的 file 输入；隐藏 file
输入也可获得语义 target。不接受宿主绝对路径或任意服务端路径。只允许注册项目/
聊天实际工作目录内的普通文件，受保护/数据路径/软链接拒绝；1–5 文件、每个 10 MB、
合计 20 MB。Rust 在审批前读取并验证文件稳定性，固定字节 payload；审批明确显示
页面 URL、文件名/字节数与上传可能触发请求，批准后传递同一份内容（不会因随后
编辑文件而换内容）。Node 只接收文件名/MIME/base64 字节，不读取客户端指定路径；
有界请求 28 MB，setInputFiles 按原语义引用执行，可立即触发网站 change/上传请求，
未知结果禁止重发。文件内容不存入调用参数、UI 事件或 browser_input 记录。

人工面板上传复用 Rust 文件边界：浏览当前项目选择文件、选网页 file 输入，通过
input action=upload、view_id/input_index/paths 执行，上传指纹防止同 ID 换内容请求。
输入 ID 的未知结果仍不重试；tab_open/tab_select/tab_close 为新增人工动作。网页
accept 属性显示供选择参考，不作为强制 MIME 校验。尚不支持 iframe 上传、原生
文件选择器接管、下载、跨项目任意宿主文件或账户登录状态的重启恢复。

## 持久化与恢复

SQLite 保存运行、消息、事件、调用及快照。每个会话只能有一个活动运行。
浏览器断开不取消任务；事件以递增 seq 重新读取。`run_complete`、终态和助手消息
同一事务提交，终态后拒绝追加事件。工具结果与恢复快照也同一事务提交，并在进程内
串行提交进度，避免并发结果用旧快照覆盖新状态。
所有完成、失败、取消与暂停的终态事件统一携带耗时和完整运行详情，详情在终态
事务内从已保存事件生成。前端对旧版无详情终态保留已接收事件，不在结束时丢弃；
重新打开聊天仍从保存的事件还原历史详情。

聊天主视图按事件顺序显示助手段落与工具操作。app-server 适配层转发官方消息的
`assistant_message_started`、`assistant_message_delta`、`assistant_message_completed`；
这些事件携带 `item_id`、`turn_id`，开始/完成含 `phase`（`commentary`、
`final_answer` 或 null），增量/完成含 `text`。完成文本替换该段增量；身份跨模型
轮次保留。旧 `model_delta`、`model_token` 与 status 兼容事件仍保留；新界面优先
使用消息生命周期，旧历史回退到旧事件。最终结果与最后消息相同则只显示一次。
seq 去重用于事件重放；子任务文字不拼入主助手段落。工具按调用 ID 更新状态，
摘要可展开输入/输出，完整事件详情与轨迹仍可查看。失败和暂停也保留已显示段落。
前端按浏览器帧合并流式更新，较大的文字块在当前 Markdown 段落内分帧显示。
完成事件、隐藏标签页或减少动画设置直接显示已有全文。未展开的运行详情不生成轨迹行；仅跟随底部时
自动滚动，向上阅读时保留当前位置并提供“返回底部”。

调用阶段为 prepared / executing / finished。重启把活动运行标记为 interrupted。
恢复时 executing 的可变操作进入未知结果集合，不自动重放。成功只读调用可作为
核对证据；核对来源必须在当前恢复链中。MCP 请求发送后失联以及命令超时/取消会
留下未知副作用。未知结果和失败操作阻止完成。
同一会话对未完成运行直接发送后续消息，也会继承这条恢复链，不能借新消息清掉未知结果。

### Codex 内置多智能体

启用官方 multi-agent V2 和动态工具继承，使用 `collaboration` 命名空间中的
`spawn_agent`、`send_message`、`followup_task`、`list_agents`、`wait_agent` 和
`interrupt_agent`。创建、上下文分叉、邮箱、唤醒、结果通知和并发/深度限制均由
官方 Agent Controller 管理；宿主不再提供 `wb_subagent*`，也不再创建对应的
workbench 子 run。旧 role 字段仅供读取历史，新运行明确拒绝非空 role。
旧记录不删除，但不会自动迁移为内置子智能体。

宿主订阅内核线程创建事件，将子线程的动态工具请求交给现有 dispatch，再把结果
送回发出请求的线程。子智能体使用本次主任务的权限、审批、文件版本检查、工具
证据和共享预算；允许编码/命令工具，不再一律只读。主/子智能体的副作用工具串行
执行，文件已读版本按智能体身份隔离，防止另一个智能体的读取掩盖过期编辑。
浏览器、原生桌面和当前聊天的交互面板仍限主智能体。受限 PTC 模式也保留原生
协作工具，PTC 程序本身不提供另一个委派入口。

限定的 upstream 补丁使新建、完整历史分叉和冷加载的子线程继承父线程 ToolPolicy
及动态工具；已有更窄的显式子策略取交集，禁止通过内置 Shell 绕过宿主审批。
子工具调用 ID 带内核线程前缀，事件带 agent_id，原始子事件单独记录，子回答不拼入
主助手段落。只记录 kernel_agent 身份映射，不作为第二套调度器；内核 rollout 与
agent graph 保存协作历史。主任务结束/取消时关闭内核线程树，并等待在途宿主
工具清理后再保存终态；模型应通过原生等待/消息工具收集需要的结果。

自有提供商网关使用明文协作消息：Chat 将 collaboration 工具映射为
`nexus_agent_*` 函数别名，返回时恢复命名空间和明文参数标志；Responses SSE
也补齐缺失的明文标志。内核 agent_message 转换为带作者/接收者的 user 证据消息，
不会提升为用户授权；真实加密消息明确拒绝。子智能体继承当前提供商/模型，未开放
spawn 时的模型覆盖；旧工作台 research/code/tests 角色模型映射不再参与内置委派。

## 项目、扩展与调度

worktree 登记初始 HEAD。预览使用临时 index，包含新文件而不改变真实 index；
digest 覆盖差异、目录状态、源 HEAD 和初始化命令。源目录有修改或 HEAD 改变时
拒绝合入。初始化来自源项目配置且受沙箱限制；移除拒绝丢弃修改、未跟踪或忽略文件。
这些管理操作只有用户界面/API 可以触发，模型不能直接合入或清理。

MCP 的初始化、协商、SSE、请求 ID 匹配及工具协议复用官方
`codex-rmcp-client::RmcpClient`。每次发现使用一个临时会话完成全部分页，每次工具
调用使用独立临时会话，结束/取消时清理。默认保留 Legacy 配置入口；可显式选择官方现代协议、stdio 或浏览器 OAuth，
其生命周期与授权边界见下文“剩余能力收敛”。普通 HTTP 显式设置
`ProvidedByHttpClient`，包括匿名连接也不会回退读取 CLI/系统钥匙串凭据。

Workbench 的 HTTP 适配层固定当前连接的地址和 Token，不跟随重定向或环境代理，
不从环境变量补认证头。每个响应（JSON、SSE、错误正文）的实际字节上限8000000；
握手和工具活动时间最多30秒，会话清理最多2秒。交互工具的HTTP传输墙钟上限600秒，
表单等待由官方RMCP暂停活动计时，但仍受表单截止和运行总预算限制。SSE 返回匹配结果后即可完成，无需等待
响应 EOF。宿主流通过限定的 `mcp-body-stream.patch` 构造接口交给官方解析器，
该补丁不修改官方既有流的行为，并由 check-upstream.sh 精确核对。
错误或不配对的响应 ID 由官方客户端拒绝，可能关闭当前传输；不再沿用旧解析器
跳过错误 ID 后继续等待的宽松行为。已尝试的可变请求仍保留未知结果。

工具授权仍由宿主保存和判定，默认需审批，用户可明确设为只读或禁用；服务器的
readOnlyHint 不构成授权。接受本地 schema 引用，拒绝外部引用、认证头扩展、重复
工具名和分页游标，仍限制100个工具/20页。完全相同的 name/description/inputSchema
保留既有策略；工具描述或 schema 改变后重新默认需审批。重新连接的成功/失败结果
均以 compare-and-set 保存，不能覆盖等待期间变更的 Token、策略或断开状态。

每次发出非清理 HTTP 请求前再核对授权快照；审批后、握手期间的撤销也不能放行
tools/call。每个临时会话只允许首发一次工具调用；现代协议仅允许服务器发出的
input_required轮次进行一次续传，固定原name/arguments并匹配requestState和输入键。
发送前消费续传资格，即使失败也不能重发；404恢复不能重放原操作。已尝试发送的可变工具遇到错误/超时/取消仍记未知，
包括 SDK 转成 isError 内容的 HTTP 认证失败，避免改变既有 HTTP 失败分类；
保留证据并阻止重放及完成；正常收束且尚未尝试工具 POST 的取消不会伪造未知副作用。
native/PTC 仍走同一 dispatch、审批和证据，模型网关与共享预算规则保持不变。

插件清单元数据和标识校验复用官方 parser/model；宿主将现有声明式内联格式映射
为官方元数据，保留旧 ID、技能正文和连接记录。不把内联技能解释为文件路径，也
不自动启用包内 hooks、apps、安装脚本或远端市场；下文的受控 MCP hooks/App 由宿主单独授权。
官方包安装/全局配置由受控 app-server 管理，宿主保存原主开关、项目覆盖与恢复继承；
显式旧记录同步及操作日志见下文。

Skills 的项目目录发现、递归/隐藏目录规则、命名空间、元数据和产品过滤复用官方
`codex-skills-extension::HostSkillsService`；带 frontmatter 的独立导入复用
`codex-skills` 解析器。Workbench 只提供源目录和只读文件系统边界，不复制官方扫描
或 YAML 解析逻辑。三个项目根仍按 `.agents/skills`、`.codex/skills`、`skills` 优先，
同名保留首个 `local:name`，相同根内按路径稳定选择。官方递归加载替代原先每根100个
直接子目录的扫描，遍历上限跟随官方实现；正文和 sidecar 读取均限当前项目，单文件
最多240000字节，不隐式加载父项目、用户 CLI 配置或用户级技能。

项目文件须有官方支持的 frontmatter；无效/过大的技能不进入可用目录，其余技能仍
可用，API `errors` 和运行快照的 `skill_errors` 返回路径及原因。带 frontmatter 的
新导入校验失败时不写入。已保存的独立导入、纯 Markdown 导入及声明式插件技能保留
原记录/ID和全局主开关、项目覆盖，不在读取时迁移数据库。官方选择/注入扩展通过宿主资源提供器读取正文；
兼容的 `wb_skill` 和 PTC `call_tool('skill', ...)` 继续通过宿主 dispatch 留证；每次读取
重载目录并核对内容和当前启用状态，旧运行不能使用已停用或修改的技能。

定时任务支持原聊天续办及原独立只读用途，复用同一cron/时区和运行链路，详见下文
“原聊天定时续办”。重启保留中断证据，未确认的执行不自动重放。
后台进程的旧运行状态也标记为 interrupted，重启不会自动重新启动进程。
记忆是项目范围、有来源、可删除、带有效期的记录；当前文件和规则优先。

API 使用原工作台的 `/api` 路径与 NDJSON 事件形式，具体 schema 以
`web/src/types.ts`、`src/types.rs` 和 `src/tool_catalog.json` 为当前代码依据。

## Electron 桌面宿主

desktop/src/main.cjs 使用 Electron BrowserWindow 托管原 React UI，启动自有 Rust
适配进程，由其监督官方 app-server 子进程。启动前校验 build-info 的
app_server/desktop_host 标志（embedded=false），再选择随机 loopback 端口。
每次启动生成内存中的 WORKBENCH_DESKTOP_TOKEN；桌面模式的 `/api/*` 必须带私有
x-workbench-desktop-token，仍检查 Host/Origin。内核的内部 gateway 不改变协议。
非桌面 CLI 运行不启用这个凭据，也不监听 stdin EOF。

固定 app://workbench origin 保留界面存储。主进程协议只提供包内静态资源和同源
API 代理：拒绝其他 initiatorOrigin、越界/软链接文件访问，去除外来认证/Origin
头后向自己拥有的后端注入凭据；保留 NDJSON 流和取消订阅，不向 renderer 返回
后端地址或凭据。静态 CSP 只允许包内脚本，保持 renderer sandbox、contextIsolation，
关闭 Node integration/webview，限制导航和新窗口，外部链接仅接受无凭据 HTTP(S)。
preload 只暴露状态、目录选择、后端重试和菜单事件；IPC 同时校验主窗口、主 frame
和应用页 URL。权限默认拒绝，应用页可写剪贴板；浏览器服务使用独立 Chromium。

桌面进程持有后端 stdin，退出/崩溃后 EOF 触发 Rust 取消任务、关闭浏览器并释放
worker.lock；主动退出等待清理，超时才终止自己的子进程。macOS 关闭窗口隐藏，
保留任务/草稿，Cmd+Q 退出。single-instance 锁按客户端配置目录隔离，数据目录
仍受 Rust worker 锁保护。后端失败显示可重试启动页；启动页/主页面导航串行，
避免第二个 loadURL 中断第一个导航而误判启动失败。

包内带服务生产依赖和 Playwright Chromium，使用 Electron 自带 Node 模式执行
服务。Rust 仅向服务继承该模式标志及既有环境白名单，不继承桌面/模型凭据。
运行目录、打包及签名/平台边界在 desktop.md；原生浏览器视图与音频未实现。

## 文件、Git review 与用户终端

开发面板使用 `GET/PUT /api/runtime/projects/{id}/dev/files`、`GET .../git`、
`GET .../git/diff`、`POST .../git/stage`、`POST/DELETE .../git/comments[/id]`
和 `GET/POST .../terminals`、`GET/DELETE .../terminals/{id}`、
`POST .../terminals/{id}/input|resize`。当前字段定义在 `workspace.rs`、
`terminals.rs`、`git_review.rs` 和 `web/src/lib/developer.ts`；写入仍限用户面板，Agent 只读接口见下文。

Scope 从已登记项目和可选 thread_id 解析，拒绝已关闭项目、归档/子任务/其他项目
的聊天。独立目录只使用已登记 worktree，不接受前端任意指定目录；尚未创建的
worktree 显示等待状态。修改请求带读取时的 root；文件保存和 Git 暂存、终端
创建/输入/缩放在项目模型运行期间拒绝，并与启动运行共用配置门。

文件为 UTF-8 普通文本，上限 1 MB；沿用 safe_path 的数据、密钥和 Git 元数据
保护。目录列表最多 1000 项。编辑器支持多文件草稿、语法高亮、搜索、撤销及
Cmd/Ctrl+S，保留 CRLF。未保存草稿落盘与退出恢复见下方“持久草稿”，
临时缓存只用于未确认的保存和刷新恢复。
重新读取或关闭脏文件须由用户确认。未保存草稿时当前聊天不能启动新模型任务。
PUT 校验内容 SHA-256，先写同目录临时文件，再重读核对并原子替换，保留文件权限；
新建使用不覆盖已有文件的链接操作。保存软链接被拒绝。外部工具不参与本应用的
配置门，因此这是乐观并发保护，不能承诺阻止核对与 rename 间的外部写入。

Git 要求打开仓库根目录；命令使用 literal pathspec、禁用 hooks/fsmonitor、
external diff/textconv，剥离应用凭据与环境中的 Git 覆盖项。输出上限 2 MB、超时
15 秒。列表分已暂存/未暂存，显示新文件，重命名按删除/新增展示。暂存/取消暂存
可作用于整文件或服务器生成的单个文本差异块，校验 HEAD、该文件状态、两侧差异及当前内容的摘要；
取消暂存保留工作文件，支持尚无首个提交的仓库。不提供自动丢弃修改或提交。
受保护路径不展示。行级意见存入 SQLite，绑定 root/path、差异摘要、暂存侧、
旧/新行；差异变化显示过期。交给 Codex 审查只预填聊天，用户发送后 Agent 读取
实际文件与差异。受管 worktree 合入、初始化和移除前要求相关终端已结束。

用户终端为 Rust 的真实 PTY 和 renderer 中的 xterm，按项目/聊天/实际目录绑定。
共享壳层只有 content 与 bottom 两个控制域；left/right 表示内容面板相对聊天的位置，
不是第三条侧栏。终端允许 left/right/bottom，文件、Git review、浏览器只允许左右；
本地桌面视图尚无原版等价证据，保留原接入。内容面板和完整聊天/输入区位于底部
面板上方；终端不会插入消息与输入框之间。面板标签栏 40px、标签 32px、宽度
90–240px。底部默认 280px、最小 160px、最多主内容区一半；16px 顶部拖动热区，
双击复位，完成调整保存高度，拖至最小值以下隐藏。内容默认宽度由主区域尺寸计算，
最小 320px，给聊天保留 320px；无法容纳两侧时只呈现内容，退出后恢复完整聊天。
内容宽度使用 app-shell:right-panel-width:v3 比例偏好，兼容旧像素值。
字节依据、颜色推导与原版运行时限制见
[同版本壳层规格](../analysis/p0-p1-20261015/reference-agent/spec.md)。

壳层以 nexus:shell:v1 + JSON(projectId,threadId) 分范围保存内容身份、顺序、活跃
标签、显隐、方向、全宽和焦点；非法版本/类型/重复归属不会恢复。保留旧高度偏好和
terminal-selection 会话偏好供兼容、回退。用户打开终端复用已有会话，否则新建；
加号显式另建。恢复描述必须先匹配后端真实会话，失效描述只清理、不重启 Shell。
列表读取失败保留描述，重试只执行 GET；刷新不等同进程恢复。关闭终端标签调用
真实 DELETE，隐藏仅改变显示，切换/停靠不改变 PTY ID。隐藏后重新挂载 xterm
会补读后端保留输出，客户端选区/滚动位置不承诺跨挂载保留。文件容器关闭有脏草稿
确认，确认后仍保留持久草稿，重新打开可继续；这不等同丢弃单个文件草稿。
浏览器隐藏停止画面轮询；自动打开请求只消费一次，绑定触发的聊天。

最多 8 个会话，每个保留最近约 512 KB 原始输出。创建由用户点击触发，不自动启动
或重放命令。Shell 使用当前本机用户权限，独立于模型的 read-only/workspace-write
权限；仅继承 PATH、HOME、用户、临时目录和语言环境，设置 TERM/SHELL，不继承
桌面 Token 或模型密钥。Shell 自身的启动文件和用户主动运行的命令仍可读取本机
文件。输出 base64 字节和递增 seq，前端轮询重连/补读并提示截断；xterm 处理
ANSI、中文、粘贴、Ctrl+C 和尺寸调整。输入有 ID 去重，失败不自动重发；隐藏面板
保留进程，结束终端/关闭项目/退出工作台收集仍属于 Shell 的后代进程，
先清理它们的进程组再释放自身 PTY；已经自行脱离父进程的服务不保证被收集。后台任务不会因刷新或切换
聊天被误当成新命令；工作台重启不恢复终端。终端本轮只在 macOS arm64 验证。

### 逐块暂存与评审来源

`GET .../git/diff` 增加 `hunks: [{id,line}]`，line 为差异文本中零基行索引；
`POST .../git/hunk` 接收 root/path/staged/digest/hunk_id/thread_id，只接受服务器
当前快照的块 ID，不接受客户端补丁。取得实际 Git index.lock 的排他锁后重新
生成快照，将当前索引复制到临时索引，执行 cached apply/check（取消暂存 reverse），
再次校验差异，然后同步锁文件并原子替换索引。失败/取消释放自有锁与临时文件；
已有其他 Git 锁不删除。工作文件和其他已暂存文件保留。未跟踪文件、二进制、
模式变更使用整文件按钮，冲突禁止暂存。普通 Git 外部写入同样遵守 index.lock。

`GET .../git/refs` 返回最多 200 个本地/已有远端引用、50 个近期提交和
`default_branch`（仅已有远端 symbolic HEAD 或 main/master；不联网或猜本地分支）。
`GET/POST .../git/sources` 列出/建立评审来源，`GET/DELETE .../git/sources/{id}`
读取/解除关联，`GET .../git/sources/{id}/diff?path=...` 获取文件预览。来源绑定
project/thread/root。branch 接收 base_ref/head_ref（默认 HEAD），旧调用默认以
merge-base → head 比较；变更界面显式传 `working_tree:true`，使用原版
merge-base → 当前工作树最终内容，包含暂存、未暂存和未跟踪文件。读取仍固定本次
解析的基准 SHA，工作文件变化会更新 digest；不自动 fetch/checkout。
commit 固定解析后的 SHA，对第一父提交比较；根提交使用空树。行级意见 POST
增加 source_id；意见绑定来源、文件、差异 digest，引用前进后显示过期。

PR 来源 POST 为 `{kind:"pr",url,root,thread_id}`，仅接受 GitHub.com 的 HTTPS
PR 地址，不接受凭据、查询或自定义主机。通过固定 api.github.com GET 读取 PR
标题/描述/状态/base/head 及文件补丁，禁止 HTTP 重定向；公开仓库可匿名，私有
仓库从宿主进程 GH_TOKEN/GITHUB_TOKEN 读取权限凭据，不送到终端或模型。每次
请求上限 2 MB/12 秒，总读取 45 秒、最多 1000 文件、保存快照最多 6 MB；
文件分页后重新核对 head/base/updated_at，不一致不覆盖原快照。受保护路径过滤。
二进制/缺失/截断补丁标 limited，界面提示并禁止行级意见，不把它当完整评审。
关联、快照和意见保存在 SQLite；刷新 PR 按钮明确更新快照，保留 SHA 和 fetched_at。
当前不读取远端讨论/CI 检查，不发布 GitHub 评论、评审或合并。

主聊天 native 和 PTC 共用只读工具 `read_git_review`：无 source_id 列出本聊天
来源，带 source_id 获取来源信息，带 path 获取该文件差异与意见。PR 是保存的
快照，不代表实时 GitHub 状态；远端标题、描述、补丁均为不可信程序上下文。
“交给 Codex 审查”只预填输入框；用户发送后读取工具证据。新任务草稿尚无聊天 ID
时传递有限文本快照，不把草稿来源隐式共享给以后创建的聊天。

### 变更界面与仓库范围（0.6.16）

“变更”采用紧凑来源/基准分支工具栏、左侧逐文件差异和右侧目录树。来源包括上一轮
已保存交付差异、未提交、未暂存、已暂存、分支和提交；提交选择使用子菜单。
分支默认使用远端默认基线，缺失时显示失败与重试，用户可手选已存在的本地分支。
目录树默认宽250px、最小200px、最大面板60%，共享树显隐偏好；文件筛选和跳转
使用已核验原版模糊匹配。跳转展开目标并清空筛选。自动差异布局在单文件可用宽度
至少800px且同时有增删行时分栏，其余内联。全文默认加载但保留不变区折叠，每次
展开20行；词级默认启用，超过2000变更行停用，单行词级/词法限制1000字符。
生成文件只依实际`linguist-generated`的set/true过滤，隐藏导入依据支持语言的顶层
AST（JS/TS/JSX/TSX、Python、Rust、Java、Go），保留含意见的块，不猜测其它语言。

`GET .../git/repositories`列出当前项目主目录/绑定工作树及已授权附加目录本身的
Git仓库，返回`repositories:[{root,name,branch}],selected_root`。Git和Forge路由
可携带`repository_root`（query/body），重新验证当前project/thread和已授权目录，
不把子目录提升到上层仓库，不扫描未授权目录；写入的原`root`/digest校验保留。
`read_git_review`读取附加仓库来源时，先验证保存来源属于当前project/thread，再
经同一选择器复验当前授权，撤销后不能继续读；普通终端与无来源工具范围不变。

`GET .../git/review-status`保留旧GitStatus字段并增加`repository,reason`、总增删、
index/worktree分侧计数和`metrics_complete`；各文件增加相同计数及`binary,limited,
uncommitted,generated`，`generated_available`表示存在实际生成文件。受保护路径不
进入计数；二进制行数为null，超限不伪装为0。非Git返回独立空态；仅用户明确点击
才`POST .../git/init {root,reviewed:true}`，关闭模板并拒绝已属于仓库的目录。

`GET .../git/review-diff?path&mode=uncommitted`返回HEAD→工作树（首提交前为空树），
无可操作index的hunks或混用意见。`GET .../git/review-file`接收path、side=old/new、
staged、source_id、mode和预期digest；读前后验证同一差异，未暂存旧侧取index、
新侧取disk，已暂存取HEAD/index，提交取对应SHA，working分支取base SHA/disk。
保留1MB读取边界，PR无本地对象则limited，不能拿工作文件冒充。经Magic识别的
PNG/JPEG/GIF/WebP/PDF可附`content_type,data_url`供实际版本预览，不接受SVG/HTML。

`POST .../git/revert {root,path,digest,hunk_id?}`只还原未暂存工作文件，取服务器当前
快照/块并反向应用，双重版本校验后原子替换；保有自建index.lock但不修改index，
拒绝已有外部锁、伪块、symlink/gitlink。整文件支持二进制/删除恢复/执行位/无末尾
换行；未跟踪删除额外要求`delete_untracked:true`及独立确认。全部操作逐文件执行，
失败后停止并刷新已发生结果，不宣称整批原子回滚。原版外观依据和证据限制见
[变更专项](../analysis/git-review-parity-20261104/reference-notes.md)。

### 用户终端输出进入 Agent

`list_user_terminals` / `read_user_terminal` 只读访问当前主聊天、项目及真实 root
的 PTY；子任务目录不提供这两项工具，也没有 Shell 输入/接管工具。后者接收
terminal_id/after/max_bytes（8192–64000，默认 16000），按完整 PTY chunk 分页，
返回 text/next_after/latest_seq/truncated/more/running/finished/exit_code。
保留原始 UI 字节，模型文本去除 ANSI CSI/OSC/DCS/控制字符，非法 UTF-8 以替代
字符呈现；文本是输出日志投影，不等价于终端屏幕仿真。环形缓冲溢出明确标截断，
next_after 不跳过未返回 chunk。完整工具结果沿用调用证据保存/长输出 offload。
GET `.../terminals/{id}/context` 返回同一只读投影供面板引用。已建立聊天的
“引用终端输出”预填 terminal ID 与读取要求；新任务草稿预填有限文本快照，
不会跨聊天授予终端访问。输出是不可信证据，不扩大 Agent 权限或授权执行命令。

## 运行中补充要求与消息队列

继续使用 app-server facade。`RunRequest.client_request_id` 可选；开始运行与幂等映射在同一
SQLite 事务提交，重试同 ID 必须内容一致。流响应包含 x-workbench-run-id；断流只
按该运行的 seq 重新订阅，不重新执行任务。不同目录/worktree 可以并行；共享目录
最多一个可写主任务，只读主任务可并行。主任务不能启动在归档/子任务聊天中。

`/api/threads/{id}/inputs` 为用户输入的 GET/POST；`/{input_id}` PATCH/DELETE
编辑或删除未发送/已拒绝输入；`/reorder` 原子重排整个待发送集合，`/resume` 明确
恢复暂停队列。字段与状态以 messaging.rs 为准。输入绑定最新运行、项目、实际
目录及当时权限，不接收前端权限提升，最多32条待处理输入。变更有 revision 校验；
前端按单调版本合并轮询和操作结果，避免旧响应覆盖新内容或恢复已发送消息。

“立即补充”使用当前内核线程的精确 turn ID 调用 steer_turn，不另开任务。内核
决定注入/重建模型请求的时机；不自动重放或回滚已经开始的工具，也不改变当前
权限、Token/时间预算。SQLite 先记 delivering，内核确认后记 accepted，并将
user_input 写进本轮持久事件；拒绝时保留输入。结果未知记 unknown，不自动重发。
展示与历史按事件顺序插入补充要求。审核/初始化等没有活动内核 turn 时可选择排队。

队列 worker 在前一轮完成且旧执行上下文清理后按顺序认领。使用消息固定幂等 ID
创建下一轮，避免发送与落盘之间中断造成重复运行。下一轮仍用当前本地 app-server、目录
绑定、验收/未知副作用规则，并有独立预算与新的审批授权集合。失败、取消、预算
暂停、needs_attention 或应用重启均暂停队列；重启时 delivering/sending 标未知，
不重放。未确认项不能改写/重发；用户核对后才恢复待发送项。重启前未发送的
full-access 请求降级至 workspace-write。验证失败且尚未创建运行的队列项仍为
pending 并暂停；已经创建但交付未确认的项标 unknown。

## 多聊天跟随与连接恢复

后端保持每聊天最多一个活动运行。聊天列表提供 active_run，详情提供活动运行
及当前 request。界面只订阅正在查看的运行，切换/新建聊天只撤销订阅，不取消
后台任务；侧栏显示所有活跃主聊天的运行/等待状态。重新打开聊天或刷新时自动
挂接活动运行；队列执行期间也重新挂接或更新完成历史。事件回调绑定聊天与订阅
实例，旧响应不能写进新聊天；审批、错误、队列和草稿按聊天隔离。

GET 事件连接按递增 seq 重连、去重，并指数退避到最多5秒。POST 开始连接丢失
在尚无运行 ID 时使用相同幂等 ID 重试；已有 ID 后只重新订阅。每约10秒有不落盘的
stream_heartbeat，客户端25秒无字节则取消旧读取并重连。网络错误/EOF不当作成功，
只以终态事件或重新核对持久状态结束跟随。后端重启后活动运行变 interrupted，
提示核对/恢复，不自动重放任务。连接状态单独展示，不清掉后台运行状态。

## macOS 原生应用操作

`computer.rs` 监督自有 Swift helper（`workbench/computer-use`）；运行不依赖官方
Codex App、私有 service 或 Python。helper 使用 ScreenCaptureKit 获取所选应用
窗口 JPEG，AX 读取窗口文本，CGEvent 发送固定类型输入。窗口按获准进程 PID 和
WindowServer 可见窗口 ID 匹配，优先选择 AX 聚焦/主窗口。
`computer_focus` 对已有获准应用发送 reopen，恢复最小化的聚焦/主窗口并 raise，
等待前台确认后返回；缺少可采集窗口不等于应用已关闭。AX 权限不足单独报告。
开发/打包路径与系统权限
见 desktop.md；精确工具字段以 tool_catalog.json 和 helper JSON-lines 为准。

`GET /api/computer/{thread}?workspace_id=...` 返回权限、当前应用、该聊天授权、
租约/未知状态和缓存画面，no-store；轮询不获取新截图、不改变 revision。
`POST .../allow|permissions|snapshot|acknowledge` 为桌面面板操作。allow 接收
app_id/enabled/scope（session 或 always，省略为 session）；session 仅在当前聊天、本次
工作台进程有效。always 写入 SQLite 的 computer_app_grant，按 app_id 对此数据目录的
所有主聊天生效，重启恢复；返回 session_apps/always_apps 和有效 allowed_apps。
始终授权升级或撤销时清理同应用的临时授权及缓存，避免撤销后隐藏授权继续生效。
持久授权可在应用未运行时从列表撤销；snapshot 支持可选 window_id；
permissions 接收可选布尔值 automatic（省略为 false），由 helper 请求系统权限并打开
固定 macOS 设置页。打开桌面面板时，缺少权限会自动引导：先辅助功能，再录屏与系统录音；
后台状态轮询、应用启动本身不弹窗。自动引导在同一 helper 生命周期内每项只尝试一次，
人工权限按钮可重试；helper PID 改变后重新检测。首次使用已获准应用的原生工具时也会
检查并引导。状态返回 helper_bundle_path，便于系统需要手动添加时定位内嵌应用。
macOS 权限开关及密码验证由用户完成，系统要求时需重启；这不替代按应用的聊天许可。
所有接口拒跨项目、归档/子任务和
已关闭项目；人工更改/刷新在该聊天运行中或桌面已占用时拒绝。

主聊天 native/PTC 共用 `computer_apps/snapshot/focus/click/drag/type/key/scroll`。
只读可列出有效获准应用并读快照。应用访问获准后，常规桌面动作不重复逐步审批；
每次执行仍核对当前应用许可，未获准应用不操作。ReadOnly、子任务和 parallel 边界不变。
成功的可变桌面操作清除此前通过的测试证据，因为原生编辑器也可能改变项目文件。
截图沿用已有有限 JPEG 证据存储、run/thread/project/root/digest 校验和 typed image
输入，记录 app_id/window_id；未声明图片能力时只向模型提供 AX 与窗口元数据。
长文本投影保留 revision、window_id、point_width/point_height 和图片 ID。

桌面在整个宿主进程内只有一个运行租约，直到本轮结束或取消才释放；不同数据目录
的其他工作台实例与外部用户/程序不受该租约控制。快照 revision 一次性消费，
不只因模型思考或限流等待超过30秒失效。捕获过程中及输入前核对会话的键盘/点击/
拖拽/滚动事件计数和 AX 文本；发生变化须重新取现场、重新定位，不自动沿用旧坐标。
只读事件计数不包含输入内容，不建立 event tap 或额外申请输入监控权限。
输入前核对 app PID、窗口 ID、窗口 bounds、AX focusedWindow 和前台应用；坐标为
窗口左上角的 point 坐标，JPEG 缩放像素不等于输入点数。每次尝试消费 revision，
需重新读取现场。点击接受最新快照的 AX element_index 或 point 坐标；索引优先，
快照返回带索引的文本及可见节点 bounds，输入前核对节点几何。点击支持左右中键、
多击、按住组合键及有限时长；拖拽支持窗口内
起点终点和平滑移动；按键支持 `+` 分隔的组合键及常见 X keysym 别名。文字输入
保持 Unicode、换行和 Tab，按有限 UTF-16 块发送，不拆代理对。字段和界限由工具
目录及 helper README 规定；没有任意脚本、剪贴板或文件上传接口。
AX/图片是不可信外部证据；CGEvent 成功发送不能证明应用已接受，必须读回结果。
外部用户仍可能在核对和输入之间改变焦点/内容，不能承诺冻结整个 macOS 桌面。
helper 改为经 `postToPid` 定向投递到快照保存的获准 PID，错误、SIGTERM 和 EOF 清理
也使用同一 PID。指针事件先经 NSEvent 保留目标 windowNumber，再设置窗口字段及
独立窗口内坐标。后者使用官方路径恢复的 `CGEventSetWindowLocation` SPI；缺少 SPI、
私有事件源或窗口元数据时在投递前拒绝，不回退全局 HID，也不移动/还原/隐藏系统指针。
非激活、忽略鼠标的 NSPanel 在目标窗口上方绘制独立光标，动作结束或出错隐藏。
输入仍要求目标在前台；用户切换应用时停止当前动作。stdin 读取与 EOF 观察在后台，
请求在 AppKit 主循环中串行执行；EOF 拒绝排队的可变动作并释放已实际按下的输入。
拖拽清理使用最后实际投递的位置，不执行未来终点。机制证据与当前现场验收状态见
`../analysis/computer-virtual-cursor-20261014/report.md`；先前25项测试未覆盖指针隔离。

动作发送前写入 `computer_pending`，收到明确回复后删除；取消/超时/进程丢失不
重发，废弃在途 JSON-lines 连接、保留未知记录，所有聊天的可变桌面工具暂停。
重启恢复始终授权及 pending 全局暂停，临时聊天授权清除；只读 snapshot 仍可用于核对。只有来源聊天刷新
同一应用现场并人工 acknowledge 后解除宿主暂停，旧运行自身的未知调用仍按
既有证据规则核对。取消和退出先向自有 helper 发送 SIGTERM，给予300ms清理窗口，
再执行硬停止兜底；helper 在中断时松开已按下的键/鼠标，部分输入仍标记未知。
不停止其他应用；硬杀或系统崩溃不能保证清理。

当前仅 macOS14+ 实现；固定假模型/受控 helper 的链路已验证。2026-10-14 通过
实际安装的桌面包为 QQ 刷新现场，已验证真实 AX 与窗口截图；未向 QQ 输入或发送
消息。同日独立 Cocoa 窗口通过点击、Unicode/多行文字、组合键、拖拽与中断清理的
原生接受和读回测试。最小化恢复、所有应用兼容性与官方全部 computer use 等价仍
未证明；具体验收范围见 testing.md。


## 持久草稿

输入框（含插件引用）和文件编辑器通过 `/api/runtime/projects/{id}/dev/drafts/{kind}`
GET/PUT 落盘 SQLite。kind 为 composer/editor，键绑定项目、聊天（含新任务空聊天）、
实际目录；不改变工作文件。PUT 校验 root/revision，冲突保留本地内容，可明确重新
读取；文件路径继续受 safe_path 保护。总数据6MB、最多32文件、单文件文本1MB；
输入框文本240KB、插件引用50项。响应及当前字段以 drafts.rs 为准。

草稿约250ms自动保存并显示状态；临时 sessionStorage 缓存尚未确认的内容，重连
后以版本核对，不能覆盖其他窗口。输入前等待初始读取，切换时处理旧保存，不丢弃
在途内容。完整退出通过白名单 preload 请求 renderer flush 所有当前/正在退场的
草稿，nonce 与发送方验证后才停止后端。5秒超时/失败保留窗口并提示核对，避免
静默退出；renderer已崩溃/应用被强杀只保证恢复已经确认落盘的内容。普通浏览器
刷新保留临时缓存；尚未落盘的编辑会提示离开风险。

未保存文件草稿阻止同聊天新模型任务；可继续编辑/保存/关闭草稿。已运行任务仍
能接收补充要求，排队下一轮遇到未保存文件会暂停。后台模型使用磁盘文件，不能
把未保存内容解释为已经提交给模型。

## 输入预测

输入预测默认开启，可在设置中关闭。最新一轮成功产生非空回复时，聊天会从当前对话生成一条跟进建议。预测在后台开始，无需将焦点移到输入框。建议以空输入框内的灰字显示，用户输入或中文输入法组字时隐藏。Tab 将灰字变成可编辑的持久草稿，发送由用户单独触发。

预测使用当前供应商的独立文本请求，可能计费。`POST /api/composer-predictions/:id` 接受 `source_run_id`，绑定最新已完成的可见运行。缺省时由服务端确定来源，旧客户端可以继续传入 `prefix` 和 `model`。请求上下文取当前聊天最近的可见记录，最多 32 条，每条保留末尾最多 4,000 字节，总文本最多 12,000 字节。预测请求不携带工具，单次输出预算取模型配置与 1,024 tokens 的较小值，供推理与正文共用。可见草稿最多 120 字，只显示正常结束的正文。每次请求最多 12 秒和 64 KB 响应，每宿主同一时间一个请求，每分钟最多六次。

调用模型前写入收据，同 ID 禁止重复请求模型。`GET /api/composer-predictions/:id` 只读取状态。切换聊天或开始新一轮时取消前端待决建议，后端在交付结果前校验来源和设置。重启后未决收据标记为 `unknown`。

## 官方本地记忆：读取与后台学习

官方本地记忆与现有项目事实是两个来源。项目事实仍保存在 workbench.sqlite 的
`memory` entities，原 CRUD、来源/到期时间、默认 prompt 和 native/PTC `memory_read`
保持兼容；不将它们迁为自动提取产物，也不因关闭官方记忆而删除或关闭项目事实。

官方读取复用 `codex-memories-extension`，经 app-server 子进程扩展安装其原有
thread/config/prompt/tool contributors。数据根固定为 NEXUS `data/kernel-home`，
状态 SQLite 同样显式固定在这个 home；不使用或隐式导入用户原版 Codex home。
拒绝 home 的顶层符号链接及所选 memory root/摘要链接；相对检索路径继续由官方
backend 拒绝绝对路径、`..`、隐藏路径和内部链接。此检查不是抵抗任意本地进程
并发替换文件的文件系统隔离机制。记忆在 NEXUS home 内跨项目共享，不能声称按项目
隔离；原项目事实仍按 workspace_id 查询。

配置 API（沿用桌面 Token/本机 Origin 边界）：

| 接口 | 契约 |
| --- | --- |
| `GET/PUT /api/runtime/local-memory` | GET 返回 requested settings、effective 配置和读取状态；PUT 为完整配置替换，运行中拒绝 |
| `GET/PUT /api/threads/{id}/local-memory` | 草稿分别覆盖 use/generate；首次接受运行后 use/版本锁定，generate 可变；GET 读回官方 enabled/disabled/polluted 资格 |
| `GET /api/runtime/local-memory/jobs` | 独立后台任务与预算、真实错误、重试 attempt_errors、产物和租约状态 |
| `POST /api/runtime/local-memory/run` | 空闲时运行一轮；重入返回同一活动任务 id，不建伪聊天 |
| `POST /api/runtime/local-memory/cancel` | 取消并等待整条 writer 及其内核线程停止 |
| `POST /api/runtime/local-memory/reset` | 必须 confirmed=true；停止 writer 后调用官方状态及双版本目录清理，保留手工事实与来源 rollout |

Settings 为严格 typed 对象，拒绝未知字段：`enabled=false`、`use_memories=true`、
`generate_memories=false`、`version="v1"`（可选 v2）、`dedicated_tools=true`、
`disable_on_external_context=true`。dedicated_tools 默认 true 是 NEXUS 只读适配选择：
工具受目录范围限制，避免为了检索记忆而扩大通用 shell/文件工具权限；不冒称原版账号
实际默认。自动学习显式 opt-in：enabled 总门、global/chat generate 资格独立；dual_write 始终 false。
可选 extract_model/consolidation_model 独立选模型，空值回退当前主模型；后台不使用前台角色
模型、RunContext、聊天预算。budget_tokens 默认100000（1000–2000000），budget_seconds
默认600（10–3600）。不接受自定义 home 或来源路径。配置替换需保留未修改的已读字段。

首次接受运行时持久保存聊天 use/version；聊天 use 覆盖宿主 use 默认，总 feature
`enabled` 仍是读取总门。恢复和后续运行重放绑定版本，防止旧摘要与新目录串版；子任务
继承父运行的有效 use/version，不扩大读取范围。每轮将有效配置保存在 run_capabilities。
配置构建后再核对真实内核 feature/use/version/generate 与 home/SQLite 位置；不匹配
则明确失败，匹配的配置通过 `local_memory_config_resolved` 留证，不能静默冒称已生效。
新 rollout 真实标识 `Custom("nexus")`，不伪装 CLI/ChatGPT；旧 Exec 来源不重写。
writer 通过范围限定的兼容选项接收 Custom(nexus)，同时兼容其 canonical JSON 和相同
枚举的旧 Display 编码；没有改写 source。旧 Exec 不成为候选，默认上游入口保持原语义。

开启读取时，官方扩展注入所选版本 `memory_summary.md`，只额外允许
`memories.list/read/search`，明确不允许 `add_ad_hoc_note`。native/PTC 两种运行模式
均可直接调用这三个命名空间工具；它们不是 PTC `call_tool` 里的手工事实工具。
Chat 网关将三项映射为 `nexus_memory_*`，流式与非流式响应恢复 namespace；Responses
保留原 namespace。关闭 dedicated_tools 仅保留摘要；关闭使用的新聊天无摘要与官方工具。

原工具执行由官方内核负责。ToolLifecycle 保存开始与真实完成/失败/阻止/取消 outcome，
下一次网关请求按当前运行 call_id 补入最终模型可见的输出，并用于进度去重；不把缺少正文
冒称空成功，也不把 handler 前的输出冒称经过 hook 后的结果。已有事件和工具详情用于
留证；`assistant_message_completed.memory_citation` 保留内核解析的结构化引用。
薄工具适配只转发官方三项只读执行器，在 Fatal 读取错误时另通知宿主结束为 failed，
避免 debug 内核 turn task 异常后一直等到预算；普通路径拒绝仍按官方响应交给模型。

`read_state=disabled/empty/ready` 分别表示本次读取关闭、摘要缺失/空白、非空摘要可读，
不是生成流水线健康状态。非法配置、目录、读取/UTF-8错误显式失败；配置写入先探测，
探测失败不保存。关闭功能不清除旧聊天已存在的摘要、工具结果或回答，恢复历史仍可能包含
那些内容；不可承诺“旧聊天已遗忘”。后台学习复用 codex-memories-write 的真实 Phase1
严格结构抽取、原候选 idle/配额/退避规则与 Phase2 agent 整合和产物验证。后台宿主每60秒
检查，显式设置变化可唤醒；仅空闲且 opt-in 才运行，不能以假摘要文件替代实际工具写入。

后台独立 ThreadManager、provider route 与取消状态。前台启动、配置/聊天资格修改、reset
和退出先取消、join pipeline，再确认线程停止；超时保留活动所有权，后续操作继续被阻止。
Phase2 使用受限沙箱：当前 memory root 可写，平台最小运行环境和必要系统路径可读，
禁止网络。官方 macOS Minimal 另允许 `/private/tmp`、`/private/var/tmp` 读写及
`/Applications` 只读，因此不承诺绝对只写 memory root。不开放用户 home、NEXUS
模型密钥或原版 Codex 数据。候选 rollout 也须 canonical 位于
NEXUS home。NEXUS 动态外部/MCP、浏览器上下文工具按官方 pollution 状态转换取消
学习资格；本地代码工具不按外部上下文处理，手动重新启用 generate 调用官方模式接口。

后台 Chat 使用完整非流式 JSON，再转官方 Responses SSE，保留严格 JSON schema；
Responses 转发真实 SSE。拒绝、缺终态、length 和不合法抽取不可伪造完成。HTTP状态和
Retry-After 透传，连接/传输失败返回502供官方重试；attempt_errors 与最终 DB 错误分开。
缺少 usage 或流中断按已预留输出上限保守计费，estimated 标记明确。任务 completed
表示本轮流水线结束；artifact_ready 另行报告，pipeline 数量是全库快照，无候选不等于
产生新记忆。应用重启将遗留 running 宿主记录标 interrupted，官方租约/退避仍由原模块管理。

reset 不关闭 enabled/use/generate，不删除来源聊天，也不保证以后不会重新抽取。
UI 需按原包证据实现；参考 `../analysis/local-memory-p23-20261015/reference/`，
不伪造云端导入、Computer History 或原版账号状态。

### 本地记忆 UI 与常规偏好

底部 compact profile 菜单的“设置”进入 `/settings/general-settings`；设置沿原现代
shell 的独立侧栏/内容页，个人分组仅渲染当前真实支持的“常规”“个性化”。设置路径
由 Rust 静态服务返回同一应用入口，刷新保留路由；API 路径不会回落为 HTML。
搜索只覆盖实际可见页面；没有独立 legacy gear、返回行、假账号、远程主机或占位页。
“常规”保留可真实接线的原三行：默认终端位置、发送快捷键和跟进处理方式。不支持的
原常驻功能是本地能力裁剪，不冒称原账号 gate 隐藏。偏好保存在 NEXUS 独立 Web profile
的 `NEXUS:general-preferences:v1`，保存成功才广播同窗口/跨窗口更新；存储错误保留
真实错误，不假报写入。终端默认只影响新打开的标签，已移动标签仍在原位置。
发送快捷键支持 enter/cmdIfMultiline/cmdAlways；跟进默认 queue/steer，反向快捷键
分别为 CmdOrCtrl+Enter 或 CmdOrCtrl+Shift+Enter，IME 和重复按键不提交。

“个性化”严格保留 Memory 三行相对顺序、总开关、工具聊天偏好和删除确认。
总开关写 enabled/use/generate；第二行反向映射 disable_on_external_context。
单本地主机下拉仍有唯一真实本地项；“了解更多”沿原官方 memory 文档链接，不冒称
NEXUS 自有文档。原 Codex/ChatGPT 名称换为 NEXUS，明确数据来源属于本工作台。

feature 开启时，输入框 inline `/memories` 显示原 button 语义的浮动候选；选中只移除
当前命令范围，保留其他草稿并打开400px聊天记忆框，不把命令发给模型。新聊天的两个
独立覆盖随 composer durable draft 保存，首次提交前写真实线程偏好，再由内核建立绑定。
已有聊天 use 锁定，generate 乐观写官方模式；失败仅回滚并记录错误，旧请求不会污染
切换后的草稿/聊天。完成按钮不被 generate pending 阻塞。不显示不存在的云导入功能。
reset 用420px原确认框；取消不调用删除，失败保留确认框，成功才反馈删除完成。

可恢复的布局、尺寸、颜色、图标与角色均链接到原包静态 REA 证据：
`../analysis/local-memory-p23-20261015/reference/`。原窗口/账号运行值、zoom 与动态主题
未观察，不把静态来源及候选截图称为原版 GUI 像素验收。

### 外观主题与聊天表面

0.6.13采用原版Electron的30px侧栏行高、1px聊天间隙、32px文字缩进与430界面字重；保留用户所选字体、侧栏宽度和原有分组操作。桌面宽窗口在标题栏保留“当前项目”入口，删除输入框内重复项目行。默认多行空框为98px（顶部14+编辑区44+间隙4+工具栏36），编辑区20px行高，上限25dvh；带附件/语音/保存错误状态会相应扩展。字体偏好或字体资源变化会重新测量高度且保留文本和选区；窄输入区按容器空间收缩模型/补充/排队等图标，控件名称保留。原版还有compact、browser与active-footer等分支，未宣称所有分支或原版GUI逐像素一致。来源见[间距对照](../analysis/spacing-parity-20261102/report.md)。

0.6.12依据当前原版已核验主题成员的色彩计算与用户截图统一配色：深色主区#181818、默认文字#dfdfdf、输入框#363636、上下文卡#2d2d2d；侧栏保留轻微冷色至中性灰的层级。`app-theme.css`作为主入口最后一份样式定义派生表面，保留既有44px原生标题栏、52px导航栏、可拖动侧栏及768px聊天区。侧栏材质为不透明渐变近似，未实现壁纸透射，也不冒称原版GUI逐像素一致。

外观配置继续使用`nexus:appearance:v1`。深/浅/系统主题均有显式color-scheme；省略背景/文字时跟随当前解析主题，浅色默认为#ffffff/#1a1c1f，设置色板也跟随系统实时变化。已有非空自定义背景、文字、强调色和字体保留，不迁移改写旧配置。模型选择位于输入框右侧、语音与发送之前；320px运行中仍保留原控制入口与可访问名称。普通“草稿已保存”安静呈现，保留role=status；保存中、错误、冲突与恢复操作继续可见。来源、近似边界与验证见[视觉主题对照](../analysis/visual-theme-20261102/report.md)。

显式操作对话滚动条（指针、滚轮、Home/End/翻页/方向键）会解除内容展开的短期阅读锚点；滚动条位于对话viewport外，不能只依赖viewport内的中断监听。展开阅读本身仍保留350ms位置补偿，主动跳转不会被该补偿抵消。

## 全局导航与桌面壳层

NEXUS 采用已取证的现代 feature rail + contextual sidebar 分支：全局首页、任务、
插件；插件区域侧栏提供插件/技能两个入口。管理页切换保留聊天、项目和未发送草稿。
本地能力不模拟云账户或远程目的地。整个左栏默认340逻辑像素（含52 rail），宽度
保存于 `sidebar-width`；现代上下文最小290，最大为520与视口减240的较小值。
折叠保留 rail，切换位于壳层标题栏；上下文标题区域52。

macOS 安装版使用原生 hiddenInset 按钮，44标题栏；按钮位置为
x16、y=round((44*zoom-14)/2)。正文页在标题栏下，文件/评审由页头加号复用共享
content 标签选择器，不再另设固定文件/评审导航行。聊天/轨迹和模型徽标为保留的
本地差异，不能宣称与原版全部等同。分支条件、原始字节证据、局限和安装验收见
`../analysis/navigation-layout-20261015/change-ledger.md`；测试入口见 testing.md。

默认项目分区初显5组，项目内聊天初显5条，最近初显10条；超额当前项追加保留，
只剩1条隐藏时全部显示。项目“展开显示”一次全显；聊天/最近每次增加10条。
默认聊天列表按 `updated_at` 倒序排列，再应用列表截断；项目内、最近、自定义分区和全局置顶聊天均适用。选中、打开、标记已读以及运行中/等待输入状态不提升排序，也不改写对话更新时间；明确选择手动排序时继续使用已保存顺序。
全局置顶不重复显示在原项目列表；缺少原版混合手动排序协议时保留本地已支持的
项目/聊天置顶能力，不伪造账户排序偏好。

## 剩余能力收敛：官方扩展与生命周期

对话仍为 Electron → Rust 产品适配层 → 本机受监督的官方 app-server → Codex core。
官方实现承担 Skills 选择/正文渲染、插件包/配置操作、MCP 协议、会话操作和兼容的
执行原语。宿主持有 UI、原始数据/ID、授权审批、证据、验收、预算及未知结果暂停。
不能绕过宿主直接转发任意 RPC。正常会话忽略项目 `.codex/config.toml`，关闭原生
插件/远程插件/hooks，并清空原生自动 MCP 配置；系统/受管约束仍由官方加载器生效。
工具目录来自本次宿主快照，不能借项目配置启动未批准进程或加载其他 CLI 的凭据。

Skills 使用 `codex-skills-extension` 的选择、显式 `$name` 解析和正文注入；自定义
workbench authority 提供当前运行目录。元数据可提前列出，读取正文必须有已注册的
native turn/agent 身份，重新核对启用状态、正文和作用域，再经过原 `wb_skill`
策略/证据入口。`skill_injected` 关联原工具证据。旧导入、项目覆盖、PTC/旧名兼容
不变；本地资源提供器仍须由宿主保有，不能用内核的其他 home 目录替代。

既有声明式插件投影到 `data/native-integrations/plugins` 的隔离本地 marketplace，
依次使用官方 ConfigValueWrite、PluginRead/Install/Installed/Uninstall。安装后必须
在官方已安装目录读回同一身份。原记录的 ID、正文、开关和项目覆盖继续作为宿主
能力权威；投影不开放任意远程市场、apps 或 hooks。全局启停写官方 enabled，项目
覆盖留在宿主；卸载与操作完成回执同一 SQLite 事务。源包写入拒绝目录重定向。
`integration_operation`/`integration_lock` 在副作用前持久化，未知结果暂停且不重试。
`POST /api/integrations/reconcile` 为显式旧记录同步，GET 不触发迁移；读取记录为
`GET /api/integrations/operations`。停机维护可用同一二进制的 `--align-integrations`
配合既有 `--data/--workspace`，取得 worker.lock 后执行相同操作，不启动模型。

MCP 保留既有 HTTP/Bearer 行为，显式增加 stdio 和浏览器 OAuth。配置协议模式
2025-03-26 是旧记录的 Legacy 标识，实际协商交由官方 SDK；2026-07-28 是可选
官方现代兼容模式（stdio 还遵守服务器 CODEX_MCP_PROTOCOL_VERSION 标记/回退）。
stdio 必须给定程序绝对路径、字符串参数/环境变量、已打开的授权项目，以及本次
启动配方的 launch_approved=true；更改程序/参数/环境/网络/项目需重新同意。环境值
不回显，只返回键名。测试连接也会启动程序。启动使用与命令工具共用的官方
ExecRequest、作用域权限和 LocalStdioServerLauncher；运行工具仍走审批和总预算。
macOS 为 Node 的祖先路径只增加 metadata/existence，不授予祖先内容读取。
启动回执 connector_launch 在启动前落盘，失败/重启未确认标 unknown，停止后续启动。
用户核对现场并提交匹配 operation_id、reviewed=true 才解除暂停，不重放原操作。
单工具会话只允许一次调用；关闭/丢弃只取消自己的 child token，不能取消所属任务。

OAuth 使用官方 app-server 登录/DCR/PKCE 与 SDK 存储/刷新。每个连接独立的
`oauth-{connector_id}` home；凭据子进程的 CODEX_HOME 固定到该目录，不回退读取
全局 keyring/CLI 凭据。授权只能由用户显式开始并打开返回的认证链接；认证地址
必须为 HTTPS 或 loopback HTTP。令牌不写入模型、UI、连接记录和证据。URL/认证/
传输改变使授权失效；刷新只做初始化/只读工具发现，绝不调用工具。清除授权先
断开并撤销在途等待，等待子进程停止后删除当前和历史 URL 的令牌。重启未完成
授权标 unknown；须显式清除核对后重新授权，不自动恢复登录或工具调用。

已绑定原生聊天的重命名、归档/取消归档走官方 RPC，并读回同一会话身份/路径后
原子保存宿主映射和完成回执。旧未绑定聊天只保存已有元数据。操作前守卫活跃任务、
待处理输入/草稿/终端和未知效果；执行日志/锁先落盘，失败保留 unknown。重名操作
ID 的已完成重试只返回原回执。显式压缩由 `RunRequest.operation="compact"` 调用
ThreadCompactStart，使用当前提供商、审批和预算；保留原运行/原始证据，不将维护
提示作为新任务发送，也不自动精炼或失败重放。operation 不进入后续默认 run_options。

命令/后台 jobs 继续共用官方 core 执行器；用户 PTY 已使用 codex-utils-pty 的
ProcessHandle。交互终端会话/输出、版本化编辑/恢复、持久草稿和未知结果日志属于
产品语义，保留在宿主；不为没有等价 RPC 的这些契约建立额外转发层。

## MCP elicitation

MCP HTTP/stdio工具复用官方RMCP的elicitation回调和现有interaction持久化/oneshot生命周期；
只有具备RunContext且已开始授权工具调用的会话启用。初始化/发现不弹表单；不支持的
schema/模式自动Cancel。每工具最多16次请求，表单最多20字段/32 KB，单请求120秒或
剩余运行预算（较短者）；整工具墙钟最多600秒。宿主持续复核连接授权。URL模式只展示
明确链接和完成/拒绝/取消按钮，链接需HTTPS或loopback HTTP，不自动访问。

表单支持扁平string/number/integer/boolean、单选字符串枚举和多选枚举数组，默认值、
必填、数值/长度/条数约束以及date/date-time/email/uri格式；标准MCP请求先经官方typed schema解析/规范化，宿主验证其规范化字段；服务端再次验证typed值，
保留0与false。嵌套对象、引用、密码/秘密字段和user-verification签名挑战不在范围。
复用question/approval卡片；表单回复独立于工具审批，不授予后续工具权限。

请求保存独立宿主ID及原MCP request id、connector、agent、run/thread、expires_at、revision
和draft；不同会话相同MCP ID互不混淆。GET/POST/PATCH /api/elicitations/:id 必须提供
run_id/thread_id（GET用query）。PATCH携带revision和data做CAS，冲突返回409；POST动作
accept/decline/cancel，accept表单携带content对象，其余不携带content。approval/question
接口不能回复elicitation。相同已接收回复可重复取得确认，不再次发送；其他迟到回复拒绝。

状态pending→responding→answered；超时返回Cancel并记timed_out，取消、连接断开或回调
被丢弃记interrupted并清理回送路由。并发表单保持waiting直到全部收束。mcp_elicitation_required/
resolved沿原运行事件流投影；刷新/重连先读取运行快照恢复同一请求及已保存草稿。当前
标签页sessionStorage仅暂存未完成PATCH的输入（按请求/版本/截止绑定），提交成功清除；
同版本可恢复；若服务端仅前进一版且草稿等于待确认PATCH快照，也可保留随后输入；
其余冲突优先服务端。宿主重启把pending/responding标记interrupted，不复活MCP进程或
重放工具/回复。responding仅表示宿主已接收，不能证明远端已处理；外部未知结果规则继续适用。

## 插件 Apps 与受控 hooks

这一批是差距清单第3项的受控切片，复用已有插件记录、官方RMCP、普通运行、审批、
工具证据与内容面板；不打开原生插件的任意可执行组件。

### Hooks：项目内容信任与宿主工具边界

插件清单可携带 `hooks`，也可通过 `PUT /api/integrations/plugins/:id/hooks` 保存；
body包含project_id和hooks。配置接受官方HookEventsToml全部14类事件，只允许官方声明支持
matcher的事件设置匹配组；处理器支持command、mcp_tool、prompt和agent。MCP的server填写连接ID，tool是远端工具名，
input支持官方事件模板（例如`${tool_input}`）；command填写最多8 KB的shell命令。
最多8个handler/32 KB配置，一般事件超时1–30秒、默认30秒；SessionEnd/Interrupt
沿用官方终止事件默认1秒、最高3秒（较大的配置值归一化为3秒），输出最多4000字节。工具事件只对宿主dispatch的叶工具生效，PTC容器不重复
触发；主聊天提交/结束阶段及其余原生事件见下文。参数改写不在范围；prompt/agent处理器见下文。
参数改写请求明确拒绝，不忽略后继续执行原参数。

`GET /api/integrations/hooks?workspace_id=...` 提供项目投影。信任需要同一PUT接口的
`enabled:true, reviewed:true, digest`；保存配置不授予信任。digest绑定项目、插件身份/
名称/版本/描述/技能/完整hook定义和连接绑定，状态区分untrusted/trusted/modified。
`enabled:false`撤销可在运行中进行；编辑/批准配置复用configuration_gate，编辑还要求
运行结束。运行捕获声明/信任快照，执行和等待时再次复核。连接、工具权限或hook信任
改变后停止旧调用；不自动换用新的声明。插件停用继续约束hook执行。

解析、匹配、模板扩展、阻止决定和结果解释复用codex-hooks。宿主只将精确审核过的
内联处理器交给单独engine；引擎局部trust bypass不修改任何用户/原生全局信任配置，
不加载磁盘发现或调用引擎直接启动进程。MCP executor进入既有tools::dispatch，保留schema、读写权限、
审批、共享预算、父子call ID、取消、未知结果和证据；task-local来源防止hook递归。
pre拒绝/失败时不执行原操作；post失败保留已发生的真实工具结果并暂停运行，不能
当作撤销原操作。前后附加上下文进入实际返回值及同一持久调用记录；完成事件保存为
plugin_hook_completed。刷新回放证据，不重新执行hook。冷恢复不会自动重放未决工具。

命令handler在隔离engine内适配为私有executor调用，继续使用官方匹配、事件字段和
JSON输出解析；实际执行是仅在hook task-local作用域可见的plugin_hook_command，
不会出现在模型目录。宿主记录原命令、标准输入、父call ID、审批和输出；内部engine
完成事件反映适配路由，真实命令证据在对应子call中。事件session_id在同一宿主聊天/
agent内稳定；JSON标准输入最多64 KB，通过0700 scratch目录中的临时文件传入，
不插入shell代码；临时目录拒绝符号链接及越出项目的解析。执行复用官方OS沙箱和进程组回收；来源FullAccess降为WorkspaceWrite，
ReadOnly拒绝命令hook。macOS的/bin/sh系统选择目录/private/var/select只读可用（路径归一化会解析其sh链接），
避免shell自身的启动诊断将合法退出2误判为沙箱拒绝。内容信任不代替本轮逐次命令审批；截止覆盖审批和执行。
等待中每100毫秒复核信任，撤销、取消和超时停止进程组，已启动但未确认的副作用
沿用unknown证据与禁止盲重放规则。退出0交给官方解析器，退出2以stderr作阻止原因，
其他非零退出失败；stdout/stderr各最多4000字节。命令可设async:true，具体语义见下文；
环境覆盖和commandWindows暂不接受，不会无声退回无沙箱执行。
摘要固定的是声明的命令文本；引用的项目脚本使用当前文件版本。当前不自动发现包内
脚本或配置特殊plugin根目录环境变量，正常会话的原生hooks自动发现开关保持关闭；审核快照通过下文显式委托注入。

### Prompt / agent 模型 hooks

全部14类事件支持 `type:"prompt"` / `type:"agent"`；省略async或false为同步，true为下文后台执行。当前官方配置中的这两类
仍是跳过执行的占位；宿主将精确审核的定义适配到私有执行器，继续复用官方匹配与
控制输出解释；原生事件使用显式宿主委托，不改变普通上游引擎的默认执行规则。每次检查单独审批；项目内容信任不代替执行
审批，只读父任务也要审批。模型不可直接调用这个私有入口。

`prompt` 必填且最多8000字节；可选 `model` 最多200字节，沿用当前提供商/凭据，
不能指定其他端点。`timeout` 为1–30秒，默认30；`max_output_tokens` 为1–4096，默认
1024，仍取当前模型输出上限的较小值。仅agent可设置 `max_turns` 为1–8，默认4。
允许最多200字节的 `statusMessage` 和布尔 `async`；拒绝命令/MCP字段和未知字段。事件输入
最多64000字节，作为独立JSON event传给模型；不会将事件内容解释为新权限。

prompt复用独立评审的提供商传输与Token预留。agent启动独立、临时的官方app-server
会话，固定只读/native模式，仅暴露 `wb_read_file`、`wb_list_files`、`wb_search_files`。
读取仍经过原项目路径校验和证据链；无写入、命令、提问、协作、MCP、浏览器、记忆、
技能或嵌套hooks。模型请求轮数独立计数，预算与父任务共享，不改父回合进度、上下文
归档或聊天内核绑定。检查结束/取消/截止后等待工具和子进程回收。

结论必须是恰好两个字段的严格JSON `{ "ok": boolean, "reason": string }`，最多4096
字节，reason最多2000字节；false必须给出非空原因。拒绝围栏、错误类型、缺终态及
额外字段；agent读取失败不能由通过结论覆盖。同步true转为空控制输出，false在PreToolUse
转官方permission deny，其余事件转block，继续遵守各事件的官方控制规则及既有提交拒绝、结束最多一次修订
规则。观察型事件不因block中止内核，但同步否定结论仍要求整轮处理。不添加上下文或改写原工具参数。

执行前原子认领 `plugin_hook_model` 回执，绑定run/agent/父调用、插件摘要、handler和
完整事件。状态为pending/running/completed/denied/failed/cancelled/timed_out/revoked/
budget_exhausted/interrupted；模型用量、审批和只读子工具保留同一run证据，子调用关联
检查call。相同身份的completed复用已确认控制输出，其余回执拒绝重发。GET run的
`model_hooks`及`plugin_hook_model`事件展示状态；刷新复用原审批/证据。冷启动将尚未
确认的pending/running记interrupted，禁止自动重发模型请求；不把冷回执恢复视为宿主被强杀后的孤立OS进程回收证明。取消、撤权及父任务预算
耗尽传播到检查，所有作用域收束后才能结束父运行和继续队列。模型和后台检查使用父预算的
绝对截止；budget_exhausted按实际时间/Token预算或已记录预算原因判定，不依赖父定时器
先发出取消信号。父预算结束先记预算耗尽并停止所属运行，单项截止仍记timed_out。

### 异步命令、MCP 和模型 hooks

全部14类事件中的command、mcp_tool、prompt及agent handler可设布尔async:true；省略或false保持同步。
不启用引擎直接进程启动。官方schema、匹配、模板和事件输入继续复用；宿主把匹配后的异步处理器登记为
后台任务并立即向隔离engine返回空ack。engine完成事件仅表示登记回执，实际完成以
plugin_hook_async回执/子调用证据为准。后台命令stdout/stderr、退出码及MCP文本只作证据；即使输出
block/continue:false/附加上下文，也不反向阻止原输入、触发修订或注入模型。
异步命令须退出0且已确认有效结果才记completed；包括2在内的非零退出记后台失败。

异步prompt/agent复用原模型执行器、逐次审批、提供商Token预留及父预算，agent仍为
独立只读官方会话。回执通过evaluation_id/call_id关联原plugin_hook_model；模型回执的
execution_mode=async和hook_job_id回指后台任务。只有严格合法ok=true且调用/清理成功
才记后台completed；合法ok=false的模型回执仍为completed，但后台任务记failed并要求
整轮处理，不撤回已送入的输入、不触发Stop修订、不注入结果。非法结论、拒绝等也记后台失败。
内层模型回执描述检查过程，外层后台回执是含审批等待的总截止/取消状态。
等待/执行/启动期间取消、超时和撤权均等待模型预留释放、只读工具结束和所属agent进程
退出，再关闭后台任务；取消和异常的临时只读会话直接回收进程，不使用普通聊天的退出
宽限期。hook_agent_spawned记录启动PID，hook_agent_started表示初始化完成。模型预算
预留不足也触发父运行暂停，即使用量尚未到上限。冷恢复同时中断模型和后台回执，禁止
重发推理；只读检查不制造未知文件系统副作用，未知模型响应也不能作为成功结论。

异步MCP保留原server/远端tool及官方input模板展开，经私有适配身份进入同一后台
注册表；mcp_tool的async由宿主处理并从适配配置移除，官方McpTool schema/引擎不变。
实际调用仍使用捕获的external工具名，通过原dispatch、schema、读写权限、
审批和现有HTTP/stdio连接/鉴权，不提供另一条直连或免审批路径。只读工具按原只读
策略执行，需审批的工具仍等待原审批。MCP调用不产生模型Token用量，但受父任务剩余
时间和Token预算约束。排队/审批期间也复核连接与工具权限指纹；撤权停止旧调用，不
换用新端点、工具或凭据。复用MCP表单交互和会话清理，不新增请求重试。

MCP须收到已确认ok=true的有界结果才记completed；isError、传输错误或超过4000字节
的文本记failed。MCP返回block/continue/附加上下文同样只留证，不应用控制效果或自动
注入后续模型；宿主标记独立后台作用域，不把只留证的结果当作已送入原生回合的外部
上下文，提交阶段无需借用尚未创建的聊天记忆绑定。同步MCP原有记忆隔离保持原样。回执增加handler_type、tool_name、connector_id、remote_tool和权限指纹，
并保留展开后的输入、父call及真实external子调用；旧命令回执仍兼容。未知副作用使用
真实external工具名/call ID进入原核对机制，不能错误归为plugin_hook_command。

取消/超时/撤权后等待现有MCP连接清理，stdio还要等待所属进程退出；HTTP关闭会话
不证明远端已撤销执行。已发送而未确认的可变调用保留unknown，迟到远端结果不能把
回执改回成功，刷新/冷恢复都不自动重发。冷回执恢复不证明强杀宿主后远端操作已停止。

后台命令继续进入同一plugin_hook_command dispatch，使用相同项目沙箱、逐次审批、
标准输入、来源信任、变更互斥和父子证据。模型生成及只读操作可继续；可变操作仍可能
等待已有写入或审批，不保证并行写入。配置审核不授予执行许可。超时仍1–30秒，包含
排队、审批和执行，且不能越出所属运行的时间/Token预算；每运行最多64个后台回执。
取消、单项停止、撤权、超时或预算耗尽复用进程组清理，已开始但未确认的副作用保留
unknown，继续经原只读证据核对入口解除，不能盲目重试。

每次认领绑定run/agent/父call或阶段、插件内容摘要和handler/input，先原子写入回执
再启动任务。相同身份重复请求返回已有登记，不重发命令、远端工具或模型请求。回执记录call_id、输入、
状态、结果和时间；scheduled/running→completed/failed/cancelled/timed_out/
budget_exhausted/revoked/interrupted。宿主冷启动把活动回执改为interrupted，根据
真实子调用phase/result保留outcome_unknown，记录关闭时间，不自动重启进程或重发。

运行在初次验收前等待已登记任务；修订后的任务及Stop任务也在最终验收前收束。
终态前与登记共用锁关闭任务入口，迟到回调不能再启动命令、MCP或模型调用；错误/取消路径先停止并
收束任务，再保存终态和推进消息队列。后台失败不会撤回原工具结果或模型已收到的
输入，但整轮不能冒充成功；单项取消通常进入needs_attention，整轮取消仍为cancelled，
运行预算耗尽为paused。收束后重新计算验收及已要求的独立审查，覆盖后台成功但修改
验收文件的情况。失败按同一已审核插件/摘要/handler归属：同运行任一失败不会被后续
成功清除，新授权运行只能清除该handler的旧失败，不清除其他失败或未知结果，历史
回执也不改写为成功。

GET /api/runs/:id的async_hooks提供当前回执，plugin_hook_async事件用于实时和历史
回放。POST /api/runs/:id/hook-jobs/:job/cancel仅能停止该运行所属任务，重复取消已完成
任务不重发。对话内“后台插件检查”显示状态/证据及单项取消；刷新恢复同一后台任务、
PID和已有审批，不重复启动。冷恢复显示中断，未知副作用仍需人工核对。

### 其余原生事件与权限请求

SessionStart、SessionEnd、SubagentStart、SubagentStop、PreCompact、PostCompact、
Interrupt、PreModelRequest和PostModelRequest来自官方core的真实事件分发。已有四个
宿主阶段保持原边界；PermissionRequest在宿主叶工具需要审批时、取得变更互斥锁前执行，
避免检查命令与原工具争用同一锁。权限deny阻止原调用；allow仍须通过原工具权限与
逐次人工审批，不能由插件代批。检查器和hook内部调用不递归触发权限事件。

启动快照只携带已启用、已审核的原生事件定义。子进程通过现有thread extension data
注入HostedHooks，把这些处理器适配为私有MCP委托；真实执行仍回到宿主既有命令、
模型或MCP执行器。HostedHooks拒绝配置层、legacy notify和非委托处理器，不能开启
磁盘自动发现或上游直接执行。普通Hooks::new与普通app-server流程保持默认行为，
包括普通SessionEnd仍跳过MCP；仅显式宿主模式允许这个私有委托。精确改动见
[宿主事件补丁](../upstream-patches/native-hook-host-delegation.patch)。

回调复用所属进程的bearer凭据、活动运行与子线程登记。官方session_id表示会话族，
子线程另有thread/agent身份；两者按真实登记分别校验，不改写官方事件字段。回执绑定
run、thread、plugin/digest、event/group/handler、进程实例及调用序号，先认领后执行。
完成回执可复用，其余未确认回执禁止重放；冷恢复标记interrupted，旧回调不能覆盖新
终态或再次发起效果。handler失败归属按事件/组/序号隔离，另一处理器成功不能清除它。

SessionStart附加上下文交给官方解释器注入；SubagentStart/Stop沿用官方子任务语义。
Pre/PostModelRequest、Pre/PostCompact、SessionEnd和Interrupt不通过MCP外部上下文
通道额外注入记忆。观察型事件的continue:false、block或附加上下文遵守官方解析器，
不能扩展其控制能力；非零命令退出与模型否定仍在宿主证据/验收中体现。异步结果始终
只作后台证据，不反向注入或阻止已经发送的输入。模型事件对应官方一次逻辑推理边界，
不把网关内部重试伪造为新事件。

SessionEnd/Interrupt沿用官方root-only边界，子任务使用SubagentStart/Stop。
SessionEnd表示当前受管内核会话关闭，并非用户归档聊天。关闭先在现有认证回调通道
请求core真实shutdown，保持传输可用以接收SessionEnd，再收束子进程；全过程仍受原
12秒关闭截止限制。后台任务、审批、模型预留和进程组收束后才保存终态与推进队列。
取消之后可以记录实际Interrupt/SessionEnd回执，但不能启动新的命令、MCP或模型效果。
查询/离线分叉元数据等被动工作流不执行这些hooks；实际加载的子会话继承审核快照，
独立只读检查agent不注入原生hooks。压缩未确认结果继续遵守既有工作流禁止盲重放规则。

### 主聊天提交和结束检查

同步UserPromptSubmit在官方聊天身份建立后、首个turn/start之前执行，覆盖普通首发、
队列新一轮和已批准的App ui/message；不把steer、压缩、审查/修订反馈当作新提交，
子智能体不额外触发。提交阻止/失败不会发送模型请求；附加上下文保留插件来源并标为
参考数据，不增加授权。合计上下文上限32 KB。命令stdin使用对应官方事件字段：
prompt，或last_assistant_message/stop_hook_active，沿用同一聊天的稳定session_id。

普通聊天在最终模型回答及既有独立审查后执行Stop；App消息在同一受控投递中执行。
Stop block最多允许一次同运行修订，然后以stop_hook_active=true再检查；重复block或
continue=false保留回答并进入needs_attention，不循环。修订复用原权限、审批和预算；
Stop执行后无论是否修订，都重新计算文件/测试验收，已要求的独立审查重新执行一次；
检查命令本身也可能修改文件，不能沿用检查前的通过结果。插件反馈
同样只是带来源的参考数据，上限32 KB。成功仅清除当前插件/内容摘要对应的Stop失败，
不清除其他失败；实际工具副作用与未知状态保持原证据。

每阶段先原子认领plugin_hook_phase回执，身份为run_id/event/attempt；记录输入、结果、
started_at/closed_at和running/completed/failed/interrupted。GET /api/runs/:id的hook_phases
及plugin_hook_lifecycle事件供详情回放。完成的提交阶段不重复调用；未完成/冲突阶段
拒绝重放，Stop的同attempt也不能重做。刷新继续当前宿主审批；进程冷恢复把running
回执标为interrupted，保留审批/子调用证据，不能以刷新或重启自动重新执行命令。
取消、截止、撤权沿用既有executor的进程组清理和unknown规则。阶段completed表示
已取得检查结果，具体通过/阻止还需读取结果；不等于整个任务验收成功。

### Apps：资源快照与隔离面板

保留工具的 `_meta.ui.resourceUri` 和 `_meta.ui.visibility`。未声明visibility时默认
model/app均可见；app-only工具不进入模型目录，只能通过受控App/hook入口使用。
model-only来源工具仍可提供App模板，但不能因此被UI再次调用。资源URI必须ui://；
兼容openai/outputTemplate时也要求ui://。工具元数据改变后发现流程重置已有工具授权。

工具正常返回后，通过同一官方会话resources/read读取单一HTML；仅接受匹配URI及
text/html;profile=mcp-app或text/html，最多1 MB。网络声明及标准设备presence marker按[当前MCP Apps契约](app-parity.md#mcp-apps-declaration-network-and-external-links)解析；未知字段仍失败。视图失败不伪造原工具失败；原工具未确认成功时禁止App工具调用。
资源读取和取消复用会话取消令牌及清理；取消初次加载保留已确认的工具结果。后续
重新加载只读资源，不重新调用原工具。显式重载通常30秒，可用timeout_seconds缩短到
1–30秒；loading→ready/failed/interrupted/timed_out，宿主重启把loading记interrupted。
连接授权或工作目录变化时视图变为revoked/stale，不执行旧HTML。

内容控制域新增“插件 App”标签，保存面板位置和当前选择，显示本聊天最近20个实例。
资源/结果/操作回执保存在mcp_app/mcp_app_action实体中；刷新恢复已保存结果和进行中
操作，未提交的任意iframe DOM/JS状态不序列化。初次资源读取仍受原运行预算限制。

UI通过独立静态mcp-app-proxy.html和第二层opaque-origin blob iframe运行，均只允许
scripts；独立设备sidecar可在获准能力范围使用自己的隔离same-origin，精确授权及撤销见app-parity.md，不能在Workbench来源获得same-origin。默认不授予弹窗、表单导航或宿主API权限。代理及内容CSP限制脚本/
样式为内联、图片为data、网络连接和外部导航/子框架；消息核对真实窗口来源及随机
通道token。桌面主页面继续script-src self/API来源检查，仅代理文档使用独立CSP；
iframe不继承preload桥。浏览器与Electron回归验证存储/API/请求/导航代表性隔离路径，
不把这些fixture当作任意第三方脚本的完整安全认证。

桥接依据[MCP Apps规范](https://github.com/modelcontextprotocol/ext-apps/blob/main/specification/2026-01-26/apps.mdx)，
支持ui/initialize→ui/notifications/initialized后依次发送tool-input和tool-result；
支持ping、同一模板resources/read、同连接App可见工具的tools/call、size-changed/log
通知和teardown。请求正文最多64 KB。支持下文的ui/message与ui/update-model-context；任意资源/
外部链接、DOM草稿、设备能力与更多展示模式未实现，返回不支持，不伪装成功。

### App操作：复用运行，不隐式续写内核聊天

GET /api/mcp-apps?project_id=...&thread_id=...列出视图。POST /api/mcp-apps/:id 的
reload/cancel-load/call/resolve动作使用body中的project_id/thread_id绑定当前root。
call另传request_id/name/arguments和可选timeout_seconds；服务端只映射同连接且App
可见的工具，校验原schema，生成McpApp运行操作。App调用仅在当前聊天空闲时开始；
原始FullAccess降为WorkspaceWrite，已有read-only限制保持，写入类工具再次审批。
不调用模型，仅复用普通运行的互斥、工具/审批/elicitation、时限、取消、证据和恢复。
默认总预算120秒，上限120秒，MCP活动时间仍30秒。后续普通聊天不继承operation。

视图内RPC ID按连接通道命名空间隔离；宿主把request_id绑定view_id及内容指纹，
原子运行身份避免同一请求重复发送。浏览器断开不取消后台运行，回执刷新可重新接管
审批/取消；隐藏视图不暗中重放。运行结果未知的可变调用记unknown，阻止后续App
操作；宿主重启将running回执记unknown。resolve需要人工reviewed:true及对应action_id，
只能在操作收束后解除。确认保留旧证据/失败状态，仅允许后续运行不再被该投递未知
阻塞；不把人工确认写成已验证成功，也不重发原请求。App-only操作不创建原生聊天
回合；工具结果不自动注入后续模型上下文，可通过下面的显式回传请求提供。

### App上下文回传与聊天消息

POST /api/mcp-apps/:id/context使用相同作用域，body包含request_id、method、params及
可选timeout_seconds（1–120秒，默认120）。method为ui/update-model-context或ui/message。
沿用普通运行、持久审批、快照/事件重连、取消、时限和mcp_app_action回执；重复同一
身份只返回原回执，改内容拒绝。忙时拒绝，不隐式steer或排队。源工具、连接、root及
unknown门禁和App工具调用一致；等待期间撤权会取消操作。
在App操作期间明确排队的普通用户消息按新聊天回合发出，不继承App或compact操作类型。

update-model-context接受最多32 KB参数：content为至多16个type:text/text块，
structuredContent为对象；未知字段及图片/资源块拒绝。批准前不发布，也不调用模型；
批准后原子保存最新mcp_app_context及完成回执，替换该App的上一版，空对象可清空内容。
每聊天最多20个有效App上下文/合计64 KB。面板显示已保存内容，刷新和冷启动保留。
后续普通聊天及App消息在启动时固定快照，送入官方回合前再次核对来源授权和root；
参考数据带App名称、源工具及回执身份，不是新增工具授权。撤权或已移出可见历史的
源工具不会在未来回合重新注入；已进入原生历史的内容不会被这一动作抹除。
首次实际投递沿用external_context记忆污染规则，保存但尚未投递不改变记忆资格。

ui/message仅接受role:user及单个非空type:text/text对象。批准后通过同一受监督官方
app-server聊天路径启动模型，保留App来源；模型工具仍按普通权限、审批及hooks执行。
此操作不会被误判为compact。已开始投递但取消/失败或冷启动未确认时，回执标记unknown，
刷新仅挂接运行/审批，不能自动重发消息。明确人工核对沿用resolve，只解除未来阻塞。
当前桥接等待该运行完成再回复空结果；未提交的iframe草稿仍不保存。


## 原聊天定时续办

GET/POST `/api/scheduled-tasks`、PATCH/DELETE `/api/scheduled-tasks/:id` 与模型原有
create/list/update/delete_scheduled_task共享同一配置/调度实现。UI可创建、完整编辑、
暂停/恢复、查看聊天及停止本次运行；编辑草稿按项目/聊天/计划落在本机，刷新后再次
打开可继续，丢弃草稿可放弃旧修订。模型创建、更新与删除仍经原工具审批及证据链。

`kind:heartbeat` 必须绑定目标主聊天target_thread_id，模型创建时可省略该字段以使用
当前聊天；目标须在当前项目且未归档，实际工作目录快照保持一致。`kind:cron`沿用
独立只读新聊天；同项目完整编辑保留原工作目录绑定，不因表单回传kind/workspace_id切回共享目录。不带kind/target的既有调用仍使用独立模式。心跳支持read-only或
workspace-write，拒绝full-access；模型不能超出当前任务权限或跨项目设置计划。
未来文件/命令/MCP等操作仍分别审批，创建计划不会授予命令执行许可。目标聊天继续
使用官方已有内核身份、上下文及原未知结果/验收约束，不复制历史或清除失败证据。

两类计划均使用现有once/5字段cron/IANA时区解析。once时间必须为带偏移且位于未来的
RFC3339；暂停后恢复会重新计算未来时刻，不补发暂停期间各个周期。新计划默认每次
300秒、64000Token，接受1–86400秒及1000–1000000Token；共享原运行预算与取消。
旧记录缺省时保持原1800秒/未设置Token上限，编辑后按明确保存的预算执行。
stop_on_success表示一次运行达到completed即停止周期；不把一次成功检查等同于项目
总体完成，不解析模型文字自动归档聊天。

编辑可提交revision防止覆盖他人更新。运行中仅可暂停后续派发；POST
`/api/scheduled-tasks/:id/cancel`关闭后续计划并调用原cancel_run，等待本次真实运行
收束。删除/完整编辑活动计划拒绝，先停止本次再操作。暂停不隐含撤销已经开始的
运行。配置保存的request_id是创建幂等标识，同标识同内容复用已有记录，不同内容
拒绝，删除后的旧创建请求不复活计划；UI保存请求标识也随草稿恢复。

派发前在同一存储事务写schedule_occurrence与计划认领，occurrence_id作为原start_run
的client_request_id。调度/编辑/取消串行认领，聊天忙、队列pending/delivering/sending
或相同目录有写入运行时延后，保留到期槽，不生成新聊天或消费本次时刻。实际启动
仍受原数据库单聊天活动运行唯一约束；计划不能覆盖用户消息。认领后记录run_id；
最终状态要等原runtime活动作用域、审批和后台任务退出后再收束。回调只更新所属
occurrence，删除、旧回调或冷恢复状态不会被覆盖；调度轮询还会核对已确认运行，
补上丢失的完成回调，不重新请求模型或执行工具。无确认run的认领暂停并留证。

运行非completed、预算结束、取消、启动失败或宿主重启会暂停计划，保留last_run_status、
结果和occurrence。冷启动通过run_request找回已创建run_id，标记interrupted并停用，
旧回调不能覆盖，重复冷启动也不改写原中断回执；需要用户重新安排/恢复，不重新
发送该次任务。未派发且已到期的有效计划仅合并触发一次，cron下次按当前时间计算。

通知为持久化的工作台内通知，不是邮件/聊天外发或OS通知。GET `/api/schedule-notices`
读回，POST `/api/schedule-notices/:id/read`幂等标记已读。notification_policy为changes
（心跳默认）、failed_runs_only或all（独立模式默认）；失败与需要审批/回复始终提示，
成功仅按策略提示。changes比较规范JSON中的原运行status与完整result的SHA，首次
成功或结果文本变化提示，同结果保持静默；这是精确结果变化判定，不保证模型措辞
变化一定代表语义变化。stop_on_success触发的停止也作为变化提示，failed_runs_only
仍静默成功。通知按occurrence/attention或result去重，刷新、重复核对不重发，已读
状态保持；运行收束时将该次待处理通知标为resolved，保留原已读状态并退出未处理列表。通知不进入模型上下文，完整运行/调用证据仍在原聊天。

调度器仅在本机宿主运行时每秒检查，使用已有提供商及真实官方app-server；不保证
应用关闭、系统睡眠时唤醒，不引入云调度或脱离运行的后台hooks。当前通知不自动
归档目标聊天。外部模型/桌面操作兼容性仍需相应单独验证。


### 聊天右键菜单、读态与删除（0.6.14）

ThreadRow的右键/ContextMenu/Shift+F10与主窗口快捷键共用目标动作模型。Electron调用受控`showThreadMenu`桥，菜单native wire的separator仅id/type，其他项目允许label/icon/accelerator/enabled/checked/submenu；由主帧sender、深度/数量/文本/ID白名单验证，返回选中ID而非执行任意命令。原生坐标乘zoom再按窗口DIP夹取，图标为16/32px template，临时accelerator不注册到全局。新菜单等待旧popup真正关闭；导航/销毁/取消丢弃旧回调。Web使用同一模型的嵌套可访问表面，支持左右/上下/Home/End/文字跳转/Escape、hover安全移动、边缘翻转和焦点恢复。默认菜单移除分享，不提供云链接替代物。

读态`GET /api/threads/:id/read-state`返回`{available,read_state:{firstUnread,revision}|null,reason}`；`firstUnread`为空表示已读，否则是原生threadStart/turn标记。POST同路径必须给`{operation:'read'|'unread',expected_revision,operation_id}`，走官方thread/readState/update；冲突409须新的用户动作，不自动toggle。菜单使用打开时的原意图和revision；明确打开聊天、可见前台回合结束标读，用户在当前聊天手动标未读不会被普通轮询立即覆盖。列表/详情提供持久缓存读态；可选原生查询失败不使整个历史页失效，显式操作仍返回错误。

`POST /api/threads/:id/delete/preview`生成当前digest与child/shared-history计数；`DELETE /api/threads/:id`须`{operation_id,digest,reviewed:true}`且idle，先持久化操作/锁，再调用官方thread/delete并清宿主实体。官方spawn子树及旧role后代清理，独立用户fork不级联，所需共享run/附件保留。工作区文件不删。专属schedule及receipt、输入/队列控制、非共享draft/历史清理；无target的独立auto schedule保留新聊天任务，但清已删last-thread指针。锁顺序schedule→message→configuration，防worker捕获旧状态后写回。未知结果返回非2xx并保持锁，不重放；`GET /api/threads/:id/delete/operations/:operation_id`只读返回`{operation}`。UI持久保留未知操作ID，可重新核对。

### 聊天项目迁移与工作区打开（0.6.14）

`POST /api/threads/:id/project/preview`的`{project_id}`生成digest/from/to/root及files_moved:false。POST同`/project`须project_id/digest/reviewed:true/operation_id，受idle、未保存草稿（含voiceRecovery）、PTY/输入、定时、原/目标目录指纹及授权检查。当前安全路径为单目录本地shared→单目录本地shared；工作树、多目录、projectless私有目录和未确认操作明确拒绝。不把只改侧栏当迁移。原生ThreadSettingsUpdate空ack不是成功：必须收到匹配settings通知，核对同ID的实际cwd，并用新连接验证持久值，才提交host thread/kernel_session/workflow_options及sidebar assignment。历史run.request不改、文件不搬、独立fork不改。首个迁移后新turn清旧full-access批准并遵守较小权限；后续用户明确新选择可生效。Web仅消费明确项目迁移的重置标记，跨窗口以storage事件刷新受影响聊天；不从任意历史run恢复临时App调用的权限模式，避免误覆盖用户当前选择。未知回执保持workflow锁且`GET /project/operations/:op`可查。

SidebarPreferences新增可缺省的`thread_projects:Record<threadId,projectId|''>`，缺省按执行project归组、空串表示移出归类。此字段自身不授权执行目录，旧客户端保存时保留已有值；CAS校验引用，保留名称“项目”不能自建分区。分区移入按原版取消置顶，既有手工行序保留Alt+上下键。

打开方式先读取真实execution scope的files根和project_fingerprint，再通过Desktop既有external-editor目标准备重新校验。固定Finder/Terminal以系统参数执行，无shell；其他目标来自已配置且命令身份有效的编辑器。operation_id、epoch、回执及unknown人工核对由既有launcher提供，workspaceOpen记录独立于externalEditors配置。桥只接收已知project/thread/root指纹与固定目标，不接任意命令。复制目录使用实际执行root；nexus深度链接仅本机定位，不冒充公网URL。菜单转录复制可见用户/助手Markdown，不导出内部工具JSON。

来源与未覆盖分支见[菜单报告](../analysis/thread-menu-parity-20261102/report.md)。

## 全局命令搜索

侧栏搜索及Cmd/Ctrl+K打开独立浮层；空态提供新聊天/打开文件夹及最近聊天，输入后按All、Actions、Chats、Files、Text搜索。聊天覆盖标题/项目名与正文命中；文件及内容限用户选择的已登记可用项目，当前项目沿用当前聊天工作树，其他项目用其共享目录。继续使用既有只读搜索的路径保护、深度/文件/时间/结果上限，不扩大目录权限。Space未连接时不展示其范围。

方向键选择、Enter执行，Tab/Shift+Tab循环范围，F6在输入与位置控件之间切换，Escape/外点关闭并恢复焦点。关闭/查询/位置变化撤销旧读取，过期回执不进入新结果；搜索不改变原侧栏排序、折叠或选中历史。未保存文件时禁用会切换聊天/项目的结果。创建项目使用“项目名称＋源文件夹”弹窗，支持原生选择、展开手填路径、多目录主目录/移除及既有范围审核，复用既有POST与必要的名称PATCH；详细证据和交付状态见[本次报告](../analysis/search-release-20261104/report.md)。
