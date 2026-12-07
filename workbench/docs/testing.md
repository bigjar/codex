# 验证入口

代码收尾在 `codex-rs` 下运行 `cargo test --locked -p codex-workbench --lib deliveries` 及 `cargo test --locked -p codex-workbench --test run_budgets`。覆盖同文件不同断言、验证脚本内容变化、Python 语法补验、临时脚本清理，以及官方 app-server 在原会话内请求一次补验的正反例。历史回放入口见 `workbench/src/runtime/closure_replay.rs`，需提供冻结的原始/最终工作区、调用及其开始结束事件。回放核对宿主结算，真实模型另起工作区执行并用独立业务测试评分。

代码任务长文件与执行提示在 `codex-rs` 运行 `cargo test --locked -p codex-workbench --test contracts code_tools_locate_patch_and_restore_large_sources_by_version`、`cargo test --locked -p codex-workbench --lib policy::tests` 和 `cargo test --locked -p codex-workbench --test run_budgets ptc_guidance`。分别覆盖大文件定位、整文件版本冲突和恢复，以及同一批读取、缺依赖诊断到下一模型回合的传递。

按文件验收使用 `cargo test --locked -p codex-workbench --test deliveries` 和仓库根目录的 `SHELL=/bin/sh node workbench/web/tests/run.cjs file-delivery delivery-checks`。浏览器检查交付文件、输入检查和任务级错误分别显示，单项重验可持久化，已验证版本可按摘要打开。复测原任务时分别记录宿主终态、文件摘要与独立业务结果。

交付收尾的定向回归在 `codex-rs` 运行 `cargo test --locked -p codex-workbench --lib office_attempts`、`cargo test --locked -p codex-workbench --test run_budgets --test deliveries`。macOS 命令环境用 `cargo test --locked -p codex-workbench --test contracts workspace_commands_can_use_installed_toolchains_and_private_scratch` 覆盖 Git、已安装的 Python/Node 及临时目录的生命周期。原生 PPT 表格使用 `cargo test --locked -p codex-workbench-artifacts office_table_check` 和 `cargo test --locked -p codex-workbench --test artifact_model_tools`。真实模型复测应分开记录文件内容、宿主终态及实际渲染结果。

在 `codex-rs` 运行 `cargo test --locked -p codex-workbench --test artifact_model_tools` 可验证内置 PowerPoint 创建入口、可编辑中文和特殊字符、多页顺序、重名保护、只读目录与撤销。聊天交付另用 `SHELL=/bin/sh node workbench/web/tests/run.cjs file-delivery` 验证预览下载。真实模型从 CSV 制稿与同会话另存修订版需单独验收金额、页数及原件保留。

输入预测使用 `cargo test --locked -p codex-workbench --lib composer_predictions::tests`（`codex-rs`）和 `SHELL=/bin/sh node workbench/web/tests/run.cjs local-completion`。本地假模型验证默认开启、显式关闭、对话上下文、轮次绑定、过期结果与收据重放。预测夹具在 128 tokens 的预算内模拟推理用完额度，返回 `length` 和空正文。浏览器通过默认设置验证真实轮次完成后未聚焦时的空输入框灰字、输入法组字、Tab 接受后继续编辑及运行数量。

PPTX 演示画布使用 `SHELL=/bin/sh node workbench/web/tests/run.cjs artifact-objects artifact-groups file-delivery file-panel artifact-shared-session`，覆盖带 UTF-8 BOM 的 OOXML、顶部工具栏、左侧页标和方向键、画布滚轮翻页及放大平移、适应窗口和缩放、全屏、页引用及现有对象保存。Rust 侧运行 `cargo test --locked -p codex-workbench --test artifact_objects --test artifacts --test artifact_sessions -j2`。

文件分栏与 Markdown 文档布局使用 `SHELL=/bin/sh node workbench/web/tests/run.cjs file-panel conversation-fidelity header-context shell-split shell-regions file-delivery theme-alignment markdown mermaid`。检查聊天标题和文件标签在同一行且分隔线相接，标签和工具按钮排除原生窗口拖动，HTML 与 Markdown 鼠标/键盘切换、预览状态和草稿保留，正文默认占满文件面板，文件树可重新展开，源码跳转、宽表滚动、代码语言标签、聊天代码复制与换行及日期中的单波浪号正常，变更卡默认展示前三项并保留逐文件差异和继续展开。

文件默认预览使用 `node workbench/web/tests/run.cjs artifact-objects artifact-groups file-panel file-delivery artifacts artifact-viewer artifact-drafts artifact-shared-session`，通过 `WORKBENCH_BIN` 指向本次构建的内核。真实宿主和 Chromium 验证 XLSX 原始列宽、跨行列滚动、视口内挂载、底部工作表切换、菜单内编辑、PPTX 默认幻灯片和 Markdown 正文/源码切换、HTML 全高沙箱预览和源码切换后的网页状态，并回归文件交付及产物保存。Rust 侧在 `codex-rs` 运行 `cargo test --locked -p codex-workbench --test artifacts --test artifact_objects --test artifact_sessions -j2`。

2026-11-04全局搜索浮层：默认Web地图加入 `command-search`，定向使用 `SHELL=/bin/sh node tests/run.cjs command-search sidebar-layout ui-unification ux-alignment project-dialog project-environments project-permissions`（web目录）。新组经真实隔离宿主与本地假模型验证正文、文件名/内容、跨项目位置和实际编辑器打开、快捷操作转创建项目、Tab/ShiftTab/F6/方向键/Enter/Escape、焦点和外点、迟到请求/错误、深浅主题及390px；`COMMAND_SEARCH_SCREENSHOTS`保存合成截图。侧栏测试改为验证搜索不会展开/筛选原列表，保留历史/排序/分页断言。权限回归在完整矩阵创建多于5个项目时，先用真实“展开显示”入口找到目标项目，再切换权限；原迟到回执和持久化断言保留。App与编辑器打开顺序改变要求最终统一构建、完整Web、Desktop默认及同一候选/安装路径的专项，不重复未变的Rust全套。实际结果见[交付记录](../analysis/search-release-20261104/report.md)。

2026-11-04创建项目弹窗：在 `workbench/web` 运行 `npm run build` 和 `SHELL=/bin/sh node tests/run.cjs project-dialog project-environments project-menu project-permissions`。默认Web地图加入 `project-dialog`，用隔离真实宿主验证520×328空态、名称保存/重载、已有名称保留、目录选择取消、手填路径、多目录去重/主目录/重新确认、错误可恢复、移除、焦点/Escape，以及390px和浅色布局。`PROJECT_DIALOG_SCREENSHOT_DIR=/绝对路径`保存生产界面截图。其余浏览器用例共用 `addProjectFolder` 展开路径入口，原业务断言保留。桌面 `node tests/electron.cjs` 经真实Electron目录选择桥验证列表和默认名称。只改前端及测试入口，不重复Rust全套；这些检查不证明已安装应用更新。原版静态证据与本次范围见[对照记录](../analysis/project-dialog-20261104/report.md)。

2026-11-04用户提问卡片：在 `workbench/web` 运行 `npm run build && node tests/user-question-card.cjs`。独立测试使用真实React组件、受控深浅主题和合成请求，验证编号/方向键选择、明确提交、原始回答内容、多题保留、自定义回答、busy/新请求重置，以及320/430px长内容滚动和底部操作可见；`SCREENSHOT_DIR`可保存截图。测试不连接模型或读取用户资料。纯前端变更无需完整Rust/Desktop回归；构建和组件测试不能替代安装包验收。

## 项目权限持久化（2026-11-04）

`cargo test --locked -p codex-workbench --test project_permissions --test permissions -j2`以临时SQLite和真实API验证明确确认、严格字段/类型、无项目/关闭/不存在项目拒绝、项目隔离、普通项目编辑保留、降级保存及宿主冷恢复。原额外授权的turn/session和撤销回归保留。

Web默认地图新增`project-permissions`；`node tests/run.cjs project-permissions permissions thread-menu project-environments`使用生产界面、真实隔离宿主与本地假模型，覆盖取消/批准、新聊天实际完全访问执行、刷新/空浏览器上下文恢复、已有同源窗口同步、迟到列表与保存回执隔离、项目切换、只读及降级持久化、失败保存保留旧值。`permissions`在需要受限模式的用例中明确切回请求批准，不再依赖新聊天隐式重置。`interactive-tasks`的新聊天直接校验继承只读及实际请求模式，保留队列、并行聊天、恢复和草稿原断言。此测试不连接真实模型或修改用户资料；宿主重启由Rust冷恢复用例独立证明。跨授权持久化边界需默认Rust/Web、Desktop、Clippy/no-default/格式和上游边界检查；构建不等于实际安装包已更新。此次全量回归发现主题窄屏检查可能采样侧栏切换的中间帧；该检查等待响应式收起和两帧布局后取样，原无溢出、不重叠及边界断言保持不变。

2026-11-04侧栏更新时间排序：`cd workbench/web && npm run build && node tests/run.cjs sidebar-layout thread-menu thread-actions ux-alignment`。`sidebar-layout`使用乱序合成API验证更新时间倒排、选中/运行/等待状态不提升排序、最近/分区/置顶及手动顺序、轮询收到真实更新时间变化后重排；`thread-menu`用真实隔离宿主验证打开及标读前后更新时间和顺序不变。纯前端排序修复采用构建和聚焦浏览器回归；上述检查本身不要求Rust或Desktop全套，也不能证明安装包已更新。后续实际交付另完成统一打包、Desktop默认检查和候选/安装路径的 `analysis/sidebar-sort-20261104/packaged-sidebar.cjs` 专项；以 `DESKTOP_EXECUTABLE` 指定真实包、`SIDEBAR_PACKAGE_LABEL`区分证据。专项采用临时合成资料，不提交模型任务；刷新只验证排序，不假定首次接入的默认initialThread。安装和数据保留证据见[本轮记录](../analysis/sidebar-sort-20261104/report.md)。

`DESKTOP_PROJECT_PERMISSIONS_ASSERT=1 WORKBENCH_BIN=/绝对路径/固定内核 npm --prefix workbench/desktop test`在原生Electron主流程中经真实项目API确认完全访问，检查新聊天、原聊天刷新、退出时旧内核死亡及相同临时资料的新进程重启后恢复；保留原临时设备授权过期/始终许可及撤销断言。对签名包使用同一标志和`DESKTOP_EXECUTABLE=/绝对路径/包内可执行程序 DESKTOP_TEST_MINIMAL_PATH=1 node workbench/desktop/tests/electron.cjs`，不运行原用户资料。全量Web的`artifact-rich-viewer`另要求`WORKBENCH_TEST_ARTIFACT_PDF`指向本机LibreOffice实际转换的两页合成PDF；缺失夹具不能计为通过。

本次结果：Rust427项、无默认库78项、状态88项、Web80组按20＋4＋56分段、Desktop默认及最小PATH实际包均通过；保留初始失败与夹具前提，身份及边界见[验证记录](../analysis/project-permissions-20261104/report.md)。

## SkillHub 原生技能集成（2026-11-04）

默认Web地图新增 `skillhub`（79组）。`node tests/run.cjs skillhub integrations navigation plugin-picker` 使用临时真实Rust宿主和专用loopback SkillHub夹具，覆盖上游分页/分类/组合搜索、迟到搜索隔离、失败重试、空结果、固定版本ZIP下载/文件预览、全局与项目安装、统一启停/卸载、资源索引、深浅主题、草稿保留和430/320px详情。`SKILLHUB_SCREENSHOTS=/绝对路径` 保存生产UI截图。宿主只通过环境变量绑定夹具来源，不模拟产品API或操作现有资料；其余浏览器组也使用该隔离来源。既有 `integrations` 明确选择“已安装”后检查原管理流程。

在 `codex-rs` 运行 `CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false cargo test --locked -p codex-workbench --test skillhub --test skills --test plugin_packages -j2`：新增5项真实本地HTTP/ZIP用例覆盖响应形状、命名空间、分页参数、302、完整包/惰性脚本、重复安装与冷恢复、项目范围/主开关、路径/版本/外部跳转/内容篡改拒绝、资源读取与即时撤权；同时回归已有独立技能及插件包。测试不使用真实模型或在线社区。

显式运行 `node workbench/analysis/skillhub-integration-20261104/live-probe.cjs` 会访问真实SkillHub并在新建临时资料中预览/安装/停用/卸载样本，绝不运行包内脚本或读取现有用户资料。该在线检查不加入默认门禁；上游变化或网络不可用应如实失败。当前证据见[实测回执](../analysis/skillhub-integration-20261104/live-host-verification.json)。产品合同见 [runtime.md](runtime.md#skillhub-原生技能目录)。初次源码集成未运行完整Desktop/全仓矩阵，不能把该次聚焦证据当作安装验收。

0.6.15桌面交付另运行 `WORKBENCH_BIN=/绝对路径/候选包/Contents/Resources/workbench/codex-workbench npm --prefix workbench/desktop test`（53单元、6独立Electron探针及开发主窗口），并以 `DESKTOP_EXECUTABLE=/绝对路径/包/Contents/MacOS/NEXUS\ Workbench DESKTOP_TEST_MINIMAL_PATH=1 DESKTOP_THEME_ASSERT=1 DESKTOP_SPACING_ASSERT=1 DESKTOP_THREAD_MENU_ASSERT=1 node workbench/desktop/tests/electron.cjs` 分别验证候选和实际安装路径。真实SkillHub包内探针为 `DESKTOP_EXECUTABLE=... SKILLHUB_DESKTOP_LABEL=candidate|installed node workbench/analysis/skillhub-integration-20261104/desktop-skillhub.cjs`，始终强制临时profile/data/workspace，并核对实际包内核、签名清单、版本及重启身份；不支持在原资料中执行安装测试。两次实际主流程及两次SkillHub均通过；首次开发启动超时、并行运行时外部编辑器夹具等待超时保留在日志，最终串行Desktop默认命令完整退出0，未改超时或断言。

原资料验收由冷备份/原路径替换前后整树摘要、安装版只读API和正常Launch Services/CUA分开证明；当前消息/运行/事件/调用、聊天/项目/集成记录及模型配置均做内容摘要比较，不只计数。完整全仓Rust/Web未重复，沿用功能实现阶段的有范围证据；新增版本仅改变发行标记，不声称重新验证未触及功能或全部OS权限。实际结果见[安装验收报告](../analysis/skillhub-integration-20261104/report.md)。

## 聊天右键菜单（0.6.14）

Web默认地图新增`thread-menu`至78组，状态地图88项不变。该组用真实临时宿主/官方内核和假模型验证：菜单顺序/无分享、非当前目标重命名、ContextMenu/Shift+F10、置顶/分区/取消置顶/保留名称、经预览真实跨项目迁移及实际cwd、复制、读态CAS/冷恢复/打开标读、真实分叉、新窗口、Desktop启动桥的受控目标载荷、删除确认/源404/独立fork历史/文件保留及窄屏边界。`THREAD_MENU_SCREENSHOTS=/绝对路径 node tests/run.cjs thread-menu`保存合成截图；bridge部分为明确stub，不当作OS打开的证明。`ux-alignment`的分区入口改走嵌套菜单，手工排序改用Alt+上下键，保留原持久化断言。

Rust新增`cargo test --locked -p codex-workbench --test workflows thread_ -- --test-threads=1`的5项真实生命周期门禁，以及`--test navigation_alignment`的归类/CAS/旧客户端保留/不改执行scope/保留名称用例。覆盖官方读态、删除原生与旧role子树、独立fork共享证据与继续、未知锁/不重放、定时/输入清理，及同native ID settings通知/读回/无cwd覆盖冷恢复/host重开后真实目标文件读取。跨项目只允许已验证的shared单目录安全路径，拒绝worktree、多目录、未保存草稿/voiceRecovery、PTY、heartbeat和目录指纹变化。独立只读审阅另检查工作流旧preview快照清理与恢复转写不丢失。

Desktop默认增加thread-menu和thread-workspace单元（合计53单元）以及第6个独立Electron真实Menu/MenuItem/NativeImage探针。`DESKTOP_THREAD_MENU_ASSERT=1`在完整Electron流程中额外走实际preload/受控IPC/原生模板嵌套选择；此探针控制popup回调，不当作OS选择。与`DESKTOP_THEME_ASSERT=1 DESKTOP_SPACING_ASSERT=1 DESKTOP_EXECUTABLE=/绝对路径/包内可执行程序 DESKTOP_TEST_MINIMAL_PATH=1`并用核对同一签名包。真正可见native popup、重命名取消与Escape由CUA安装验收；隐藏popup实验不计通过。

`local-memory`的运行完成辅助函数先等待真实/runs/stream HTTP200，再按thread轮询，避免在线程尚未创建时将404误判为完成。`spacing-alignment`显式关闭窄屏侧栏后验证输入区，保留原控件边界/无重叠断言。Desktop精确preload白名单增加四项受控桥，旧条目及隔离断言保留。 `plugin-native-events`自动批准轮询先检查运行状态，只尝试可用按钮；旧审批卡在ack后禁用/移除时的短暂定位超时返回下一轮状态检查，保留完整phase/最终结果断言，避免等待已完成运行的旧按钮。

2026-11-03安装窗口冷启动暴露菜单准备强制读取native读态超过12秒。菜单打开改用thread detail内已观察的read revision，真正标读仍经服务端CAS；`thread-menu`新增禁止菜单强制GET read-state且4秒内弹出断言。此后仅改ThreadActions.tsx时，用可逆源码hash证明其他所有产品输入未变，重跑thread-menu/thread-actions/ux-alignment/sidebar-layout、88状态、Desktop默认与实际包；保留先前420 Rust/78组Web作为有边界的基线，不能写成修复后重跑全套。

本次跨宿主数据、native生命周期、权限和队列边界，要求统一构建、Workbench默认Rust全套、78组Web/88状态、Desktop默认与同包Electron，而非只验CSS。上游源码未改，不强制重跑未改的native/Office/TeX等默认ignored专项；实际失败、最终同源通过范围及安装/保留清单见[报告](../analysis/thread-menu-parity-20261102/report.md)。

## 侧栏、字体与输入框间距（0.6.13）

2026-11-04输入框跳动回归：`spacing-alignment`阻塞草稿保存响应，检查连续输入、保存中和保存完成时输入框上下边界、高度及工具栏位置一致；同时模拟版本冲突，检查错误提示与重新读取入口可见、输入内容保留。正常保存状态不占布局空间。此修复仅涉及状态提示的布局，验证采用Web构建和该聚焦浏览器回归，不要求Rust及Desktop全套。

Web默认矩阵增加`spacing-alignment`至77组。用生产UI和隔离合成API验证30px行/31px行距、32px项目和聊天/归档文字缩进、项目悬停与折叠、430字重/21px行高、桌面空输入框98px/44px编辑区/20px行高/28px发送按钮、字体切换时同宽重排并保留草稿选区、长草稿上限和清空收缩，以及760/430/320px控件边界。`SPACING_SCREENSHOTS=/绝对路径 node tests/run.cjs spacing-alignment`输出合成截图。`theme-alignment`继续覆盖运行中按钮，并加入900px窗口、520px侧栏的窄容器用例；不能仅以窗口宽度判断按钮空间。

`DESKTOP_SPACING_ASSERT=1`在Desktop Electron完整流程中额外核对签名包内空框98px/编辑区44px/20px行高、430字重、30px新聊天和28px工具按钮，可与`DESKTOP_THEME_ASSERT=1`同用；不读取开发CSS。

Desktop独立`companion-electron`测试夹具显式保活至测试关闭，避免最后窗口关闭导致主上下文提前销毁；仍断言零窗口、CSP、隔离及命令白名单，不改变产品退出行为。

本次全局密度和输入框重排要求统一构建、88项状态、完整77组Web、Desktop默认与同一签名包Electron门禁；Rust运行行为未改，仅发行版本，不重复414项Rust全套和原生JS专项。原版REA父记录、精确CSS层序/默认骨架测量与原版GUI未观测边界见[间距对照](../analysis/spacing-parity-20261102/report.md)。

## Codex 视觉主题与输入框布局（0.6.12）

Web默认矩阵增加`theme-alignment`至76组。该组使用生产构建、隔离宿主与合成模型，验证原版深色主区/输入框/上下文卡颜色、浅色与系统实时切换、系统主题设置色板、自定义背景/文字/字体持久化、模型选择移至右侧、已保存草稿的可访问安静状态，以及320/430px长模型名称下空闲/运行中的控件边界与无重叠。
`THEME_SCREENSHOTS=/绝对路径 node tests/run.cjs theme-alignment`输出合成空聊天、对话/卡片、浅色和窄屏截图；有限动画在截图中完成，交互断言仍使用实际状态。独立只读复核发现并修复浅色选择器覆盖，320px实测发现并修复语音控件收缩竞争；断言不放宽。

此次修改全局主题与输入框DOM顺序，要求最终统一构建、88项状态测试、完整Web矩阵、Desktop默认覆盖和同一签名包Electron验证。Rust产品行为未变，仅发行版本更新，因此不重复Rust414项/原生JS专项；预算语义仍以0.6.11回归为基线。来源、实际首次失败及修复、通过范围和安装核验见[本轮报告](../analysis/visual-theme-20261102/report.md)。

`attachments`的预览背景断言随已取证控制面更新为RGB45，并通过canvas归一化CSS颜色序列化；原快照/权限/附件排队断言保留。`DESKTOP_THEME_ASSERT=1 DESKTOP_EXECUTABLE=/绝对路径/包内可执行程序 DESKTOP_TEST_MINIMAL_PATH=1 node tests/electron.cjs`额外在真实包内核对深色主区、输入框和模型位于右侧，不用开发环境CSS替代包字节。

`conversation-segments`在同一帧建立新的展开阅读锚点并对兄弟滚动条发送End，经过两帧后检查跳转不会被350ms补偿窗口抵消；修复前可复现scrollTop回到0，修复后必须保持底部。滚动条指针、滚轮和已支持的键盘导航均显式解除锚点，普通阅读展开保持原保护。最后一次产品输入包含此修正，完整76组采用两个隔离宿主并行覆盖，不能沿用修正前的部分通过结果充当最终门禁。

## 原版预算对照与运行计数（0.6.11）

`cargo test -p codex-workbench --test run_budgets -- --test-threads=1`以真实宿主/官方app-server和本地假模型验证：66次重复工具调用、67次模型请求可完成；前序650轮/停滞标志不会进入新运行或恢复；用量重新计费、未知副作用保留、旧检查通过标记重验、明确Token/时间上限仍暂停。`embedded`沿用子智能体并发共享预算、取消、供应商限流和上下文溢出覆盖。默认0时长合同影响审批、Node/JS及hooks，因此本轮同时运行Workbench默认、Web状态/相关UI和Desktop/实际包门禁，不能只用版本构建代替。

可用`WORKBENCH_BUDGET_TEST_BIN=/绝对路径/codex-workbench`把同一run_budgets回归指向实际包内二进制。Node原生持久化ignored用例另将运行起点设为一小时前、总时限为0，验证保留单元超时且不再受旧1800秒总时限影响。

`run_budgets` 的文件交付回归通过普通工具调用写入和读回文件，分别覆盖总结前 Token 耗尽、必需检查失败、文件变更和人工验收。用返回的终态和实际文件版本共同断言结果。
Web状态默认增加`stream-budget.test.cjs`，以实际提交函数和合成fetch验证历史1800秒不会进入新消息，而当前明确选择的Token预算保留。

`node workbench/analysis/budget-parity-20261102/probe-original.cjs`仅调用固定原版CLI、临时HOME/CODEX_HOME和本地假Responses服务，要求67次请求、66次相同动态工具调用后完成；不连接用户账号或真实模型。REA静态成员、原版身份、记录限制及实际通过范围见[对照报告](../analysis/budget-parity-20261102/report.md)。

## 组件回放差异与交互补齐（0.6.9）

状态测试增至86项，新增11种折叠参数组合及继续工作覆盖；Web默认地图增加`conversation-replay`至75组。
定向为web目录 `SHELL=/bin/sh node tests/run.cjs conversation-replay conversation-fidelity conversation-segments run-details run-failure-details file-delivery markdown mermaid`。
新组用临时假API流验证真实App的鼠标/键盘展开阅读位置、跟随底部竞争、上方布局变化补偿、滚轮中断、350ms截止、空final/正文/继续阶段。
`conversation-fidelity`增加70%窄屏、边角/安全换行、用户操作4px间距、窄用时点击区、前三文件/更多/逐文件差异与二进制未知计数；`file-delivery`继续真实宿主打开/下载/持久化，适配单文件显式展开。
失败/取消流程校验展开且没有提前折叠控件，保留原错误/诊断/输出与重载恢复断言；运行中不得通过程序式details toggle污染手动偏好。

隔离精确函数回放和REA PNG比较脚本在 `analysis/conversation-replay-alignment-20261031/`，仅用自有页面和合成输入；报告区分统一容器下气泡像素一致、设计系统替代依赖与原版完整动画/滚动未知。旧实验不覆盖本次产品变更。
App展示/跟随逻辑改变要求统一生产构建、完整Web、Desktop默认及同一签名包定向验收；本轮不改Rust运行协议/权限，不重复Rust全套/Clippy，仍做格式/上游边界和来源/受测字节核验。实际结果及安装记录见[本轮报告](../analysis/conversation-replay-alignment-20261031/report.md)。

## 问答视觉与状态复验（0.6.8）

Web默认地图新增`conversation-fidelity`至74组，状态测试仍84项。定向为Web目录
`SHELL=/bin/sh node tests/run.cjs conversation-fidelity conversation-segments run-details run-failure-details thread-actions attachments markdown mermaid`。
新增组使用合成资料和事件，验证靠右气泡、图标无障碍名称、悬停/聚焦操作、复制成功/失败/迟到结果、
编辑/重试原入口、组内224px滚动、命令两层展开、final首delta折叠、手动展开、浅色明细、减少动画与窄屏运行按钮不竖排。
`CONVERSATION_FIDELITY_SCREENSHOT_DIR=/absolute/path`输出完成/运行/明细/手动展开/浅色/窄屏截图。
仅在独立夹具需要被动REA观测时，设置`CONVERSATION_REA_CDP_PORT`和`CONVERSATION_REA_GATE_DIR`；
浏览器使用自有临时profile与loopback端口，在running截图点写ready.json并最多等40秒continue文件。
这不是用户浏览器连接，也不是默认测试的REA依赖；父流程须完成捕获并释放门闩，未释放会失败并清理。

App/Composer展示层改变要求完整Web、Desktop默认及同一签名包验收；Rust只变发行版本，
不重复Rust全套/Clippy，仍执行统一生产构建、格式/上游边界及包来源核验。原版实时窗口被宿主明确拒绝，
不得换工具绕过；本轮仅原版静态资源/既有用户截图和NEXUS自有夹具动态证据，不据此宣称100%复刻。
精确来源、实际通过/失败与安装范围见[实施报告](../analysis/conversation-fidelity-20261031/report.md)。

## 聊天过程折叠与工具活动（0.6.7）

`npm run test:state`加入`conversation-presentation.test.cjs`，共84项：验证重放去重、final独立、
commentary中断不冒充答案、继续任务后旧final回归过程、答复后核验说明不造成双份final、PTC/集成摘要与原始参数不外露。
Web默认地图仍73组；定向使用`SHELL=/bin/sh node tests/run.cjs conversation-segments run-details run-failure-details file-delivery markdown mermaid`。
前3组分别验证活动组及原始命令两层展开、final首个delta自动折叠、手动选择跨live/history及重载默认、
流式DOM身份/滚动/窄屏、耗时/逐轮隔离/旧记录，以及有无终态trace的失败、取消、无终态连接中断。
`run-details`验证诊断用量兼容新旧字段、真实零值、缺失值与估算标记；`control-tools`通过真实宿主和本地假模型验证运行中及刷新后的用量显示。
`plugin-lifecycle`只在原有用时入口后增加“运行诊断”展开，保留Hook验收和无重放断言。
后台HookJobs、提问/审批/表单保持折叠区外，原异步Hook与交互测试不放宽。
`ACTIVITY_SCREENSHOT_PATH`及`COMPLETED_SCREENSHOT_PATH`可保存合成运行区/完成区截图。

App展示层改变要求完整Web、Desktop默认及同一签名包验收；不改Rust运行协议/权限，
不重复Rust全套，生产构建和构建清单校验仍运行。模型只用假服务，保留真实供应商未知边界。
REA原版静态证据、实际门禁和安装记录见[实施报告](../analysis/conversation-interaction-20261031/report.md)。

实际安装暴露启动时文件open阻塞，追加原目录确认入口：Desktop单位用例验证取消、用途白名单、
其他目录拒绝、等价别名及数据不改写；main在真实startup页通过原生选择器受控返回测试取消、
错误目录和正确目录后的实际后端重启/目录绑定保留。Desktop默认单位增至37项；仅复用既有
`pickDirectory`，新增可选`data`用途，不接受renderer提供的数据目录替换值。该修正不改React正文，
重新构建后按Web产物摘要核对既有73组覆盖，另重复Desktop及新签名包验收。

## 聊天文件交付（0.6.6）

`cargo test --locked -p codex-workbench --test deliveries`使用临时目录和真实命令，覆盖
命令创建PPT路径、非Git/附加目录、删除文件排除、保存差异、主机重开后的记录、目录
身份/授权撤销、符号链接与协议拒绝、下载版本校验、部分基线不把旧文件推断成新增。
`npm run test:state`新增`file-reference.test.cjs`，验证中文/空格/行列/URI解析与危险协议。
默认Web地图加入`file-delivery`；可用`SHELL=/bin/sh node tests/run.cjs file-delivery markdown mermaid`
定向验证：真实Rust/假模型通过命令生成最小PPT，正文只写文件名仍有卡片，实际点击
预览、下载原始字节、刷新重开、旧消息回退入口、源代码行号、外链和删除后拒绝。
同一用例验证旧回复里的裸文件名和 Markdown 链接在附加 `output` 目录前拒绝，登记后打开真实 PPT 预览。
`deliveries` 覆盖只查授权目录顶层、同名拒绝、指定完整路径、符号链接拒绝和移除目录后拒绝。
原版 Codex 26.1103.60933 的 Markdown 本地链接、工作目录传递与侧栏打开逻辑对照 REA
`ev_e8c38f086b3c25e69fdebeaa2d47d4b105d96af506c9637fce3b8710d3c91450`，该证据为安装包静态分析。
`FILE_DELIVERY_SCREENSHOT_PATH=/absolute/path.png`保存合成项目截图；不使用用户文件。

`--test workflows`的NDJSON测试读取器按完整行解码，新增每个字节断点下的中文事件回归，
拒绝非法UTF-8完整行及截断尾部；远程大文件/多目录迁移用例继续保留原语义断言。

本轮涉及运行终态、历史投影与App，要求完整Workbench、全Web、Desktop默认、all-target
Clippy、no-default lib、格式及上游精确边界；Rust/Web/Desktop串行执行，固定受测bin/dist。
新增diffy复用仓库既有锁定版本，不以构建成功代替点击验证。安装/回滚和门禁实际结果
记录在[实施记录](../analysis/file-delivery-20261031/implementation/report.md)，原版对照保留在
[REA报告](../analysis/file-delivery-20261031/report.md)，不把原版静态分析称为运行验证。

## 0.6.5权限闭环（2026-10-31）

Rust新增`--test permissions`9项真实执行验证：完全访问/工作区本地自动执行、目录只读/读写进入文件与OS命令、子智能体/PTC继承、本轮到期/本聊天跨轮次/其他聊天隔离、拒绝/取消/撤销/重启、目录替换/审核期间项目变化、显式单命令升级的拒绝与不继承、依赖权限的后台进程撤销，以及本机HTTP服务的实际网络拒绝/允许/再拒绝。`--test contracts`保留拒绝权限后的零文件效果、原生/PTC显式升级拒绝、版本/恢复与进程未知效果；`--test embedded`在真实子命令启动后取消，不再依赖已移除的完全访问审批卡。产物工具保持版本/附件作用域正反向验证，改为工作区内自动修改。

`plugin_apps_hooks`覆盖实际目录申请的Hook拒绝、用户拒绝和共同允许；`control_tools`、`schedules`及Web定时任务的审批用例改为显式命令升级，继续验证拒绝零副作用。真实JS/Node代理回归验证普通文件修改自动执行、过期版本拒绝和取消后不重放。独立安装JS宿主更新后核对Developer ID、Team、严格签名和SHA：`cbbedc8b9792f4d4dbbc62132194b6aec7b42f91832ac77610f3f880d50c6321`；仍每次按固定身份验证，不复制入包。

Web默认72组增加`permissions`真实Rust/官方内核/假模型测试：完全访问及工作区命令无审批、授权卡读写范围、待审批刷新、本轮到期、本聊天复用、撤销入口和拒绝。可用`PERMISSIONS_SCREENSHOT_DIR=/absolute/path`保存临时合成资料截图；所有文件、权限与模型请求均隔离。原`plugin-lifecycle`删除一项普通工作区命令已不再需要的点击，保留Hook审批、修订/验收、PID回收与无重放断言。纯状态76项不变。

终端外观fixture使用固定`SHELL=/bin/sh`启动Web/桌面回归，避免用户交互shell的提示符重置测试OSC标题；原ANSI、等宽、标题保持、resize和窄屏断言均保留。首次继承本机zsh的超时及同一产物sh定向结果均保留，不能宣称修复了用户shell的启动行为。

权限合同改变要求完整Workbench默认、生产特性权限定向测试、全Web、Desktop默认、all-target Clippy、no-default lib、格式、上游精确边界及安装路径最小PATH验收；Rust/Web/Desktop运行门禁串行，最终包核对同一来源及受测Web/kernel字节。实际完成和安装状态由[进度](../analysis/permission-semantics-20261031/implementation/progress.json)及后续实施记录维护，不把定向通过写成全部完成。

本轮已完成：Rust403/9默认忽略、生产特性权限9、独立JS/Node/定时任务14、状态76、全Web72完整单次、Desktop36单元/5探针/main、签名包最小PATH及包内权限流程均通过；未改动Office/TeX真实依赖不重复，OAuth辅助子进程由默认父例执行。原路径已安装0.6.5，实际安装路径最小PATH/权限回归及正常资料窗口/重启均通过；原模型配置与消息74/聊天10/运行37保留。该结果只对应已审阅固定发行来源，不覆盖验收后出现的较新工作树修改。详细来源及首次失败见[实施报告](../analysis/permission-semantics-20261031/implementation/report.md)。

## 0.6.4权限语义诊断（2026-10-31）

`node workbench/analysis/permission-semantics-20261031/probe-installed.cjs`从仓库根运行，读取实际安装版并核对生产来源身份，在临时HOME/data/workspace及本地假模型中复现三项已知差异：完全访问命令仍审批、工作区内命令仍审批、批准越界命令后沙箱继续拒绝。输出[观测记录](../analysis/permission-semantics-20261031/installed-probe.json)，不修改现有资料或调用真实模型。此脚本断言0.6.4的缺陷现状，仅为诊断证据，不加入默认回归；修复时应改用对齐后语义的正反向回归，不能为维持该诊断通过而保留缺陷。原版仅静态核对，没有原版运行验证。本轮无产品改动，不重复Rust/Web/Desktop全集。

## 0.6.4 文件面板（2026-10-30）

默认Web增加`file-panel`至71组，纯状态增加3项文件层级/状态/祖先路径测试至76。`file-panel`以临时真实Git/Rust文件验证右侧树与分组/颜色、空态、同层标签、预览/固定/拖序、跨文件及产物的撤销与当前保存回调、显隐保留编辑器、拖宽、全根模糊筛选、内容搜索与定位、新建实际保存、已删除文件差异、迟到读取隔离与430px布局。`FILE_PANEL_SCREENSHOT_DIR=/absolute/path`保存合成项目的空页/窄屏预览。新建/外部编辑器/面板布局等测试共用`fileAction`、`paneAction`，保留原业务与草稿关闭保护断言。

Rust`--test developer_panels`15项增加有界路径/内容搜索、掩码/大小写/全字/非法正则、保护路径、结果限制、授权附加目录、工作树隔离与不写源文件证据。新增读取合同与App/Shell共享标签改变，本轮需要完整Workbench默认、全Web、Desktop及安装路径验收，不复用0.6.3通过状态。当前结果见[本轮报告](../analysis/file-panel-20261030/report.md)，准确范围和失败修复保留在其中。

## 0.6.3 终端显示（2026-10-30）

Web默认地图新增`terminal-appearance`至70组。该组以真实临时PTY验证ANSI/中英文输出、默认W/i等宽且无异常字距、真实OSC标题及隐藏恢复、相邻新建按钮、最大化/恢复而不更换PTY、字体/主题变化的实际resize请求和430px布局。`TERMINAL_SCREENSHOT_DIR=/absolute/path`可保存无私人数据的终端预览及字体测量值；`shell-lifecycle`继续验证PID/输入/停靠/会话隔离。Desktop main增加实际Electron字体测量和最大化后的PTY身份断言，安装路径以`DESKTOP_EXECUTABLE`及`DESKTOP_TEST_MINIMAL_PATH=1`复验。沿用全Web地图和Desktop默认门禁；本轮没有Rust运行时或协议变更，Rust全套和上游回归不作为本轮必跑项。实际通过范围、安装身份及未测条件见[终端报告](../analysis/terminal-appearance-20261030/report.md)。

## 0.6.2 标题栏与上下文（2026-10-30）

0.6.10定向检查：`npm run test:state`、`node tests/run.cjs header-context ui-unification plugin-apps-hooks`（web目录），`cargo test -p codex-workbench --test contracts mcp_`（codex-rs目录，沿用app-server特性）、`node --test workbench/desktop/tests/package-retention.test.cjs workbench/desktop/tests/unit.test.cjs`。header-context增加300px浮层、统计口径、单来源“查看全部”、来源工具详情及浅色截图；contracts用真实本地MCP检查成功来源回执和未知结果无回执；retention使用临时目录验证只清理已完成旧包、不跟随链接、最新ZIP缺失时保持旧包。打包后另以临时资料启动实际Electron包；锁屏时原生鼠标验收须标为未验证。

Web默认增加首组`header-context`至69组，结束时清理其临时Git元数据和文件。纯状态增加4项至73，覆盖子智能体真实终态、持久事件与新turn、结构化来源、空聊天。`header-context`使用真实Rust/Git/附件快照验证三个鼠标目标、菜单、评审、添加来源、预览、展开、Escape/焦点及窄屏；子智能体与插件事件为明确的UI合同fixture。终端迁入更多，共用`toggleTerminal`，保留PTY和焦点生命周期断言。Rust `developer_panels`14项包括新增的净行数、未提交仓库index、保护路径与只读验证。

原生按钮此前AX触发有效，OS鼠标点击无响应。Web/Playwright不等于原生标题栏命中，本轮还需在实际安装版以原生坐标分别点击三个按钮，核对可见结果。App和只读合同改变，运行完整Workbench、全Web、Desktop及原安装路径验收。实际命令、来源、失败修复见[报告](../analysis/header-interactions-20261030/report.md)，不复用0.6.1通过状态。

本轮结果：Rust392通过/9默认忽略，状态73通过；Web69按46＋23分段，最后仅卡片CSS间距变化后复验23余组及3项额外检查。默认命令未单次退出0，保留旧选择器的失败。最终Desktop36单元/5独立探针/main及实际安装路径最小PATH通过，正常资料窗口及三个CUA系统坐标点击通过。精确来源、日志和边界以本轮报告为准。

## 0.6.1 语音交互纠偏（2026-10-30）

Web默认地图增加`dictation`至68组；`npm run test:state`统一69项纯状态测试（含静音及租约/Hub旧回调竞争）。`tests/dictation.cjs`用真实Rust、合成麦克风和fake STT，覆盖不创建聊天、草稿/附件保留、取消、完成/显式发送、Escape、任务运行中输入和迟到回调。Rust`--test dictation --test media --test voice_targets`验证专用线程为空/忙碌转写、指纹/普通媒体门禁、回执/取消和租约用途隔离。原语音浏览器和Desktop租约探针沿新入口保留全部业务断言，Realtime浏览器还核对真实track.enabled/Audio.muted且不重连；共享语音助手断言popover四边留在viewport内，覆盖反复静音/重开及1440×1000、430×620尺寸。

`tests/media.cjs`保留真实Rust/本地供应商的媒体断言，并在同组内追加真实MediaPanel组件、合成录音器/设备与HTTP租约fixture：disabled/隐藏/折叠/切换聊天/卸载须在迟到onstop前释放track及租约；旧onerror或getUserMedia拒绝不得清理新录音；正常停止保留可播放、待明确调用的转写音频。定向命令为web目录`WORKBENCH_BIN=/immutable/bin node tests/run.cjs media`，不增加默认地图组数，不访问物理麦克风。

本轮Rust391通过/9默认忽略，纯状态69通过，完整Web68单次通过；最后仅popover定位改动后5组聚焦通过，完整地图与最终定位来源分开记录。最终Desktop36单元/5独立探针/main及打包应用最小PATH验收通过，用户手动解锁后原安装路径最小PATH/现有资料窗口验收通过，0.6.0完整回滚保留。后端有合同变更，本轮运行Workbench默认全套，不套用0.6纯UI免重跑理由；实际结果/来源/失败修复与外部条件见[语音报告](../analysis/voice-interactions-20261030/report.md)。

## 0.6.0 UI交互（2026-10-30）

当前Web默认地图为67组，新增`ui-unification`，入口迁移共用`web/tests/ui-navigation.cjs`，保留各流程真实API、授权、持久化和恢复断言。`ui-unification`使用隔离目录/真实Rust宿主/fake模型，覆盖安静空白页、菜单键盘及焦点、聊天工具表单和输入草稿、设置分类/返回、真实模型请求、CodeMirror节点及保存、窄屏布局。`voice-flow`补充设置页面的持续语音状态/停止入口。

App/Composer/Shell变更需全Web地图；Desktop默认命令继续含36单元、5个独立Electron探针与main，原生外部编辑器及browser/desktop入口随新菜单验收。分类设置保留可信路由，host_contracts覆盖深链。只用临时profile/data/workspace和合成设备/供应商。本轮实际通过：统一构建、前端状态62、宿主边界14、Web67组按35＋32分段、Desktop36单元＋5独立原生探针＋main，以及实际安装版最小PATH验收。默认Web首次因旧权限菜单选择器失败，不记为单次全量通过。纯UI和版本变更未重跑0.5的Rust全套；未用真实供应商、SSH目标或物理设备。实际本轮结果、失败修复与最终来源身份见[UI报告](../analysis/ui-interactions-20261030/report.md)，以下0.5结果为历史证据。

## 0.5.0 本地缺口（2026-10-30，历史）

当前计划见[local-gaps-20261030](plans/local-gaps-20261030.md)，受支持合同见[app-parity.md](app-parity.md)。以下是本轮新增/扩展测试地图，实际结果与统一来源身份记录在[本轮报告](../analysis/local-gaps-20261030/report.md)，不沿用旧0.4日志宣称通过。当前默认Web为66组，完整名称和文件摘要见[web-map.json](../analysis/local-gaps-20261030/web-map.json)；Desktop默认命令含36单元、5个独立Electron探针及main生命周期。

最终结果：Workbench386通过/9默认忽略，8项真实JS/Node/TeX/Office依赖另行通过；Web66组同一最终内核/前端按52＋14分段完成，完整入口的fixture失败及全部早期失败均保留，不记为单次默认命令退出0。Desktop默认36单元+5独立探针+main退出0；打包及实际安装0.5.0以最小PATH、临时profile/data/workspace再验收通过。Swift3、上游307、Browser7、Web纯单元62、打包脚本3、Clippy/no-default/格式/精确边界等范围及当前身份见报告；真实供应商、物理权限/设备、SSH目标与第一方服务不计为已验收。

| 范围 | 定向入口 |
| --- | --- |
| PPT嵌套组合与真实坐标 | Rust `--test artifact_objects --test artifact_model_tools`；Web `artifact-groups artifact-objects artifact-shared-session` |
| 富产物私有草稿CAS/关闭落盘/旧目录恢复 | Rust `--test artifact_drafts`；Web `artifact-drafts artifact-viewer`；web目录 `node --test tests/artifact-drafts.test.cjs` |
| 跨项目语音与目录审核 | Rust `--test voice_targets --test media --test host_contracts`；Web `voice-realtime-browser voice-flow`；web目录 `node --test tests/voice-session.cjs tests/voice-realtime.cjs tests/voice-tasks.cjs` |
| 原生/SSH外部编辑器 | Rust `--test external_editor`；desktop目录 `node --test tests/external-editors.test.cjs tests/unit.test.cjs`，`node tests/editors-electron.cjs`（真实窄桥、配置CAS/启动代次、Scope/行列和大文件，独立临时程序，不启动用户编辑器） |
| OAuth回调 | Rust `--test oauth_relay --test remote_oauth_relay`、`--lib oauth_callback`、`--test workflows oauth_uses_official_pkce_isolated_storage_explicit_login_and_clear` |
| 多目录/大仓库迁移与远程拓扑 | Rust `--lib remote_hosts`、`--test workflows stream_handoff`；Web `remote-handoff-stream remote-hosts session-workflows`；desktop remote-windows单元；实际用例名以最终地图登记 |
| 远程Cookie/Referer浏览器隔离 | Web `remote-hosts`以真实Chrome/Rust和两个独立loopback服务验证；按精确导航路径读取请求，首跳policy及导航无Referer均须通过，受控目标同源子资源不能混为私有来源泄露；Host/port/Origin/换代及Cookie断言保留 |
| 完成任务的已移除目录 | Rust `--test project_environments`包含实际环境任务结束、旧目录删除后仍能审核无关项目；Web默认顺序中的`project-environments`→`voice-realtime-browser`保留跨用例连续宿主状态，不以重置后台任务绕过 |
| 本地记忆与官方writer | Rust `--test local_memory --test local_memory_learning`；Web `local-memory`；writer源码未改时沿用精确上游门禁，不把REA静态字符串算运行证据 |
| 独立本地计算机历史 | Rust `--lib computer_history`及`--test local_memory_learning`真实native输入污染负例；Web `computer-history-ui`为mock控制契约，`computer-history-host`自建真实Rust+合成driver+Chromium，`history-fork-isolation`为真实API/fake-provider复制分叉及普通续聊的generation-disabled回归；repo根Swift `node workbench/computer-use/tests/helper.test.cjs`含pure fake AX/privacy/protocol检验及既有无捕获清单/权限位用例，不运行真实collector/TCC |

Rust前缀为codex-rs目录 `cargo test --locked -p codex-workbench -j2`，使用固定工具链和profile0；Web为web目录 `WORKBENCH_BIN=/immutable/bin node tests/run.cjs`。共享持久/授权/迁移/原生桥改变需完整Workbench、默认Web地图、Desktop、all-target Clippy、no-default lib、格式和上游精确门禁。真实依赖的默认ignored JS/Node/Office/TeX单独执行；Rust/Web/Desktop串行运行，固定测试引用的bin/dist。供应商、物理权限、真实SSH/双机回调、第一方账号及正式签名条件独立列出。

## 0.4.0 剩余对齐验证（2026-10-29，历史）

本轮完整结果/失败修复/包身份见[历史报告](../analysis/app-parity-remaining-20261029/report.md)。以下是0.4.0测试地图与当时结果，不能替代顶部当前门禁；后文0.3数字同样为历史。

最终记录：Workbench342通过/0失败/9默认忽略，最终目录约束清理后host契约14项另过；真实JS2/Node4/TeX1及Office1分别执行通过。Web60按22＋7＋1＋30完成，默认整入口未一次退出0；旧预期/选择器和真实ResizeObserver拖拽坐标竞争仅修测试后续跑，分段bin/dist已核对字节相同。Desktop25单元、3个独立Electron探针及main生命周期通过；实际安装0.4.0以最小PATH、独立临时数据再次通过。另有上游10命令307通过/1辅助忽略、状态/语音/打包48项、浏览器7项、Swift2项以及Clippy/no-default/格式/launcher/精确补丁门禁通过。没有用未运行的真实供应商/SSH/物理设备或整个上游workspace全套替代这些具体结果。

| 变更范围 | 定向入口 |
| --- | --- |
| 多目录/环境/无项目/重叠scope | Rust `--test project_environments --test host_contracts`；Web `project-environments local-completion` |
| Office结构/模型附件/共享对象/HTML输出 | Rust `--test artifact_objects --test artifact_model_tools --test artifact_sessions --test artifact_rich --test artifacts`；Web `artifact-objects artifact-shared-session artifact-viewer artifact-rich-viewer`；真实Office ignored仍须单独执行 |
| 多模型/审查caps、双MCP审批/共享预算 | `--lib config`与`--test embedded`（含native子代理及review变体和双服务实际调用） |
| 预测/来源更新/Git对象/npm范围/MCP设备 | `--lib`；Web `local-completion plugin-sources integrations mcp-network mcp-devices` |
| GA Realtime/租约/任务审阅/背景聊天提交 | Rust `--test media`；Web `voice-flow voice-realtime-browser`；`node --test tests/voice-session.cjs tests/voice-realtime.cjs tests/voice-tasks.cjs` |
| SSH包部署/传输与同ID恢复 | Rust `--lib remote_hosts::bootstrap::`、`--lib remote_hosts`与`--test workflows`；Web `remote-hosts remote-bootstrap remote-install session-workflows`（含真实Chrome跨loopback服务Cookie隔离负例）；repo根`node --test workbench/scripts/remote-package.test.cjs` |
| 原生窗口/快捷键/设备/伴侣/语音独占 | desktop `npm test` 含窄桥单元、真实MCP设备/伴侣/voice-lease独立Electron与main生命周期；合成设备不算物理TCC验收 |

默认Web当前60组，完整列表[web-map.json](../analysis/app-parity-remaining-20261029/web-map.json)；固定同一bin/dist执行，测试期间不重建该路径。上述Rust参数前缀是codex-rs目录的`cargo test --locked -p codex-workbench`，Web是workbench/web目录的`node tests/run.cjs`。不得在repo根直接cargo使用不同默认工具链；所有Rust门禁使用仓库固定工具链。

共享授权/持久层变化执行完整Workbench、all-target Clippy、no-default lib、格式/精确上游门禁、Web60与Desktop；默认忽略的JS/Node/TeX/Office分别真实执行。正式供应商/SSH机器/物理设备/第一方云与签名条件单列，不以fake fixture证明现场效果。

## 0.3.0 App 对齐批次（历史）

当前支持范围以 [app-parity.md](app-parity.md) 为准，以下用例登记在Workbench/Web
验证入口；本批已完成全部54组的分段执行（32+21+1），首次整入口并未成功，修复仅涉及fixture准备步骤。真实外部账号、付费模型/媒体、用户浏览器、物理麦克风、真实SSH、Developer ID/
公证和更新feed不由本地fixture证明；本批实际结果与失败保存在
[实施报告](../analysis/app-parity-20261029/report.md)。

| 变更范围 | 定向检查 |
| --- | --- |
| 快照、暂存/未暂存handoff、Git回执与仓库范围 | `cargo test --locked -p codex-workbench --test worktree_snapshots --test workflows --test git_delivery --test developer_panels`；Web `session-workflows` |
| 正文搜索、手动组织、消息动作、模型与终端 | `--lib --test navigation_alignment --test host_contracts`；Web `ux-alignment shell-lifecycle shell-regions model-capabilities navigation developer-panels`；shell-state单元 |
| 富产物、附件/选区、冲突、草稿与PDF离线资源 | `--test artifacts --test attachments --test attachments_e2e --test artifact_rich --test artifact_latex`；Web `artifacts artifact-viewer artifact-rich-viewer artifact-shared-session pdf-assets attachments` |
| 包资源/信任、MCP网络、来源与未知安装恢复 | `--lib plugin_sources`、`--lib native_recovery`、`--test plugin_packages --test plugin_apps_hooks --test skills`；Web `plugin-packages plugin-sources native-plugin-recovery mcp-network plugin-apps-hooks` |
| 浏览器profile/download/iframe/接管/CDP | browser目录 `npm test`；Rust `--test browser --test browser_media_e2e --test host_contracts`；Web `browser-panel browser-media computer-panel` |
| 媒体、持续分段语音与imagegen | Rust `--test media`、`--lib voice_reference`；Web `media voice-flow imagegen-tool`；`node --test tests/voice-session.cjs`（合成音频/假服务，禁止物理麦克风） |
| 公开图片来源与附件 | `--lib image_search`；Web `image-search`（合成Commons传输、实际Rust附件/UI，不证明公网索引可用性） |
| 类型化模型产物读/审批编辑/恢复 | `--test artifact_model_tools`3项实际通过（真实dispatch审批、版本编辑/恢复、Unicode分页与大结果身份）；不以解析器或UI假API通过替代dispatch证据 |
| GitHub/GitLab绑定head的PR/CI/发布 | Rust `--lib forge`；Web `forge-platform`（独立假平台，非真实账号写入） |
| 整站远程身份/静态/API/SSE/秘密与SSH回收 | Rust `--lib remote_hosts`、`--test navigation_alignment`；Web `remote-hosts remote-bootstrap`；Desktop remote-windows单元 |
| 结构化业务状态去重/继续/完成停止 | Rust 分别 `--lib monitor_state` 和 `--test schedules`；Web `schedules` |
| 桌面桥、通知/更新、草稿和安装身份 | desktop目录 `npm test`；完整真实Electron测试保留固定API私有token、无Node桥、精确显示帧附件与退出PID回收断言 |

除browser与desktop目录的命令外，Rust在codex-rs，Web在workbench/web执行。上表Rust
省略的参数前缀均为 `cargo test --locked -p codex-workbench`；混合测试过滤词会作用于
所有选择的target，需验证多个独立范围时分别执行，避免误以为0项就是通过。

0.3时完整Web默认54组，包含PDF/MCP/远程bootstrap独立fixture及本批已存在的
`shell-regions model-capabilities native-plugin-recovery voice-flow artifact-rich-viewer plugin-sources image-search`。
`artifact-shared-session`已完整落盘并登记，使用独立临时Rust host与双浏览器页，需Node22+的node:sqlite；真实双页fixture已在统一构建的Web分段验收中通过。使用固定构建副本
`SHELL=/bin/sh WORKBENCH_BIN=/absolute/codex-workbench node tests/run.cjs`，不在测试
引用同一个target二进制期间重建。先准备产物、串行Rust/Web/Electron，保持原有截止
和断言。共享运行、授权、收束或持久层变化必须跑完整Workbench包、Web、Desktop、
all-target Clippy、格式、no-default lib与check-upstream，不以定向通过代替全局结果。

0.3默认`app-server,js-runtime`只编译官方JS协议客户端，不需要V8。实际运行需要受信任、
签名与SHA固定的独立安装helper；打包不复制该专有制品。`WORKBENCH_JS_RUNTIME=0`
可关闭；`WORKBENCH_JS_BUNDLED_HOST=1`另行选择自建`bundled-js-host`。本机仅后者
仍受固定sandbox制品缺失/完整Xcode依赖阻塞，不能再把它写成默认客户端未运行。

本机真实helper验证入口：`cargo test --locked -p codex-workbench --features js-runtime
--test jsexec -- --include-ignored --test-threads=1`；需要明确可信的实际安装依赖。
协议窄补丁：`cargo test --locked -p codex-code-mode-protocol --lib host:: -- --test-threads=2`。
`verify.sh`默认检查code-mode-protocol格式与host::协议用例；显式
`WORKBENCH_VERIFY_JS_HOST=1 workbench/scripts/verify.sh`才启用需要真实可信helper的
`jsexec --include-ignored`门禁，不能以未启用开关时未运行的依赖用例计通过。
实际已通过3项runtime及15项协议，涵盖真实委托/审批/隔离/取消/超时与严格未知字段；
仅放行可选u64结果计时字段，精确边界为`code-mode-v1-buffered-timing.patch`及
`check-upstream.sh`。首次启动1s截止未放宽，修正未发布连接超时不应永久误判协议不兼容。
有限数组实验表明实际helper没有落实请求的16MB堆上限；不声称heap/OS内存硬限制，
不运行无界分配/OOM测试，也不以wall终止证明内存隔离。

### 0.3实际验收结果

- 完整默认Workbench：`cargo test --locked -p codex-workbench --no-fail-fast -j2 -- --test-threads=4`，310通过/0失败/9 ignored。8项依赖用例已另行执行；OAuth的ignored子进程入口由父用例真实执行。普通lib为67通过/1 Office依赖ignore。
- 独立原生依赖：同一当前默认编译执行`--test jsexec --test node_repl --test artifact_latex -- --ignored --test-threads=1`，JS2+Node4+TeX1共7通过；再以官方SHA核验DMG与临时DOCX/PPTX样本执行`--lib artifacts::office_render::tests -- --ignored --test-threads=1`，真实Office1通过。Office其它2项和JS信任1项在默认全集已通过。Tectonic用`WORKBENCH_TEST_TECTONIC_ROOT`；Office用`WORKBENCH_TEST_LIBREOFFICE_DMG`与`WORKBENCH_TEST_OFFICE_FIXTURES`显式指定真实资源；不以fake二进制代替。
- 默认code-mode协议客户端不编V8；`codex-code-mode-protocol --lib host::`15项通过。当前原版helper是受签名/SHA固定的独立安装依赖，不复制入包，独立自建V8仍未构建验收。
- Browser完整7项、shell19+voice11+desktop12共42项通过。真实OS目录置换race、Node单文件限制、原生opaque对象、未知效果与根结束清理均有实际证据；未证明进程总内存硬限制。
- 固定0.3 bin/dist覆盖默认54组Web地图：首次整入口前32组通过，conversation-segments阶段前提失败；后21组在同一未改产品输入下全部通过；仅fixture增加真实“返回底部”恢复跟随后，原conversation全部滚动/阅读/历史/窄屏断言通过。没有重跑单一54组命令，分段清单与失败见[web-result-0.3.json](../analysis/app-parity-20261029/web-result-0.3.json)和[诊断](../analysis/app-parity-20261029/conversation-scroll-diagnosis.md)。这是54组逐项通过，不能将首次非零退出改写为全绿。
- 当前成功编译回执、完整资源树、源码摘要、严格签名和实际安装/回退包核对均通过。实际安装路径用最小PATH、临时user-data/data/workspace跑真实Electron生命周期、私有API、原生Node两cell对象/函数42、根结束PID回收、浏览器输入、历史重启和helper回收；原模型/聊天数据未写入测试资料。
- all-target Clippy `-D warnings`、no-default lib编译检查、指定包格式、上游精确补丁+isolated roundtrip、launcher与diff检查通过。Web/browser/desktop三份npm audit为0已知公告，范围不等同全供应链证明。

本次源码改动跨宿主/进程/文档/工具合同，执行上述完整Workbench与真实依赖检查；未重跑整个上游workspace无关测试集，原因是相关上游变更仅code-mode协议窄补丁，已定向验证15项并检查全部既有限定补丁。没有真实付费供应商、原账号云服务、用户Chrome、物理麦克风/桌面和SSH主机验收；依赖/平台边界另见实施报告。

MCP显式关闭的上游窄补丁由 `upstream-patches/mcp-stdio-shutdown.patch` 精确约束，
`check-upstream.sh`只放行两个transport源文件与原process_group_cleanup测试文件。
`verify.sh`新增 `codex-rmcp-client --lib stdio_server_launcher` 与
`--test process_group_cleanup`，再以既有Workbench
`plugin_apps_hooks::async_mcp_stdio_readonly_policy_cancellation_and_timeout_reap_owned_processes`
保留原PID即时回收断言。测试取消/超时/并发关闭时不增加sleep或延长原截止。

Desktop单元涵盖SSH agent socket环境白名单、远程窗口与JS制品身份；以各测试文件实际输出计数，不把旧安装结果延伸到0.3。shell-state单元现19项。旧真实host `shell-split`检查文件与评审/双PTY、稳定CodeMirror/
xterm DOM及PID、未保存文件/评审保留、比例恢复、窄屏与scope隔离；沿用
`shell-lifecycle developer-panels`。xterm6滚动用真实wheel后可见行变化与重挂后同一可见
行断言，不依赖旧版`.xterm-viewport.scrollTop`，不增加原超时或减少输出/进程断言。

```sh
workbench/scripts/verify.sh
```

该脚本检查上游源码边界、格式与 Clippy，运行工作台 Rust 测试，再构建并测试浏览器界面。
工作台/桌面回归将测试进程的 SHELL 固定为 `/bin/sh`，避免开发机个人交互式 shell
启动脚本阻塞 PTY fixture；产品仍采用用户实际 shell，不改变用户配置。
首次在无系统 Chrome 的机器运行需安装 Playwright Chromium：

```sh
cd workbench/web
npm ci
npx playwright install chromium
```

Linux 可用 `npx playwright install --with-deps chromium` 安装所需系统依赖。

自建浏览器服务还需独立安装和构建：

```sh
cd workbench/browser
npm ci
npm run install:browser
npm test
```

浏览器服务与内核浏览器测试默认无窗口，使用真实 Chromium 和本地表单；
若没有已安装的 Playwright Chromium，测试在 macOS 可使用独立的系统 Chrome。
可设置 `WORKBENCH_BROWSER_EXECUTABLE_PATH` 明确选择浏览器。生产运行默认后台，
`WORKBENCH_BROWSER_HEADLESS=0` 用于独立窗口调试。

## 按风险选择

| 风险 | 最小检查 |
| --- | --- |
| 附件快照/范围/草稿/首发/steer/队列/历史预览 | `cargo test --locked -p codex-workbench --test attachments --test attachments_e2e --test interactive --test host_contracts -j 2`；Web构建后 `node tests/run.cjs attachments interactive-tasks`；跨层交付跑完整 `verify.sh` |
| 文件、PTC、MCP、权限和证据 | `cargo test --locked -p codex-workbench --test contracts`；仅 PTC 声明/错误提示回归可加过滤 `ptc_`，覆盖 Unicode 8000/8001 字符与 schema 一致性、顶层语句/节点/调用上限、循环在读文件前拒绝且按报错示例并发读回、`open()` 拒绝并提示通过命令工具运行脚本、错误格式与修正后真实写入、非法参数数量在执行前拒绝、错误不回显超长文档。测试只使用临时工作区，无真实模型调用。 |
| 文件/命令官方执行器、版本/恢复、沙箱、服务生命周期、审批与预算 | `cargo test --locked -p codex-workbench --lib --test contracts --test host_contracts --test skills --test embedded -j 2 -- --test-threads=2` |
| API、插件配置、项目、worktree | `cargo test -p codex-workbench --test host_contracts` |
| Skills 官方发现/解析、项目隔离、启停和 native/PTC 留证 | `cargo test --locked -p codex-workbench --test skills --test contracts --test host_contracts --test embedded --lib -j 2 -- --test-threads=2` |
| 插件/MCP 官方客户端、授权、审批、流式边界和未知副作用 | `cargo test --locked -p codex-workbench --test mcp --test contracts --test host_contracts --test embedded --lib -j 2 -- --test-threads=2` |
| 浏览器服务执行协议、隔离、过期引用、取消/超时 | 在 `workbench/browser` 运行 `npm test` |
| 浏览器工具、审批、嵌入内核操作闭环 | 先构建浏览器服务，再运行 `cargo test -p codex-workbench --test contracts --test browser` |
| 内核适配、模型、流式、审批、沙箱、子任务 | `cargo test -p codex-workbench --test embedded` |
| 官方 Todo/用户提问、兼容 PTC、回答/审批隔离、取消/预算/冷恢复 | `cargo test --locked -p codex-workbench --test control_tools --test contracts --test host_contracts --test embedded --test interactive --test interactive_e2e -j 2 -- --test-threads=2`；Web 构建后 `node tests/run.cjs control-tools interactive-tasks task-budget run-details run-failure-details conversation-segments` |
| 官方本地 memory 配置、隔离、摘要与检索 | `cargo test -p codex-workbench --test local_memory`；接入/网关变更另跑 `--lib --test contracts --test host_contracts --test embedded` |
| 官方 memory 自动抽取/整合、取消、预算和来源 | `cargo test --locked -p codex-workbench --test local_memory_learning`；writer 改动另跑 `RUST_MIN_STACK=33554432 cargo test --locked -p codex-memories-write --lib`，用限定补丁校验上游范围 |
| 界面、真实项目/聊天管理 | `npm run build && npm run test:browser` |
| 记忆设置、slash/草稿绑定、错误/删除、常规偏好 | `node tests/run.cjs local-memory`；涉及 App/Composer/Shell 时完整 Web 回归，settings deep-link 另跑 host_contracts |
| 只改 UI 的某项行为 | `node tests/run.cjs thread-actions` 等指定测试 |
| 失败详情即时展示/旧终态兼容 | `node tests/run.cjs run-details run-failure-details` |
| 对话分段、流式、工具状态、滚动/历史回放 | `node tests/run.cjs conversation-segments run-details run-failure-details`；生命周期适配另跑 embedded |
| 浏览器面板、人工输入、共享页面及 API 互斥 | `npm test`（browser）；`cargo test -p codex-workbench --test browser --test host_contracts`；`node tests/run.cjs browser-panel`（web） |
| 桌面协议、进程生命周期、原生目录桥接 | `npm test`（desktop）；`cargo test -p codex-workbench --test host_contracts --test embedded` |
| 会话协议、绑定、元数据/原生历史、状态权威 | `cargo test --locked -p codex-workbench --test sessions --test control_tools --test embedded --test interactive --test interactive_e2e --test local_memory --test local_memory_learning -j 2`；接口跨层变更跑完整 verify.sh |
| 会话分叉/回退、证据投影、worktree 衔接与故障日志 | `cargo test --locked -p codex-workbench --test workflows --test sessions --test host_contracts --test developer_panels -j 2`；Web 构建后 `node tests/run.cjs session-workflows`；正式跨层验证跑完整 verify.sh |
| app-server 进程、宿主启动接口及发布契约 | 开发副本 `build.sh debug` + 完整 `verify.sh`；`cargo check --locked -p codex-workbench --lib --no-default-features` |
| 原生 hook 事件、宿主委托及关闭边界 | `plugin_apps_hooks native_events`、`codex-hooks --lib`、`codex-core --lib hook_runtime`及子智能体上限定向用例；跨层改动另跑完整Workbench/Web/Electron，详见本文末 |
| 原聊天定时续办、计划编辑/认领/通知/冷恢复 | `cargo test --locked -p codex-workbench --test schedules -j2 -- --test-threads=4`；Web `node tests/run.cjs schedules navigation interactive-tasks`；共享运行/工具契约变化另跑完整Workbench/Web/Electron |
| 上游更新 | 完整 `verify.sh` |

Cargo 命令在 `codex-rs` 执行，npm 命令在 `workbench/web` 执行。受限磁盘或
本地开发可设置 `CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false`。

附件新增 `tests/attachments.rs` 覆盖项目文件变化后的不可变快照、重启、跨项目/聊天/目录
拒绝、损坏字节、软链接与敏感路径、伪图片/不支持格式、大小/数量、原子首发认领及回滚、
图片能力、草稿引用、队列幂等与不继承、分叉可见证据只读权限。`attachments_e2e` 启动真实
产品及独立官方app-server、本机假Chat/native和Responses/PTC服务，验证图片与中文文本的
真实提供商请求、附件独立首发、steer双图片/文本、队列输入和纯文本下一条、刷新历史。
Web `attachments` 复用真实临时宿主/Chromium和本地假模型，验证本机/项目picker、原始快照
预览、刷新恢复、模型拒收保留草稿、steer回放、队列附件替换及最终历史预览。该用例加入
默认Web runner；不证明真实模型视觉质量或PDF/Office解析能力。

只模拟API的UI用例用 `web/tests/draft-fixture.cjs` 提供有scope/revision的composer草稿
GET/PUT，保留提交前flush契约；不能以空 `{}` 代替可用草稿服务。真实宿主用例不使用该模拟。

`tests/control_tools.rs` 使用真实产品二进制/独立官方 app-server与本地假 Chat/Responses：
核对官方工具暴露、旧 native Todo 入口移除、PTC 旧名/纯文本兼容、已答请求留证、
不完整回答可重试、审批与提问端点隔离、拒绝写入后的真实文件状态、未完成 Todo
终态、只读模式、Token 用量，以及取消/到时/进程中断后的等待状态。超长 native
Todo 与重复问题 ID 按宿主边界暂停，不能写入错误状态。Web `control-tools` 使用
真实后端和 Chromium，检查未选答案不能提交、刷新挂接同一请求、自定义回答和
终态刷新后的 Todo/工具证据；运行中有长连接，刷新等待 DOM/卡片就绪，不等待
networkidle。没有用户数据迁移、真实账号/付费模型或安装版更新。

官方提问 handler/root 限制及参数归一化另可运行
`RUST_MIN_STACK=33554432 cargo test --locked -p codex-core --lib request_user_input -j 2 -- --test-threads=2`。

Skills 收敛的 `tests/skills.rs` 使用临时目录和真实官方加载器，验证 CRLF、未加引号
的冒号描述、目录名回退、递归发现、重复根优先级、无效/超大技能错误、外部链接和
父目录/独立 home 隔离，以及真实 API 导入校验、全局/项目覆盖、重启和旧记录兼容。
contracts 验证 native/PTC 同一 dispatch 的技能正文证据、无额外审批、停用和内容修改
后拒绝旧能力；embedded 的技能用例启动真实产品/内核和本地假 Chat，核对目录注入与
两种模式的真实技能正文回送。不以假模型验证实际技能遵循质量，也不替代插件/MCP或
文件/命令执行器后续批次的协议验证。
`node tests/run.cjs integrations` 验证现有管理流程和 `{path,error}` 技能错误展示；该
界面用例模拟 API，真实错误载荷及导入/覆盖另由 Rust API 测试验证。

插件/MCP 收敛使用 `tests/mcp.rs` 的本地 HTTP 服务验证 JSON、多行 SSE、持续未结束
响应、匿名/Token 隔离、重定向拒绝、分页单会话、原策略保留/变更后重新审批、非法
schema/重复名称/循环游标、超大正文、404恢复不重放、取消与任务打断后清理、错误
请求 ID 和并发重新连接授权变化。contracts 验证 native/PTC 拒绝审批不会发出远端
工具请求，既有只读/快照撤销和未知结果阻止重放仍通过同一宿主链路。embedded
新增实际产品/内核的 native/PTC MCP 调用，核对人工审批前远端零调用、工具结果和
事件回放、模型使用量及共享预算。所有凭据均为合成 fixture。

HTTP 流构造接口的上游范围由 `workbench/scripts/check-upstream.sh` 精确核对
`mcp-body-stream.patch`，verify.sh/同步复用该入口；格式检查包含修改的 exec-server。
`cargo test --locked -p codex-exec-server --test http_client http_response_body_stream
-j 2 -- --test-threads=2` 检查既有流式接收、取消、丢弃、断连、顺序和大小规则。
MCP 另有实际30秒工具超时测试，以及握手期间撤销和调用前取消的零副作用验证。
另跑 Workbench all-target Clippy、`npm run build && node tests/run.cjs integrations
plugin-picker`，覆盖既有管理 UI 和插件引用。没有远端账户/OAuth、收费模型、全量
插件市场安装或跨平台协议等价证据。
文件/命令收敛的最终结果和限制见
`../analysis/execution-convergence-20261019/report.md`。contracts 使用真实官方本地文件执行器，覆盖 native/PTC 的
CRLF/Unicode 精确编辑、恢复、删除、递归建目录移动、版本与证据、旧检查失效；
240000 字节边界、非法 UTF-8/目录、读失败不能误当新文件、搜索不授予版本、删除后
重建冲突，以及三种权限模式的敏感路径/链接隔离。命令用例覆盖 native/PTC 拒绝
审批后零进程效果、只读拒绝、真实超时后的进程组清理、执行后信号终止和未知结果阻止重放，后台信号错误保留未知结果与失败证据；macOS
另验 argv 不解释运算符、环境过滤、实际允许/拒绝读取、localhost 服务的输入输出、停止和 scratch
清理。embedded 继续覆盖真实产品/内核的外部路径/.env 沙箱拒读、子任务取消、
事件回放、全局时间/Token 预算，模型服务均为本地 fixture。
`cargo test --locked -p codex-exec-server --lib local_file_system -j 2 --
--test-threads=2` 覆盖被复用的官方本地文件读取及 URI/链接语义。
未更改开发者编辑器、用户 PTY、Web 或 Electron 协议，不以本批检查宣称安装版或
跨平台等价；对应交付和 UI 全集需在相关变更时另验。

没有 app-server feature 的构建仅用于测试产品逻辑；Cargo 的 `required-features`
禁止它生成服务二进制。embedded feature 仅保留为 app-server 的构建兼容别名。
正式启动使用 `workbench/bin/debug/codex-workbench` 的独立副本，启动前检查
`--build-info` 中的 `app_server` 标志。`test-launcher.sh` 验证缺失内核及旧版产物
会在访问数据目录前被拒绝。


## 本地 app-server 进程边界

当前 `tests/embedded.rs` 保留历史文件名，运行实际独立 app-server 子进程，
不再在宿主内创建主/子对话内核。架构改动需运行完整 `verify.sh`；桌面验证前先运行
`workbench/scripts/build.sh debug` 更新开发副本，安装版不受影响。

`control_tools` 另验证子进程 PID/回收、未认证回调零写入、等待回答时子进程被杀后
interaction 中断、命令执行中断后的进程树清理、未知副作用留证与模型请求不重放。
JSONL 客户端单测覆盖完整帧、截断、非法 JSON 与超大帧。原有 embedded、interactive、
记忆及 native 子任务用例继续验证冷恢复、工具目录刷新、权限上限、审批、服务存活、
取消和共享预算。官方 `native_children_and_cold_reloads_inherit_host_tools_without_relaxing_policy`
用例验证新增启动初始化接口在主/子/冷恢复生效且不放宽策略。

上游宿主接口由 `app-server-host-runtime.patch` 和更新后的
`native-agent-host-policy.patch` 精确核验，未安装扩展的普通 app-server 保持原流程。
假模型回归不证明真实提供商质量或跨平台沙箱等价；本轮不更新安装版。
本次完整回归结果及输入/开发产物摘要见
[改造报告](../analysis/app-server-migration-20261020/report.md)。

## 会话收敛回归

`tests/sessions.rs` 启动真实产品及查询子进程和本地假模型，覆盖运行中读取、冷重启
按官方分页读回、运行中独立目录查询不覆盖活跃状态、目录跨页过滤孤立记录（允许空页）、
未绑定旧数据、越界/错误路径及错配合法 ID，
失败前后模型调用计数不增加。核对读取前后 messages/runs/calls/events 完全一致，
查询不能修改验收、预算或审计。独立 pipe 测试验证查询启动钩子拒绝推理及 EOF
后回收进程；control_tools 的命令中断/unknown 用例再读取 native history，确认
未知副作用和运行状态不变、模型不重放。UI 原契约由现有全 Web/桌面回归覆盖。
官方来源筛选用例 custom_sources_are_explicit_and_do_not_widen_default_filters
纳入 verify.sh；精确 patch 校验与格式范围包含 app-server-protocol。来源枚举改动
同时用官方生成器同步 TypeScript、JSON 及 stable/experimental 预计算导出，
`codex-app-server-protocol --lib schema_fixtures_tests` 校验这四种生成结果的一致性。
结果与限制见 [报告](../analysis/session-convergence-20261020/report.md)。

`tests/workflows.rs` 使用真实独立官方 app-server、本地假模型和临时 Git 仓库，验证
完整/带边界分叉、回退后冷恢复的实际模型上下文、原始审计与用量不改写、已完成
请求幂等、旧 completed resume 不执行、隐藏失败运行拒绝恢复、验收/review/预算
继承、新回合的真实审批、worktree 提交基线/往返/清理与所有聊天引用保护。另测
过期预览、未知工具效果、崩溃未完成操作、路径重定向导致的真实分配失败，以及
重启后拒绝重试/推理、终端/草稿/消息队列保护。不存在自动修复未知操作的承诺。

Web `session-workflows` 使用真实后端/Chromium：确认前不能执行，分叉消息保留
原始证据，回退刷新后仍有效，worktree 衔接不带入未提交文件、返回后保留目录，
并检查窄屏布局。额外模拟旧 GET 响应中的空隔离字段，验证按默认 shared 模式
完成真实分叉，不改写旧数据。官方 `codex-worktree` 测试全集纳入 verify.sh，覆盖库的布局、
相对 cwd、所有权、环境/filters、脏源保留、路径别名和删除边界。
本批证据见 [开发工作流报告](../analysis/development-workflow-20261020/report.md)。

## 证据范围

官方本地记忆 P0/P1 使用 `tests/local_memory.rs`：临时 NEXUS home、实际产品二进制与
内嵌官方扩展、本地假 Chat 非流式/流式和 Responses 服务，覆盖 opt-in、聊天 use/版本
绑定、重启恢复、V1/V2 摘要、原工具 list/search/read 与引用、手工事实 native/PTC 保留、
关闭工具/使用/总开关、忽略目录时强行调用也不能读取、非法路径/隐藏项/链接拒绝、文件
不被自动改写、重复历史 call_id 取新结果、坏摘要启动拒绝与配置不落盘、坏详情读取失败。
坏详情 fixture 会触发上游 debug turn task 的 `error_or_panic` 诊断；宿主须快速保存 failed
与工具 outcome，后续聊天仍可运行，不能等到运行预算再假报 paused。

本轮检查命令为 `cargo test --locked -p codex-workbench --lib --test local_memory
--test contracts --test host_contracts --test embedded -j 2 -- --test-threads=2`、工作台
格式检查及 all-targets Clippy `-D warnings`。结果与输入摘要保存在
`../analysis/local-memory-p01-20261015/`。没有真实模型生成/学习质量、原版 GUI 像素对比
或安装版发布验证；P0/P1 未改 UI、Electron/Swift 和官方上游源码，因此不重复完整 Web、
Desktop 或上游测试全集。P2 自动提取/归并的本地闭环证据另存 `../analysis/local-memory-p23-20261015/`；真实提供商兼容性和安装验收仍需独立验证。

Rust 测试使用临时工作区和本地假 Chat/MCP 服务。embedded 测试启动实际产品二进制，
真实链接并运行官方内核，验证原生调用、PTC、Chat/Responses、流式、审批等待、沙箱、
内置多智能体、共享运行预算、客观验收/审查和事件回放；不替换为模拟内核。浏览器 runner 同样启动实际 Rust 产品，并使用独立
数据目录和固定模型。多数 UI 展示测试在浏览器内模拟 API；项目/聊天操作接真实 API。

构建或假模型测试通过不能证明真实模型的推理质量、所有提供商协议或跨平台沙箱兼容。
`tests/browser.rs` 启动实际 Rust 二进制、官方内核、自建 Node 服务和真实 Chromium，
用固定 Chat 模型验证 native/PTC 两条调用链：导航、填写、提交、主动读回结果及事件
回放。取消用例在禁用按钮等待期间中断，确认未知结果保留且之后没有延迟提交。
旧聊天回归将临时 rollout 的工具目录替换为升级前内容，随后恢复同一聊天完成真实
表单操作，并再次以只读权限恢复；检查模型收到的新 PTC 目录包含新增浏览器工具，
权限降级后移除导航与填写。
表单页面包含大量导航及正文，必须经过长页面投影，断言模型直接获得 revision 和
表单 target，无需分页找这些字段。embedded 另验证 Chat/Responses 完整接口地址、
审查复用接口地址、工具执行后模型失败时的终态详情及历史读取。
`browser/tests/service.test.mjs` 验证 Token/Origin 拒绝、HTTP(S) URL 限制、会话
隔离、元素筛选、Enter 提交、搜索及链接新页面跟随、过期 revision、重复调用去重、
排队取消、超时收束和关闭。contracts 验证
只读权限/子智能体设备限制、审批拒绝及未知结果禁止继续可变操作。没有付费/真实模型调用。
`run-failure-details` 在真实前端用旧版/新版失败终态验证：不刷新也能看到之前工具
输出、错误和耗时，刷新后仍可查看。Store 的单元测试覆盖四种终态的事务保存。
未调用收费服务；上游 writer 的限定兼容补丁运行其57项测试，未运行其他上游全量测试。
上游更新若改变核心接口或执行器，应扩大检查到相关官方测试。

`conversation-segments` 用可控 NDJSON 流验证增量文字即时出现、段落 DOM 身份、
工具等待/执行/完成与展开输出、跨轮次保留、重复 seq 和兼容事件去重、子任务
文字隔离、终态/刷新一致、自动跟随及向上阅读不跳动、移动布局。失败详情回归
同时验证旧事件段落去重与终态后不重复显示错误卡片。embedded 的 native Chat
流式/非流式用例验证实际内核的消息 item、commentary/final phase、工具交错顺序
及终态保存；测试不调用真实模型。对话左侧刻度滚动条验证无溢出时隐藏、无原生
滚动条占位、不遮挡正文、拖动/滚轮/Home/End/PageDown 定位，以及移动端缩放后的定位。

`run-details` 验证无新事件时可见的处理耗时仍每秒更新；`conversation-segments` 验证工具执行时计时可见、
最终正文开始后耗时在流式更新、终态和刷新时保持一致，以及大段文字在同一段落内分帧显示。
对照安装版 Codex 26.1103.60933 的 `XSEO` 计时组件和 `nN` 文本队列，REA 证据
`ev_a1daecc76e856d60656af3b819abce4f678673e8aa114d4becbb1aa50e85492e` 为安装包静态分析。

`browser-panel` 使用实际 Rust host、自建 Node 服务和真实 Chromium，验证 JPEG
画面、缩放坐标点击、中文/Enter 提交、本页面续用、项目绑定、非法 URL、关闭/重开
面板停止和恢复轮询、移动布局。service 用例另验证预览不改变模型 revision，
人工输入后旧 revision/view_id 拒绝、模型 snapshot 读取人工操作结果。host_contracts
验证无现场时预览不启动浏览器、子任务/错项目/外部 Origin 拒绝、活动运行时拒绝
输入，以及未知输入 ID 不重发。没有收费模型、音频或原生 Electron 浏览器验证。

浏览器长页改用大量中文内容，使原始 UTF-8 快照超过 40 KB；native/PTC 都必须
完整保存且向模型保留 revision/target。新增 provider-failure 浏览器用例在成功
提交后让假提供商报错，验证运行失败但页面/真实 JPEG 保留、人工导航仍可使用。
service 验证 `/finish` 保留空闲现场、拒绝结束运行的新调用，而在途动作仍关闭、
排队调用拒绝且不迟发。contracts 验证大工具结果/parallel 可返回、原始证据保留，
自造或重复扩张结果仍受预算限制。run-failure-details 验证未展开工具也能看到
具体错误，避免只显示“失败”而掩盖外层结果封装错误。

desktop 的 Node unit 覆盖入口参数、应用/外部 URL 边界、配置权限、越界/软链接
拒绝、协议来源和 NDJSON 代理。electron.cjs 启动真实 Electron 与 Rust，在临时
目录和本地假 Chat 服务上验证鉴权、renderer 无 Node、preload 白名单、目录
选择 IPC（对原生 dialog 返回值作 fixture 注入）、流式任务、Electron 自带 Node
运行浏览器并实际提交中文、窗口隐藏、退出清理、重启后固定 origin/聊天恢复。
假服务为输入预测返回非流式 JSON，为主聊天返回 SSE，并分别核对请求的 `stream` 标志。
可设置 DESKTOP_EXECUTABLE 指向打包 .app 的 executable 复跑同一检查；
DESKTOP_SCREENSHOT_PATH 保存实际窗口内容截图。桌面测试会创建原生窗口，仅在
有图形会话的 macOS arm64 上验证；完整 verify.sh 在该平台包含桌面检查。
没有真实模型或收费调用；不验证原生浏览器视图/声音，也不证明签名、公证或跨平台
分发。打包后同一检查通过才可报告安装包验证成功。
本机打包产物另以 DESKTOP_TEST_MINIMAL_PATH=1（PATH 只有 /usr/bin:/bin）完成
同一 Electron 检查，确认运行不借用外部 Node。打包脚本将资源复制产生的绝对
软链接改回包内相对链接，验证全部软链接存在且不指向本机缓存/构建目录，再进行
ad-hoc codesign 深度校验；清理 staging 后再次检查。未运行上游完整测试，因为
本次未改动官方内核源码。

## 开发面板检查

- `cargo test -p codex-workbench --test developer_panels`：临时文件/Git/worktree 与
  真实 PTY，验证文件版本冲突、CRLF、新建不覆盖、二进制/大小/软链接/受保护路径、
  模型运行互斥、独立 worktree 绑定、Git 两侧差异与暂存/取消暂存、首提交前仓库、
  评审意见/行号校验及过期快照、PTY 中文/缩放/输入去重/输出 seq/中断/退出/清理、
  跨聊天拒绝访问及 512 KB 输出截断。
  该测试可带 `--no-default-features` 单独验证宿主边界；产品仍必须以 app-server 构建。
- `node tests/run.cjs developer-panels`（web）：真实产品 API、临时 Git 和 PTY，
  验证 CodeMirror 多文件草稿、搜索/保存入口、切视图/刷新、冲突不丢稿、新建、
  Git 差异与行级意见/Agent 请求草稿、真实 xterm 输入、隐藏后输出重放及 Ctrl+C；
  终端位于完整对话/输入区下方、浏览器侧栏止于终端上方、顶部拖动/收起、
  默认高度与重开保留、半屏高度限制及窄窗口/手机长草稿不遮挡终端标题栏。
- `npm test`（desktop）：继续验证 Electron API 代理、renderer 隔离和生命周期；
  新开发面板也通过实际桌面窗口验证，退出检查 Shell 与后台子任务的实际 PID
  已释放。完整 Web runner 包含 developer-panels。

不调用收费模型；不把本轮宿主/UI检查解释为所有提供商、Windows/Linux 或官方
桌面全部功能的等价验证。

## 交互任务、重连与草稿检查

- `cargo test -p codex-workbench --test interactive --test interactive_e2e`：SQLite
  幂等映射与任务同事务、输入去重与队列版本、整队列重排、跨聊天拒绝、重启暂停及
  未确认输入不重发、草稿目录/路径/版本/格式及重启恢复。e2e 启动实际产品和内嵌
  内核、本地可阻塞假 Chat 模型，验证 A 等待时 B 完成、steer 进入后续模型请求、
  队列编辑/重排后实际顺序及输入只出现一次、取消后队列不执行。
- `node tests/run.cjs interactive-tasks`：真实产品 API 和模型 fixture，主动中断
  第一次 NDJSON 响应，验证按 seq 重连且没有重复 POST；切 A/B 与运行中刷新自动
  跟随、补充要求不串聊天、队列编辑/重排/删除、输入框/文件草稿跨聊天与刷新恢复。
  活动连接存在时使用 DOM ready；不能等 networkidle 来证明后台运行已就绪。
- `npm test`（desktop）：新增真实退出前的输入/文件未保存草稿，flush 后重启恢复，
  检查项目文件内容仍未被覆盖；继续检查协议/IPC白名单与退出子进程清理。
- 该风险跨生命周期与内核 facade，另跑 contracts、embedded、host_contracts、
  developer_panels，以及 conversation-segments/thread-actions/developer-panels UI
  回归。全目标 Clippy 和格式检查，打包后复跑实际 Electron 检查。

这些测试不调用收费服务；上游内核源码保持不变，未跑上游整个测试全集。

## Git 来源与终端 Agent 上下文

0.6.16变更界面新增 `SHELL=/bin/sh node tests/run.cjs review-parity`：真实Git暂存/取消、
还原/删除确认、分支/提交及意见刷新、右侧树/250px/30px/键盘/模糊过滤/跳转文件、
800px自动布局/显式布局、全文上下文20行展开、严格128/129文件导航、失败重试、
迟到响应跨项目隔离及430px浅色。截图使用`REVIEW_PARITY_SCREENSHOT_DIR`。
状态测试增加`review-diff.test.cjs`和`review-imports.test.cjs`，验证hunk内伪文件头、
零范围/无末尾换行、词差异/长行与真实AST导入块和意见锚点保留。

后端聚焦：`SHELL=/bin/sh cargo test --locked -p codex-workbench --no-default-features
--test developer_panels changes_surface_`覆盖授权仓库/非Git/init、三侧统计/全文、
块与整文件还原/外部index锁/过期/特殊文件、生成属性/媒体Magic及working分支兼容；
`--test contracts git_review_tools_read_authorized_secondary_sources_and_reject_foreign_or_revoked_scopes`
走真实native/PTC入口覆盖附加仓库、撤销/外项目/外聊天/子agent拒绝。
现有Git/Forge/Electron测试经真实菜单打开次级连接弹窗，保留HTTP、索引、意见、
回执和不重放断言；测试所需Shell明确使用`/bin/sh`。

- `cargo test -p codex-workbench --lib --test developer_panels --test review_context_e2e`：
  真 Git 两处独立块逐块暂存/取消、其他已暂存文件/工作文件保留、已有索引锁不删、
  过期 digest 与伪块拒绝、独立 worktree 索引/无末尾换行/字面路径；分支 merge-base、固定提交/根提交、来源意见不串工作区、
  分支前进标过期/跨聊天拒绝。库内 GitHub HTTP 仿真验证只读分页/凭据、受保护
  文件过滤/缺补丁 limited、读取期间更新不存快照及断网可读取保存快照。
  真 PTY 中文/ANSI 输出分页与跨聊天隔离；e2e 启动实际宿主和官方内嵌内核、
  本地假 Chat 提供商，native 与 PTC 模型请求都收到实际 Shell 拼接输出和 Git
  比较差异，PTC 走同一只读 parallel 工具链。
- `node tests/run.cjs git-review-context developer-panels interactive-tasks conversation-segments thread-actions`：
  真实 API/Git/xterm，点击块按钮、分支/提交切换/意见与刷新持久化、非法 PR URL、
  用户终端引用进入当前聊天草稿、窄窗口可见性；保留编辑/队列/重连与历史轨迹回归。
  `git-review-context` 已加入 Web 默认 runner，Rust 默认 crate 测试包含新增用例。
- 全目标 Clippy、格式、Web build；打包后 Electron 实际逐块/提交来源/终端引用、退出/重启、Shell 清理及草稿
  持久化回归。GitHub 实际网络/私有凭据和收费模型未用作验收；不运行上游全集，
  因上游内核源码未修改。PR 远端讨论/CI/提交评审仍在范围之外。

## 原生桌面操作

虚拟光标补充验收：启动重建的固定 fixture，从 NEXUS 终端分别运行
`node /绝对路径/workbench/computer-use/tests/live-virtual-source.cjs` 和
`node /绝对路径/workbench/computer-use/tests/live-virtual-installed.cjs`。脚本固定源码/
实际安装 helper 路径及独立报告，比较每次原生接受和两种系统指针读数，检查全局按钮/
修饰键、独立光标实际可见且不激活、并发真实指针合成移动、SIGTERM/EOF 释放当前位置。
合成真实指针移动只能在 fixture 内，无人工硬件、用户应用消息或收费模型覆盖。
报告在 analysis/computer-virtual-cursor-20261014。Swift 检查及四项 native/PTC e2e
通过；源码 helper 的16项隔离验收通过，包括独立可见光标、系统指针不变、并发真实
指针合成移动及 SIGTERM/EOF 当前点释放。安装版已替换，现场复测等待解锁后继续。

2026-10-14 输入扩展：`build.sh` 和 helper 两项测试检查真实事件计划的按下/释放、
多击状态、组合键别名、代理对分块与时长边界；不投递输入。Rust library28、
computer_e2e4、contracts20、host_contracts10、embedded15（test-threads=2）通过。
native/PTC 使用实际内核和固定模型/driver，核对 click/type/key/drag 完整字段、每步
重新快照、未授权拒绝及取消保留未知；它们不替代原生窗口验收。Clippy 全目标通过。

独立 Cocoa 现场验收使用 `workbench/computer-use/tests/fixture/build.sh` 创建测试窗口，
由 CUA 启动，再从 NEXUS 内置终端运行
`node /绝对路径/workbench/computer-use/tests/live-input.cjs`。测试只允许固定 fixture
bundle ID，通过其独立 NSEvent、文本/选区、拖拽状态和终点检查接受结果，不仅检查
helper 的 sent。当前25项通过，覆盖最新AX节点点击及索引优先、中文/emoji/长Unicode、多行/Tab、Command+A、
Shift+Left/删除、Control/Option导航、左右中键/双击/Shift点击/按住、拖拽、非法输入无副作用、静止41秒
后真实点击及 SIGTERM 释放鼠标/Shift。初次41秒测试期间发生桌面输入变化，旧快照
按保护规则拒绝；保持桌面静止重测后通过。不是按时间放宽后忽略现场变化。
测试状态/事件只含合成数据，报告在 analysis/computer-input-20261014；无 QQ 输入、
消息发送或收费模型调用。官方 CUA 对同一窗口的有限对照另记录为运行观察，不冒称
REA 静态证据。尚未测试全部 macOS 应用/键盘布局、硬杀清理和最小化恢复。

安装版复核用 `WORKBENCH_LIVE_HELPER` 指向实际包内 helper，
`WORKBENCH_LIVE_REPORT` 指向独立验收文件。GUI资源与上游内核未改，因此未重复整个
Web/上游测试全集；实际包内 Electron 生命周期/权限身份检查继续作为打包门禁。

也可直接在 NEXUS 终端运行 `node /绝对路径/workbench/computer-use/tests/live-installed.cjs`，
包装脚本明确绑定实际安装路径，避免长 Shell 环境赋值的输入误差。最终安装版25项通过，
helper SHA256 与源码构建和交付包一致；权限均有效，QQ始终许可保留。被动计数观察器
确认41秒前后全部所选combined/HID计数及前台PID一致。冷准备超过原fixture的1秒
等待，现等待窗口实际收到鼠标按下再中断，要求释放后才通过。捕获中的变化只允许一次
全新只读观察，不复用失效坐标或重放输入。已有数据目录首次启动曾显示超时后恢复，
首次终端创建重试后成功，保留为独立观察而不声称修复全部启动场景。元数据见
analysis/computer-input-20261014/verification.json。

原生窗口回归另覆盖获准 PID、未知/其他 PID、菜单窗口和不在屏幕上的窗口筛选。
helper 自测使用两分钟前的快照验证纯等待不失效，完整 prepareAction 路径拒绝
不存在的 fixture 应用且消费 revision、不发送输入；输入计数或 AX 内容变化仍拒绝。
真实 QQ 的窗口恢复与截图须通过实际打包应用验证；编译及几何自测不能代替该证据。

- `workbench/computer-use/build.sh`，`node --test workbench/computer-use/tests/helper.test.cjs`：
  编译 Swift、自签名、真实内存图像缩放/JPEG 预算、点坐标和键名边界、只读 status/apps、
  伪 revision/非法动作/额外脚本字段拒绝和 EOF 退出。不捕获或输入用户真实窗口。
- 在 codex-rs 运行 `cargo test --locked -p codex-workbench --lib --test computer_e2e --test contracts --test host_contracts --test embedded`：
  library 用独立假 driver 验证聊天授权、全局租约、跨运行图像拒绝、中文长投影、
  取消杀进程、不重发、跨聊天未知暂停、pending 重启恢复、同应用人工核对，以及
  已取消请求不送给 driver。e2e 用真实 Rust/嵌入内核、本地 Chat 模型和独立
  JSON-lines fixture，验证 native/PTC 复用当前/始终许可、不逐步弹窗、未获准不发送、JPEG 字节进入 typed image、
  事件不泄露 base64、面板租约释放与退出。fixture JPEG 来自独立32x32测试页面，
  不能解释为已实测 macOS 窗口捕获。
- Web `npm run build`、`node tests/run.cjs computer-panel browser-panel browser-media conversation-segments thread-actions`：
  新面板使用隔离 API fixture 验证两项系统权限的自动引导顺序、轮询去重、已授权后停止、
  启动不申请及人工重试，以及应用许可、窗口图像/中文文本/引用、
  全局暂停和租约、窄屏和切换；现有浏览器/对话回归使用原验证方式。
- desktop `npm test`、打包后指定 `DESKTOP_EXECUTABLE` 复跑：继续验证 Electron API
  代理、renderer 隔离、浏览器、开发面板、退出/重启；新增实际包内原生 helper
  executable/PID/status、退出清理、临时许可失效、始终许可重启保持及列表撤销。原生 helper 另做 plist/codesign 校验。
  全目标 Clippy、fmt 和独立 helper 测试加入 verify.sh。

自动系统权限引导的聚焦检查：`cargo test -p codex-workbench --lib --test computer_e2e --test contracts`
覆盖 API 布尔值校验、自动/人工标志传给隔离 helper，以及原有许可/租约边界；
`node --test workbench/computer-use/tests/helper.test.cjs` 覆盖四种权限组合、逐项去重、人工重试和
非法参数拒绝，均不修改 macOS 权限。真实系统设置页跳转另由安装版现场核对，不能以 fixture 代替。
2026-10-15 安装版已现场通过“辅助功能→录屏与系统录音”的自动跳转，刷新实际安装包的
旧授权记录并按 macOS 要求重启后，面板和独立包内 helper 均报告两项为 true。
详细证据及独立输入验收边界见 `../analysis/automatic-permissions-20261015/report.md`。

2026-10-21 同一路径的新签名授权复核见
`../analysis/startup-permissions-20261021/report.md`：107项聚焦 Rust、桌面单测4项及
实际安装包最小 PATH Electron e2e、安装 helper 2项与 computer-panel 通过；真实
面板权限及合成窗口截图已核对。原配置的只读 `production-check.cjs` 必须在正常
退出安装版后显式运行，不提交模型任务；实际运行时权限断言失败，系统日志确认
TCC归因到调用方Codex，保留失败记录。不能用测试子进程的权限状态替代正常应用
启动验收；后者已由现场确认聊天/草稿、两项权限和合成窗口捕获。冷态数据摘要已
核对一致。补充终端Shell启动失败使 normal-profile-check.cjs 未执行，明确不计通过。

2026-10-15 从安装版专用终端运行 `node workbench/analysis/automatic-permissions-20261015/run-installed.cjs`
完成全部16项验收（实际路径使用绝对路径）：按钮/文字/组合键/滚动/拖拽、普通输入前后双路系统
指针/全局按键状态不变、独立系统指针并发移动、虚拟光标可见/不激活/结束隐藏、SIGTERM/EOF
按最后已投递位置释放。该命令仅在已启动独立 fixture 且明确允许现场操作时运行；会通过测试探针
主动移动真实系统指针到 fixture 内，生产 helper 不执行该全局移动。真实物理设备并发及所有第三方
应用未逐一测试，不以此声称官方全部行为一致。

QQ 的显式授权实测入口为 `computer-use/tests/qq/README.md`，不能加入无人值守的 verify。
2026-10-15 当前安装版在真实 QQ 中通过点击、中文输入、组合键、文本选择拖拽与查询清理，
CG/AppKit 系统指针采样及全局按键状态均保持独立。标题栏移动窗口断言失败，参考 CUA 驱动
在相同窗口/位置也未移动；精简 AX 投影未按标签定位搜索框，坐标测试不代表 AX 索引通过。
完整证据和限制见 `../analysis/qq-input-20261015/report.md`，不得将该 suite 记录为全部通过。

初次验证时本机 helper 缺少屏幕录制权限；2026-10-14 在用户完成系统密码验证后，
当前安装版实际报告两项权限已授权，并通过桌面面板取得 QQ 的真实窗口截图与 AX。
该次只读捕获不等于已验证原生最小化恢复、点击/输入或消息发送。没有付费模型调用。
未改官方内核源码，未运行上游整个测试全集。
本次独立 desktop-computer-use 安装包已在 PATH 仅 /usr/bin:/bin 下完成同一
Electron 检查，不借用系统 Node；整包和嵌套 helper 签名/Info.plist 校验通过。
持久授权补充 library/API 验证 scope/布尔值校验、跨聊天与重启、升级清理临时许可、
撤销无隐藏回退、运行租约拒绝更改，以及始终许可不扩大只读/子任务权限。
PTC 目录加入 computer_apps 的实际调用例子；native/PTC 用真实内核分别验证该工具，
避免将原生函数名和 PTC 内部名称混用产生 unsupported call。
持久许可版本在独立 desktop-computer-access 目录打包后，通过 PATH 仅 /usr/bin:/bin
的实际 Electron 检查，包括始终许可重启保持、临时许可失效，以及未运行应用的许可撤销。

窗口修复版复用上述已验证的 desktop-computer-access 主程序/资源，只替换原生
helper 并重签名；Swift 编译、helper 两项测试、整包签名和安装版 helper 摘要一致性
通过。未重跑整个 Rust/Web/Electron 套件，因为本轮只改变 Swift 窗口逻辑及说明。

快照/429修复补充：Rust library 验证 Retry-After 秒值/日期值原样传递、429明确说明
与私有上游详情不外泄；embedded 的本地模型先429要求等待2秒，真实内核按建议
等待后完成，工具只执行一次。error 映射区分429、桌面错误和其他模型错误。
该用例及其余 embedded15项在 test-threads=2 下通过；首次高并发回归中既有
review用例未收到终态，降低测试并发后通过。没有真实/收费模型限流恢复测试。
快照修复版安装并更新系统授权、重启后，用户解锁 Mac，再次通过当前安装版面板
实测 QQ 真实窗口截图与 AX；两项权限均通过、QQ 始终许可保留。未测试真实延迟
点击、文字输入或发送消息。安装包以 PATH 仅 /usr/bin:/bin 通过实际 Electron
生命周期检查，未改上游源码，未重跑上游完整测试全集或未改动的完整 Web 套件。


## 浏览器图像、多标签与上传

- browser `npm test`：真实 Chromium 两组服务检查；保留 form/隔离/过期引用/去重/
  取消及超时不迟发，并新增实际 JPEG、首次标签不留空白页、批准弹窗保留原页、
  切换/关闭/8 标签上限及跨聊天拒绝，模型和人工 setInputFiles 的真实 multipart
  字节提交、旧 revision 上传拒绝、非法标签不关闭正常上下文。
- `cargo test -p codex-workbench --lib --test browser_media_e2e --test browser --test developer_panels --test host_contracts --test contracts`：
  内嵌 native Chat、PTC Chat、Responses 接收同一真实 Chromium JPEG，逐字节匹配
  保存证据，长页面投影保留 tab/控件/图片 ID；真实标签与项目上传触发网站提交，
  拒绝审批时文件不送出。库测试保证 Chat 工具配对连续、图像未扁平化、base64 不
  计为文本预算、不支持媒体明确失败。宿主验证只有内部网关支持 32 MB 图片历史，
  普通 API 仍为 8 MB；图片默认不声明、伪造/跨运行/损坏证据拒绝；上传受保护/
  大小/软链接边界和内容固定。继续跑 embedded、interactive_e2e、review_context_e2e。
- `node tests/run.cjs browser-panel browser-media interactive-tasks developer-panels conversation-segments thread-actions`：
  真 API、真实画面与网站文件字节，人工多标签保持原页、文件选择器过滤受保护
  路径、图片能力开关和截图请求草稿、移动布局；浏览器标题测试限定 header，避免
  新标签栏同名按钮造成选择歧义。browser-media 纳入默认 Web runner。
- Clippy 全目标、格式、Web build、实际打包 Electron 的浏览器多标签/上传/截图请求
  与退出/重启/子进程清理回归。截图传递验收使用确定性 Chat/Responses fixture，
  不等于真实提供商的视觉理解质量；没有收费模型或第三方真实网站上传。
  官方 core/protocol 不改，未跑上游完整全集。

安装后 QQ 面板一度没有可采集窗口。通过包内自有 helper 的 focus 重新激活/恢复已有 QQ，随后只读 snapshot 成功（窗口2531、真实 JPEG 95002字节、AX535字符、21个有界节点）。未点击 QQ 控件或输入/发送内容；未把截图或聊天文本写入分析目录。只保留聚焦/捕获元数据，见 qq-readonly-results.json。


## P0/P1 壳层、终端与安装构建

导航布局切片补充：`node tests/run.cjs navigation integrations project-menu thread-actions
shell-lifecycle developer-panels plugin-picker` 验证现代首页/任务/插件 rail、插件/技能
自定义侧栏往返、340px 总侧栏（52px rail + 288px 内容）、44px 顶栏与主页面起点、
侧栏拖宽/持久化/Home/End/双击重置及低于145px折叠。文件/评审测试统一使用顶栏
新增内容标签菜单；保留真实 API、草稿、冲突、PTY、Git 和管理操作断言。
终端拖动到原始120px时仍保留160px最小高度，低于80px才收起。
窗口顶栏用 `SHELL=/bin/sh node workbench/web/tests/run.cjs navigation header-context file-panel ui-unification shell-split shell-regions theme-alignment` 检查历史往返、内容面板恢复、共享顶栏底色及分屏、窄屏和主题。签名桌面包用 macOS 系统鼠标验证后退、前进、侧栏、面板和文件标签。Desktop Electron 检查原生窗口按钮位置(16,15)和44px顶栏。

新标签页用 `SHELL=/bin/sh node workbench/web/tests/run.cjs header-context browser-media ui-unification shell-split shell-regions` 验证首次打开、加号新建、标签切换、收起与恢复、工具菜单键盘交互、提交前无浏览器请求，以及真实站点导航、已有网页保留和浏览记录推荐。分屏内替换新标签页使用 `npm --prefix workbench/web run test:state` 验证。

- Web：`npm run build`；`node --experimental-strip-types --test tests/shell-state.test.cjs`
  覆盖持久状态格式、非法/原型类型、重复归属、作用域、选择回退、合法停靠和顺序。
- `node tests/run.cjs` 是父壳层变更的完整 Web 回归；默认加入 shell-lifecycle。
  该用例在真实临时宿主中写出并观察 PTY PID，验证打开复用、显式新建、切换、拖序、
  左右/底部停靠、焦点、隐藏、刷新、失效描述、聊天隔离、GET 失败安全重试、
  串行关闭其他标签和关闭最后标签，以及编辑器取消/确认关闭仍保留草稿和原文件。
  developer-panels 保留 CRLF、保存冲突、真实 Git、底部尺寸、窄窗及菜单命中检查；
  git-review-context 的终端引用现从标签上下文菜单进入。
  conversation-segments 恢复使用内容就绪断言，不等待持续轮询工具的 networkidle。
  browser-media 断言恢复后的浏览器已打开；plugin-picker/markdown fixture 提供真实
  接受契约所需的 run_id/响应头，仍验证成功接受后才清空草稿和插件引用。
- Desktop：`node --test tests/unit.test.cjs` 检查源码/制品清单、缺失/额外/修改字节；
  `node tests/electron.cjs` 检查实际 Electron/Rust、文件草稿/聊天恢复、PTY/子进程退出、
  浏览器和原生 helper。候选包和实际安装路径均使用 `DESKTOP_EXECUTABLE` 指定，
  并设 `DESKTOP_TEST_MINIMAL_PATH=1`，确保无外部 Node 依赖。
- 打包设置 `WORKBENCH_REFERENCE_FILE` 指向固定参考摘要，
  `WORKBENCH_DESKTOP_OUT` 指向独立候选目录；严格深度 codesign、manifest 清单及
  helper 全文件树不变共同作为安装前门槛。安装后再次验证原路径，保留旧包供回退。
  权限状态单独记录；生命周期测试通过不能证明旧 TCC 授权随主程序重签保留。

2026-10-15 本轮：19 组 Web、11 项状态测试、4 项桌面单测及开发/候选包/实际
安装路径 Electron 生命周期均通过。最终异步创建显隐守卫另以真实延迟第 4 个 PTY
响应验证，隐藏优先于迟到响应且保留进程/描述。Electron 中归档自身摘要使用
original-fs，避免把 app.asar 当虚拟目录；普通 Node 校验保留标准 fs。
实际用户配置首次启动曾被系统 TCC 对旧主程序签名的 Documents 授权阻塞，
Accessibility/ScreenCapture 也保留旧 requirement。用户完成文件访问授权与系统认证，
经系统设置移除旧 NEXUS Workbench 记录、从实际安装路径重新添加并退出重开后，
原配置启动、聊天与草稿恢复、两项权限实际回读均通过；QQ 持久许可保留。
最终安装清单、原数据验收、helper 不变与回退备份见
../analysis/p0-p1-20261015/installation.json。

本轮静态 REA 对 113 个原始顶级语句逐个校验 UTF-8 字节范围和 SHA，113/113 解析
成功；切片语义分析有全局绑定未知/预算截断，不能宣称完整反编译。原版窗口访问被
Computer Use 策略拒绝；没有原版同状态截图、账户功能开关和逐像素运行对照。
未调用收费模型；未改 Rust 服务协议/官方内核或 Swift helper 时，不重复完整上游全集。

导航布局的列表边界另由 `node tests/run.cjs sidebar-layout` 验证：超过默认项目和
聊天上限时当前项仍可见、仅剩一条时全显、项目全量展开/聊天每次加10、全局置顶
去重、搜索及不可用项目的最近聊天。该用例加入默认 Web runner；具体本轮结果与
候选/安装路径验收记录位于 ../analysis/navigation-layout-20261015/。

打包/安装路径 Electron fixture 显式使用 `/bin/sh`，保持最小 PATH 且不依赖用户
交互 shell 配置。终端屏幕等待使用分段 printf，避免命令回显提前满足；确认 Enter
的 input_id、HTTP200 和 accepted:true，再读回实际执行结果、Shell/后台子进程 PID
及退出释放。初次候选的 PID 等待失败未在原样复跑中重现，不作为已证实产品缺陷。

2026-10-15 导航布局安装验收：完整19组Web加sidebar-layout共20组、11状态、4桌面单测
通过；最终隔离fixture在候选和实际安装路径最小PATH下通过。原配置现场恢复与两项原有
权限重绑后的实际回读通过；运行About的verified构建号、保留helper/内核及冷备份见
`../analysis/navigation-layout-20261015/installation.json`。没有新增Rust/Swift行为，因此未
重复上游全集或收费模型验证；原版账户门控和逐像素运行对照仍不可用。

## 本地 Memory P2/P3

P2 复用官方 writer 的后台真实闭环见 `tests/local_memory_learning.rs`：Chat/Responses
严格抽取、真实 native 工具整合/产物验证、下一聊天注入、真实 Custom(nexus)来源及
idle/generation过滤；沙箱实际拒读 memory root 外的 fixture sentinel，保留手工事实。
该拒读证据不覆盖官方 Minimal 允许的系统 scratch 目录，详见 runtime.md。另覆盖两阶段在途
取消/join/reset/晚到响应、错误抽取、content_filter/refusal/缺终态不能提交、429有界恢复与
后台 reasoning 回填、polluted 状态恢复及显式重新启用；前台启动会抢占并收束后台，
后台模型流量不伪造聊天运行记录。memory_worker 单元测试证明缺
usage/中断不能回收未确认输出预算及异常usage饱和累计。所有模型服务均为本机固定fixture。

P3 `web/tests/local-memory.cjs` 使用真实临时 Rust API、前端和本地 fake provider；只对
特定网络失败/pending做精确注入，正常设置、草稿、绑定、删除、终端和queue/steer走真实
产品。覆盖页面式导航/深链刷新、搜索、三行开关、失败/重试/删除保留手工事实、inline
slash范围/IME、独立草稿及首发绑定、已开始聊天锁定/pending回滚/切聊竞争、窄框与真实
常规偏好行为。`host_contracts`另证实settings静态路由200且不遮蔽API404。

工作台 focused Rust、官方 writer57项、限定 upstream补丁一致性、fmt/Clippy、Web构建及
浏览器回归结果保存在 `../analysis/local-memory-p23-20261015/`。静态原包证据与候选截图
分别保存。与并行多智能体迁移共享文件时，最终 focused Clippy 使用 `--lib --bin
codex-workbench --test local_memory --test local_memory_learning --test host_contracts`；
最终 all-targets 的并行测试失败保留在验收报告，不能冒称整仓门禁通过。
不将假模型的质量、原版GUI/真实账号或安装发布作为已验证结果。本轮没有
更改Electron/Swift执行协议，因此不重复Desktop/Computer原生全集；安装版发布另验。

## 内置多智能体迁移

- `cargo test --locked -p codex-workbench --test embedded`：实际嵌入内核与本地假模型，
  覆盖原生委派、子线程动态工具回送、PTC 继承、子任务写入审批、完整历史分叉、
  Chat/Responses 明文协作适配、共享预算记账和事件回放。
  双子任务复用提供商 call_id 时仍保留独立证据和上下文归档；取消用例在临时目录以
  显式 full-access 审批启动固定脚本，检查 Shell/sleep PID 清理及未知结果保存，
  不将这一项解释为所有受限 Shell 的兼容性验证。
- `cargo test --locked -p codex-workbench --lib --test contracts --test host_contracts`：
  工具目录移除旧入口、旧 role 启动拒绝、只读权限和子智能体设备限制、文件版本冲突。
- `RUST_MIN_STACK=33554432 cargo test --locked -p codex-core --lib native_children_and_cold_reloads_inherit_host_tools_without_relaxing_policy`：
  新建和冷加载继承宿主白名单/动态工具，更窄的子策略不被父策略放宽。
- `node tests/run.cjs conversation-segments`：沿用 agent_id 隔离子消息的界面回归。
  格式、Clippy 和 upstream 限定补丁核对随源代码检查一起执行。
  源码边界的只读入口为 `workbench/scripts/check-upstream.sh`，verify.sh 与上游同步共用。

本轮结果与源码摘要见 `../analysis/native-agents-20261015/report.md`：95 项工作台测试、
2 项内核测试、Clippy、格式、Web 构建与两组 UI 回归通过。

不调用付费模型；未重打包或替换已运行的桌面应用。迁移测试不证明所有提供商的
协作消息兼容性或真实模型的委派质量。更全面的邮箱、冷恢复业务与原生多层委派
质量仍需使用实际提供商独立评估。


## 三批收敛合并验收与安装（2026-10-20）

完整 `verify.sh` 通过：153 项工作台 Rust、57 项官方 writer、内核策略门禁、
2 项浏览器服务、21 组 Web、2 项 native helper、4 项桌面单测及真实 Electron
生命周期。另验 20 项官方文件/HTTP 流和 11 项前端状态测试。候选及实际安装路径
均通过最小 PATH 生命周期、资源清单和严格签名；原配置启动与最终重启后数据库、
草稿/授权实体、模型和桌面配置摘要一致。系统认证与正常重绑后两项原生权限实际
回读为 true。未调用收费模型，不覆盖整个上游全集或其他平台。

完整命令、冷备份/回退、构建身份、预期负向诊断和既有低危依赖审计限制见
`../analysis/capability-regression-install-20261020/report.md`。

## 剩余能力收敛回归

- `cargo test --locked -p codex-workbench --test embedded --test workflows --test host_contracts -j 2`：
  官方 Skills 无模型工具调用的显式注入与原证据；真实本地插件安装目录读回、
  旧开关/覆盖/ID 的显式同步与卸载、路径重定向拒绝；真实 native 重命名/归档/恢复/
  有预算压缩及无重放回执；真实 stdio 调用、显式配方授权、环境隔离、沙箱拒读、
  失败启动/重启未知暂停和手工解除；本地 OAuth DCR/PKCE 登录、SDK 令牌刷新、
  URL 修改失效、清除和等待中清除、项目配置不能旁路启动。OAuth 过期辅助用例在
  父测试启动的隔离子进程内执行，因此主 runner 单独显示一项 ignored，不代表漏验。
- `cargo test --locked -p codex-workbench --test mcp -j 2` 另覆盖实际宿主的现代
  server/discover → list/call、固定认证头、单次工具调用和关闭不取消所属任务。
  可选协议的 SDK 兼容门禁为 `cargo test --locked -p codex-rmcp-client --test
  mcp_2026_stdio --test mcp_2026_stdio_discovery --test mcp_2026_sse_discovery
  --test mcp_2026_message_limits -j 2`，不等同所有服务器的全规范认证。
- Web 构建后 `node tests/run.cjs capability-lifecycle session-workflows integrations plugin-picker`：
  新生命周期用例使用真实临时 Rust 后端/固定模型及 stdio 程序，检查重命名、确认后
  压缩、普通任务不继承维护操作、启动授权重置、项目/环境不回显和官方操作记录。
  既有 integrations 界面测试仍模拟 API；OAuth 真实线协议由 Rust 用例覆盖。
  会话切换等待实际历史渲染；localStorage 聊天 ID 切换本身不表示消息已加载完成。
- 跨层交付运行完整 `verify.sh`，另跑 no-default-features 库编译和前端状态测试。
  包装/安装按 desktop.md 的资源清单、严格签名、最小 PATH 生命周期和实际配置
  核对，保留旧应用与数据冷备份。结果写 analysis/remaining-convergence-20261020/report.md。

本地 fixture 证明协议、状态、边界与恢复行为，不证明真实供应商的模型质量、所有
OAuth 服务兼容性、现代 MCP 全规范、任意市场/apps/hooks 或其他操作系统等价。

## Official upstream synchronization, 2026-10-20

The source baseline in `workbench/upstream.lock` was advanced to official main.
CLI compilation, all Workbench targets, protocol export consistency (4 tests),
exact patch boundaries and formatting passed. Source-update evidence, reproducible
commands and the full-regression handoff are recorded in
[the synchronization report](../analysis/upstream-sync-20261020/report.md).
The Web baseline log in that report uses the pre-update development binary;
new-kernel runtime/Web/Electron verification belongs to the subsequent full gate.

## MCP elicitation

- `cargo test --locked -p codex-workbench --lib --test mcp_elicitation --test mcp
  --test interactive --test host_contracts --test control_tools -j 2`：平面类型schema和回复
  验证、0/false、草稿CAS/冲突/范围、与approval/question隔离、重复回复确认、超时/取消/
  callback drop、并发waiting与重启不重放。真实本地HTTP/SSE和stdio服务覆盖表单回复、
  URL拒绝、非法表单、服务端取消、授权撤销、重复wire ID的独立会话及子进程清理。
  一项用例真实等待31秒，检查填写期暂停工具30秒活动计时；现代input_required真实续传
  加单元反例检查一次性资格、原参数不可变、不匹配/未完成SSE不能授权重发。
- Web构建及开发宿主构建后，`WORKBENCH_BIN=/absolute/path/to/workbench/bin/debug/codex-workbench
  node tests/run.cjs mcp-elicitation control-tools interactive-tasks attachments`（web目录）：
  真实临时宿主+官方app-server+本机fake模型+真实HTTP MCP；审批后表单、类型回送、
  服务端验证失败可重填、持久草稿/立即刷新/服务端已保存但确认响应丢失时的继续输入恢复、
  真实服务端校验错误可重填、窄屏可见操作栏、重复提交不重放、取消/拒绝/URL、
  停止与再次刷新不复活。`TEST_ARTIFACTS`可保存刷新后的截图。
- 共享interaction/runtime或stream/App改动还运行全部Workbench Rust、全部Web和Clippy。
  不因本批修改重新运行官方writer/内核协议导出/OS原生权限全集；本批不改这些协议。
  外部真实服务、收费模型、原生签名挑战和其他平台不由本机fixture证明。

MCP批次回归修正 `session-workflows.cjs` 的取基线时序：可见result-text包含实时输出，
不能证明最后一条assistant消息已落盘；分叉证据对比前等待运行终态。

## 插件 Apps / MCP工具型 hooks

- `cargo test --locked -p codex-workbench --test plugin_apps_hooks -j 2`：真实本机HTTP/
  stdio MCP、类型/schema/visibility、资源URI/MIME/CSP边界、同会话调用、动作范围/
  幂等、取消/短截止、初次加载取消保留已确认工具结果、资源重载取消/超时、重启
  unknown回执不重发、撤权/子进程退出；官方hook匹配/模板/阻止/附加上下文、内容
  变更、撤销/等待中撤权、超时/取消且不执行原工具。无真实模型或用户数据库。
- `mcp` 的清单用例允许未经信任的声明式hooks配置，仍拒绝任意App/extension组件；
  命令async及模型处理器的当前边界见后文专项；`mcp_elicitation`、`control_tools`和完整Workbench Rust为共享门禁。
  运行Rust tests/build时必须串行使用同一target二进制，不能在测试启动子进程期间
  重建它；Web/Electron使用固定复制的开发二进制。
- Web构建/宿主构建后，在web目录使用 `WORKBENCH_BIN=/absolute/bin/codex-workbench
  node tests/run.cjs plugin-apps-hooks`：真实临时宿主+官方内核+本机fake模型+真实MCP，
  核对App-only工具不泄漏到模型、沙箱握手/审批/结果、刷新和等待中取消、超时未知
  结果/人工核对、仅重载资源、存储/网络/导航隔离、hook配置审核/信任及真实拒绝。
  重载后等待替换文档的导航及新握手，检查内容位于可视面板，防止旧ready标记或
  自动滚动掩盖初始空白布局；Web宽屏和窄屏均检查实际内容位置。
  TEST_ARTIFACTS可保存截图。完整27组Web另覆盖原附件、队列、提问和开发面板。
- 在desktop目录 `WORKBENCH_BIN=/absolute/bin/codex-workbench npm test`：4项静态/
  协议单测和真实Electron生命周期，增加真实CSP代理、opaque存储/API和无preload桥
  探针；不以浏览器通过代替桌面app:协议验收。
- Clippy all-targets、格式、无默认特性库编译、限定upstream补丁核对及构建一并执行。
  本批不改上游hook engine/模型内核协议或Swift驱动，不重复相应全集、付费模型、
  安装/签名和跨平台发布验收。shell-lifecycle初次创建PTY前等待真实运行终态，
  可见的流式result-text不等于后台已空闲。

命令hooks/App上下文续批仍使用同一plugin_apps_hooks目标及Web组，不新增重复runner：

- Rust新增5项生命周期测试：命令标准输入中的shell文本不执行、来源FullAccess仍受
  项目沙箱约束、临时目录符号链接拒绝、审批拒绝、退出2阻止、pre/post上下文及父证据；真实进程组的取消/
  短截止/等待中撤权回收并保留unknown。App上下文先审批、最新替换、0/false保留、
  范围/字段拒绝、取消/截止/撤权不发布、重启回执和已批准内容恢复且不重发。
- Web扩展同一真实fixture：context更新不触发模型，最新一版同时进入App消息和后续
  普通聊天的真实模型请求；审批中刷新/取消、发布等待截止、消息投递后的取消/截止、
  更新等待期的普通排队消息不继承App操作类型；
  unknown核对及计数不重复；命令配置审核、审批中刷新、执行中刷新后取消及PID退出。
- 命令输入新增execution::commands::execute_command_input，走既有官方OS沙箱；没有
  新增直接进程或上游hooks补丁。执行适配边界变化，因此除专用用例外跑Workbench
  Rust全集、27组Web、Electron、Clippy/格式/无默认特性及构建；未改Swift驱动和发行链，
  不重复其全集、签名安装、跨平台或付费模型验收。

local_memory的致命UTF-8读取fixture可先由MemoryReadTool回报fatal，再触发内核drain。
on_tool_finish允许failed或aborted两种先后次序；验收同时要求宿主run failed、真实致命
原因、工具ok=false、output_available=false且result=null，不把drain时序当作成功输出。

sessions的真实冷分页仍要求收齐已绑定聊天、保留过滤后的孤立空页并前进游标；失败时
输出逐页响应和宿主映射。已绑定会话统一查询官方持久索引，避免逐页inspection进程
在文件秒级与数据库毫秒级创建时间之间切换；不靠sleep或放宽“收齐一条”的断言。

构建后直接冷启动多个embedded fixture可能竞争同机资源；可明确使用
`cargo test --locked -p codex-workbench -j2 -- --test-threads=4`，在证据中记录并发参数，
保留原超时和断言。测试自身的多智能体/并行工具并发行为不由此关闭。


## 提交/结束生命周期 hooks

- `cargo test --locked -p codex-workbench --test plugin_apps_hooks -j2`：新增4项覆盖官方
  UserPromptSubmit/Stop的MCP结果、命令事件字段/标准输入、稳定session_id、附加上下文、
  拒绝、取消/短截止/撤权、PID清理、并发阶段认领、future drop及冷回执禁止重放。
- 构建开发宿主和Web后，在web目录运行 `WORKBENCH_BIN=/absolute/bin/codex-workbench
  node tests/run.cjs plugin-lifecycle`：真实宿主/官方app-server/Chromium、本机固定模型及
  真实命令/MCP App。检查首发审批刷新、提交上下文实际到模型、Stop一次修订、最终
  文案相同但文件变化后的重新验收、Stop通过但删除验收文件后的失效、重复阻止暂停、
  队列下一轮独立提交/结束检查、提交拒绝零模型调用、提交/结束阶段
  的取消/超时与PID退出、刷新不重发，以及已批准App消息的同链路生命周期。
  TEST_ARTIFACTS可保存最终详情截图。该组已加入默认Web runner，共28组。
- 共享运行/证据边界改动运行全部Workbench Rust（test-threads=4）、28组Web、11项
  shell状态、Desktop单测与真实Electron，并检查Clippy、fmt、无默认特性与上游边界。
  先构建并复制固定开发二进制再启动测试，期间不重建测试引用的target二进制。
  未改上游hook engine、writer或Swift执行协议，不重复这些全集；本地fixture不证明
  真实模型质量、任意14类事件、异步handler、安装签名或其他平台等价。

命令退出2的既有Rust用例现在要求真实plugin_hook_completed为blocked并保留原因，
不能仅以原工具未执行代替正确的阻止语义；覆盖macOS系统shell选择链接的只读启动。

最终Rust与Web全集分批串行运行，控制同机进程负载；保留原15秒附件截止和所有断言。
早期并行及串行启动截止、相同二进制的隔离重验保存在本批analysis目录，不能将失败
计作通过或据此宣称冷启动性能通过。


## 异步命令 hooks

- `cargo test --locked -p codex-workbench --test plugin_apps_hooks --test mcp -j2
  -- --test-threads=4`：新增4项（含多场景）覆盖四事件async命令配置、原只读操作不等
  审批、控制输出不反向生效、并发重复认领和关闭入口；来源/父call、持久回执、审批
  拒绝、等待/执行中单项及父取消、短截止、撤权、时间/Token预算、PID退出和无迟到
  副作用、冷待批/执行回执及不覆盖。MCP async当前边界见下文。
- 新增默认Web组 `plugin-async-hooks`（总29组），在web目录使用固定开发宿主运行
  `SHELL=/bin/sh WORKBENCH_BIN=/absolute/bin/codex-workbench node tests/run.cjs
  plugin-async-hooks`：真实宿主/官方app-server/Chromium及本机假模型，审核async:true、
  审批前模型已继续、刷新保持PID/审批、队列等待后台收束、单项/整轮取消、拒绝、超时、
  撤权、运行时间预算及再次刷新不复活；async Stop成功修改文件后整轮重新验收，输出
  block不触发模型重试；窄屏检查面板范围和取消按钮可见。TEST_ARTIFACTS可保存界面。
- 共享运行、终态、证据和对话展示改动执行完整Workbench Rust、29组Web、11项状态、
  4项桌面单测和实际Electron，再检查Clippy/格式/无默认特性、限定上游边界及构建。
  构建与使用target二进制的Rust测试串行；Web/Electron使用固定副本。先准备所有测试
  产物，再顺序跑Rust、Web、Desktop，保留原超时/断言及早期失败日志。
- 命令fixture只见PID文件并不代表内容已经写好；在原2秒等待内核对正整数PID，再
  检查进程退出。没有改产品执行时限或放宽无迟到副作用的断言。

不重复未修改的官方hook engine、writer、Swift/TCC和发行全集；本机fixture不证明收费
模型质量、其他事件、长期脱离所属运行的后台任务、安装签名或跨平台发行等价。


## Prompt / agent hooks

- `cargo test --locked -p codex-workbench --test plugin_apps_hooks -j2
  -- --test-threads=4`：新增4项多场景测试，覆盖定义/严格结论校验、先审批再调用、
  提供商与Token预算复用、已完成缓存、拒绝/阻止、取消/短截止/撤权、冷回执禁止重发；
  agent实际官方会话只读循环、PTC父任务隔离、三工具上限、父证据、聊天绑定不变和PID回收。
- 默认Web新增 `plugin-model-hooks`（共30组）。使用固定开发宿主执行
  `SHELL=/bin/sh WORKBENCH_BIN=/absolute/bin/codex-workbench node tests/run.cjs
  plugin-model-hooks`，覆盖配置审核、待批刷新、通过/阻止/非法结论/拒绝、只读agent
  实际文件证据、等待/执行取消与超时、撤权、父时间预算、队列和刷新不重放；核对
  模型请求计数、实际子进程退出、窄屏面板。TEST_ARTIFACTS保存截图。
- 涉及提供商传输、官方会话、审批、预算和共享收束，执行完整Workbench Rust
  （test-threads=4）、30组Web、11项状态、4项桌面单测及实际Electron；另跑格式、
  Clippy all-targets、无默认特性库编译、构建与限定上游边界。先准备所有产物，再
  串行执行Rust/Web/Desktop，保留原截止及断言。未改的上游writer/Swift/发行全集、
  付费模型和外部账户不在本批验证范围，本机假模型不证明真实检查质量。

历史首发加载失败及预检记录保留于原报告；当前已采用Workbench包dev/test符号裁剪，
见下文首发回归。`--build-info`仅校验构建身份，不能代替未执行镜像的冷启动验证。


## 异步 MCP hooks

- `cargo test --locked -p codex-workbench --test plugin_apps_hooks async_mcp -j2
  -- --test-threads=4`：新增4项多场景测试覆盖四事件后台登记、先审批后请求、原读操作
  继续、并发去重、官方参数展开、控制输出隔离、真实连接/父call、已知错误与有界输出；
  等待/执行取消、父取消、短截止、信任及连接撤权、时间/Token预算、HTTP会话关闭，
  迟到远端副作用仍unknown；待批/执行中冷回执不覆盖/重发，stdio只读策略及PID回收；启用外部上下文记忆隔离且
  无主聊天绑定时，后台只读MCP仍能完成，不将结果注入原生回合。
- `mcp`清单用例接受布尔async MCP并保留原不合法类型拒绝。沿用异步命令、模型hooks、
  MCP表单及现有插件Apps用例作为共享回归。
- 默认Web新增 `plugin-async-mcp-hooks`（共31组），固定开发宿主运行
  `SHELL=/bin/sh WORKBENCH_BIN=/absolute/bin/codex-workbench node tests/run.cjs
  plugin-async-mcp-hooks`。真实宿主/官方app-server/HTTP MCP/Chromium及本机假模型验证
  配置审核、审批前模型继续但MCP零调用、审批及执行中刷新、队列等待、来源/父证据、
  取消/整轮取消/超时/拒绝/信任和连接撤权/预算/已知错误、会话关闭、不重发、Stop输出
  不触发修订及窄屏取消控件。TEST_ARTIFACTS保存截图。
- 共享调度和证据边界变更执行完整Workbench Rust、31组Web、11项状态、4项桌面单测
  及实际Electron；检查Clippy、fmt、无默认特性、限定上游边界与构建。先预构建/启动
  产物预检，再串行执行Rust/Web/Desktop，不改原截止和断言。未改的整个upstream、
  writer、Swift/TCC及发行全集、付费模型、外部账户不重复，不以本机fixture证明远端撤销。

历史记录（异步MCP批次，已由下文首发修复关闭）：完整Rust包当时以 `cargo test --locked -p codex-workbench --no-fail-fast -j2
-- --test-threads=1` 收集所有结果：221通过、1项既有附件宿主首发15秒截止失败；独立
复验仍复现，因此不能称包级全绿。本批4项专项及共享Apps/hooks 30项通过。此前4线程、
直接预构建程序及会话预检的启动失败也保留，不靠增加超时或删除断言处理。实际agent
进程采样在14秒时仍处于macOS `_dyld_start`；不把功能专项通过视为首次加载性能通过。
确切命令、退出码和剩余验证限制见[异步MCP报告](../analysis/async-mcp-hooks-20261028/report.md)。


## 宿主首发回归（2026-10-28）

- `cargo test --locked -p codex-workbench --test attachments_e2e --test startup -j2
  -- --test-threads=4`：原附件两项和新副本首发用例通过，不修改原15秒等待及业务断言。
  新用例对未执行的可执行文件副本，从spawn前开始计时，15秒内读取真实就绪消息及
  health API，结束等待PID回收；不运行build-info、不预热、不切换进程启动实现。
- `SHELL=/bin/sh cargo test --locked -p codex-workbench -j2 -- --test-threads=4`：默认
  Cargo入口完整223通过、0失败，原OAuth子进程入口仍由父用例执行。此前异步MCP批次
  的221/1是历史结果，本修复恢复包级门禁，不改写旧证据。
- dev/test仅对codex-workbench包复用既有dev-small的符号裁剪策略，不降低断言等级，
  不改变优化级、权限或官方内核协议。大镜像与裁剪镜像的对照、Cargo刷新inode及
  实际首发耗时见[报告](../analysis/host-first-start-20261028/report.md)。


## 异步 prompt / agent hooks

- `cargo test --locked -p codex-workbench --test plugin_apps_hooks async_model -j2
  -- --test-threads=4`：4项多场景用例覆盖四事件非阻塞登记、并发去重、每次先审批、
  模型/后台回执与子调用关联、共享用量、只读agent实际读证据及聊天绑定隔离；
  否定/非法/拒绝只要求处理，不能追溯控制；等待/执行/启动取消、父取消、短截止、
  撤权、时间/Token/预留不足预算、冷待批/执行中断不重放，检查预留/审批/注册表/PID回收。
- 默认Web新增 `plugin-async-model-hooks`（共32组）；使用固定开发宿主执行
  `SHELL=/bin/sh WORKBENCH_BIN=/absolute/bin/codex-workbench node tests/run.cjs
  plugin-async-model-hooks`。真实宿主/官方app-server/Chromium及本机假模型验证后台
  审批期间主模型继续、两类回执关联、队列等待清理、否定/非法/拒绝不修订、agent只读
  证据与绑定隔离、等待/执行取消及整轮取消、超时、撤权和预算暂停，刷新不重发、
  子进程回收及430px取消控件。TEST_ARTIFACTS保存截图。
- 共享执行/审批/预算和清理边界变化，执行完整Workbench Rust（4线程）、32组Web、
  11项状态、4项桌面单测及实际Electron，以及fmt、Clippy all-targets、无默认特性库
  检查、构建和限定上游边界。先准备产物，再串行运行Rust/Web/Desktop；保持原截止
  与断言，不预热宿主。未修改的上游writer、Swift/TCC及发行全集不重复；本机假模型
  不证明收费模型检查质量，也不证明强杀宿主后的孤立OS进程回收。


## 剩余原生 hook 事件

- `cargo test --locked -p codex-workbench --test plugin_apps_hooks native_events -j2
  -- --test-threads=4`：6项覆盖14事件schema、官方默认行为与显式委托隔离、真实
  SessionStart/End、模型前后、压缩前后、子智能体前后及Interrupt分发；会话族与子线程
  身份分别校验。另测命令/MCP/prompt/只读agent委托、观察型上下文隔离、逐次审批、
  权限allow不代批及变更锁、等待/执行取消、超时/撤权/预算、热刷新和冷恢复禁止重放、
  异步多个handler失败归属隔离、模型预留/作用域/进程清理。
- 默认Web新增 `plugin-native-events`（共33组）：固定开发宿主运行
  `WORKBENCH_BIN="$PWD/../bin/debug/codex-workbench" node tests/run.cjs plugin-native-events`。
  使用真实Rust宿主/官方app-server/Chromium和本机假模型，验证配置审核、首发待批刷新、
  实际会话/模型/压缩事件与回执、附加上下文和观察型控制隔离、阻止/取消/超时/撤权/
  预算、PID回收、刷新不重放，以及原生异步任务收束后才推进队列。
- 因为跨越内核事件、宿主关闭和共享执行边界，运行完整Workbench Rust（4线程）、
  33组Web、11项shell-state、桌面4项单元及真实Electron；保留未执行副本原15秒首发
  断言。上游另跑 `RUST_MIN_STACK=33554432 cargo test --locked -p codex-hooks --lib -j2
  -- --test-threads=4`、`codex-core --lib hook_runtime`及既有
  `native_children_and_cold_reloads_inherit_host_tools_without_relaxing_policy` 定向用例。
  `cargo fmt`范围加入codex-hooks；Workbench all-target Clippy与no-default-features
  lib检查，以及check-upstream精确补丁检查覆盖此次新增边界。
- 未使用线上模型/真实第三方MCP凭据；结果不代表任意原生插件、外部模型服务、其他
  操作系统或release安装包全等价。当前语义以[runtime.md](runtime.md#其余原生事件与权限请求)为准。


## 原聊天定时续办

`tests/schedules.rs` 6项多场景使用临时目录、本机fake Chat服务、真实Rust API及官方
app-server，验证原聊天上下文与身份复用、独立只读兼容、权限和预算、写入审批及
attention通知、拒绝/取消/截止/完成停止、忙聊天/队列延后、并发认领、完整编辑和
修订冲突、创建幂等、目标绑定变化、冷恢复禁止重发与迟到回调，以及无monitor时
轮询核对已确认/未知派发。冷在途用例先等待既有kernel_process_started边界，再
等待模型在途；产品原20秒子内核启动、5秒取消与15秒新宿主API门禁均保留。

默认Web新增schedules（共34组）：真实宿主/官方内核/本机fake模型/Chromium验证
原聊天已有上下文、创建/编辑草稿刷新、完整时间/预算/通知编辑、通知已读、待批刷新/
取消、短截止、结果入口与430px布局。navigation仍保留原暂停/恢复/删除/错误回滚
和导航/草稿用例；interactive-tasks继续覆盖用户队列。共享调度/工具契约变化时运行
完整Rust（4线程）、34组Web、shell-state11项及桌面4项/真实Electron，另做all-target
Clippy、no-default lib、格式、构建/固定副本与限定上游补丁检查。

不以fake模型结果证明真实模型通知语义判断或付费服务兼容性；不测试/声称应用关闭
或系统睡眠唤醒、OS通知或云调度。契约见[runtime.md](runtime.md#原聊天定时续办)。


完整Web中的plugin-model-hooks保留原3秒父预算断言。2026-10-29回归暴露共享模型hook
按定时器先后误记timed_out，修正为父绝对预算判定，并新增
`parent_budget_hook_receipt_is_independent_of_timer_cancellation_order`：没有外层运行定时器
的真实本机模型检查，在原1秒预算内起请求，到期独立取消父运行、释放预留并记录
budget_exhausted。单项2秒超时、3秒父预算、取消/撤权等原断言均保留。此共享改动另跑
完整Workbench Rust与34组Web，不能只用新调度器专项替代。
