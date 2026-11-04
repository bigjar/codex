# Workbench migration

## 0.6.5 权限语义（2026-10-31，已安装）

完全访问普通本地命令/文件操作不再逐次审批；工作区模式自动执行项目内本地工具，额外目录/网络批准后真正进入文件检查和OS命令沙箱，可选本轮/本聊天并可撤销。显式单命令升级仍审批且不继承；外部服务/原生设备、版本与未知效果约束保留。当前合同见[runtime](runtime.md#权限预设与实际授权065)。

已完成Rust403/9默认忽略、生产特性权限9、独立JS/Node/定时任务14、状态76、完整Web72、Desktop36单元/5探针/main、签名包与实际安装路径最小PATH/权限验收。用户解锁后已原路径安装0.6.5，原模型配置SHA及消息74/聊天10/运行37均保留，未替换用户数据；原资料窗口和正常重启通过，0.6.4应用/发行包可回退。首次原资料启动超时伴随TCC旧签名与文稿许可提示，重试后就绪，确切系统权限转变未观察，不标为根因已修复。发行后较新工作树修改已保留，未纳入固定验收包；权限预设跨重启保存仍未实现。精确来源、失败修正和未测范围见[实施报告](../analysis/permission-semantics-20261031/implementation/report.md)。

## 权限语义复审（2026-10-31，0.6.4历史基线）

安装版临时资料/假模型实测确认：完全访问仍审批普通命令，工作区内普通命令也审批，批准工作区外读取后仍被原沙箱拒绝。原版安装包的完全访问映射为关闭沙箱和never审批；其额外权限回复携带实际权限与作用域，当前宿主没有同等闭环。该问题属于本地实现缺口，本轮仅审计及复现，未改变产品、用户配置或安装版本。精确身份、源码根因、原版静态证据及待修项见[复审记录](../analysis/permission-semantics-20261031/report.json)。

## 0.6.4 文件面板（2026-10-30）

文件UI、目录树、搜索、同层文件标签和编辑历史已按[当前合同](app-parity.md#文件面板064)实现，已统一构建并通过Rust393/状态76/Web71/Desktop完整回归。2026-10-31已原路径安装0.6.4，安装身份/签名及安装路径最小PATH隔离验收通过，未替换数据目录。正常资料窗口、原模型/聊天保留、文件面板及实际坐标控件验收通过，正常重启无需重试，文件标签与目录树恢复。初始四次超时伴随macOS文稿旧签名权限不匹配，用户授权后已就绪，但确切系统权限转变未被观察到，工具未修改权限，不将其写成代码原因已修复。原版搜索容器仍无运行观察，仅以已确认派发/语言合同实现本地搜索，不能据此宣称全App逐像素或所有交互等价。实际完成、安装身份及剩余边界以[文件面板报告](../analysis/file-panel-20261030/report.md)为准。

## 0.6.3 终端显示（2026-10-30）

修复默认字体回退造成的异常字符间距，调整终端字号/行高/配色和标签栏，接入真实Shell标题及最大化/恢复。0.6.3已统一构建、打包和原路径安装；73状态、完整Web70单次默认入口、Desktop36单元/5原生探针/main及安装路径最小PATH通过。正常资料窗口和真实Shell显示已确认，原生坐标最大化及恢复操作通过，0.6.2原发行包已验证可回退。首次正常资料冷启动和首次Shell创建各出现一次超时，内置重试后就绪；再次退出/启动及首次创建均无需重试，原模型保留，但未定位首次超时原因，不标为已修复或外部条件。精确证据及范围见[终端报告](../analysis/terminal-appearance-20261030/report.md)。

## 0.6.2 标题栏与上下文（2026-10-30）

修正整条标题栏拖动层覆盖鼠标点击的问题，按用户截图统一更多、上下文、添加面板，终端保留在更多；上下文使用真实Git统计及当前聊天的子智能体/附件/工具来源。0.6.2已完成构建、打包和原路径安装，0.6.1原发行包已核验可回退。Rust392/73状态、Web69按46＋23分段和最终26组复验、Desktop及安装版最小PATH验收通过；正常资料窗口与三个系统坐标点击均已确认。当前范围见[app-parity](app-parity.md#标题栏与聊天上下文062)，命令、失败修复及精确身份见[报告](../analysis/header-interactions-20261030/report.md)。

## 0.6.1 语音交互纠偏（2026-10-30，历史）

麦克风已改为独立草稿听写，取消/波形/完成/明确发送在输入框内；空白聊天和运行中草稿可听写，不创建任务或自动发送。持续语音使用独立入口，主操作区提供真实麦克风/扬声器静音和结束，技术配置进入设置。共享宿主租约区分听写用途与代次，旧设备/权限/会话回调不能释放新的设备。旧媒体面板亦补全禁用/隐藏/折叠/scope/卸载清理。

沿用现有供应商配置，不自动开启音频能力。本轮仅纠正主流程，尚缺逐字预览、设备/语言/词典偏好、提示音、统一录音恢复和独立全局听写等本地交互；完整分层清单见报告，不能把代码差距归为外部条件；真实供应商、物理麦克风/TCC和第一方服务另验，原版运行像素未观察。0.6.1已统一构建并生成验证过的本机ad-hoc签名包，Rust391、Web68及最终定位5组、Desktop36单元/5原生探针/main与打包路径最小PATH验收通过；用户手动解锁后原路径0.6.1换装/最小PATH及现有资料窗口验收亦通过，0.6.0完整回滚保留，精确来源分层和状态以[语音报告](../analysis/voice-interactions-20261030/report.md)为准。当前行为与接口分别见[app-parity](app-parity.md#语音输入与会话入口061)、[runtime](runtime.md)。

## 0.6.0 UI交互（2026-10-30，历史）

聊天/输入框/设置/内容面板及菜单入口已统一，0.6.0已统一构建、打包并安装至原应用路径，0.5.0完整应用保留回滚。前端62、宿主14、Web67组35＋32分段、Desktop36单元/5独立原生探针/main与实际安装版最小PATH验收通过，用户解锁后亦确认现有资料窗口及后端就绪。本轮以交互状态、真实流程和最终安装身份验收，不复用0.5日志。当前实现合同见[app-parity.md](app-parity.md#ui入口与状态保持06)，实施与结果见[UI报告](../analysis/ui-interactions-20261030/report.md)。原版窗口自动化受工具限制；静态ASAR证据不能证明逐像素或所有原版运行时行为等价。

## 0.5.0 本地缺口（2026-10-30，历史）

PPT组合对象、富产物草稿冷恢复、跨项目语音、多目录/大仓库SSH迁移、外部编辑器、远程OAuth及嵌套连接的本地实现已完成；独立本地计算机历史默认关闭，聊天记忆既有官方writer/read闭环保留。0.5.0已统一构建、打包、安装并通过实际安装路径最小PATH验收，0.4.0完整应用保留回滚。386项Rust/8项真实原生依赖、Web66组同来源52＋14分段、Desktop36单元/5独立探针/main均通过，精确失败修复与身份见[当前报告](../analysis/local-gaps-20261030/report.md)。当前支持合同见[app-parity.md](app-parity.md)，验证地图见[testing.md](testing.md)，真正外部条件与未写的其他平台适配[分别列出](../analysis/local-gaps-20261030/external-dependencies.md)。以下版本数字和发行状态保留历史日期，不覆盖当前源码或本轮验收。

## 0.4.0 剩余对齐（2026-10-29，历史）

按0.3复审的本地缺口完成当时的实现、构建和安装，安装版本为0.4.0，0.3.0完整应用保留回滚。342项Workbench、Web60分段地图、Desktop及安装路径最小PATH生命周期、8项原生依赖验证通过；精确状态、失败修复、源码和包身份以[历史报告](../analysis/app-parity-remaining-20261029/report.md)为准。当时的当前项目语音、单主仓库迁移等范围已由上文0.5契约扩展，不能继续当作本轮缺项；独立JS构建、跨平台和第一方服务仍按最新独立清单区分。

## 0.3.0 App 对齐批次（历史）

0.3.0本地对齐批次已完成统一来源构建、54组Web地图分段验证、打包及实际安装路径最小PATH Electron验收；0.2.0是已验证的回退包。当前契约集中在[app-parity.md](app-parity.md)，分批状态见[计划](plans/app-parity-20261029.md)，交付身份/最终结论由[实施报告](../analysis/app-parity-20261029/report.md)维护。下文旧批次“未实现/未验证”描述保留历史日期，不能覆盖当前源码，也不能反向证明0.3已交付。

后续[0.3.0剩余功能复审](../analysis/codex-gap-0.3-20261029/report.md)已重新核对相同安装/源码身份和原版字节：多目录项目、本地环境动作、产物深度编辑、快捷窗口、屏幕/语音联动及跨主机handoff仍有本地开发工作。该复审区分已确认缺口、当前支持边界和外部服务/现场验收，不把本批完成解释为完整App等价。

本批已实现并有相应聚焦证据：最多四内容区域/稳定控制器、显式模型语义能力矩阵、持续本机分段语音与短时效授权画面引用、真实MV3单标签桥、原生公式计算与结构化Office编辑、Tectonic离线编译、可选真实Office版式、私有版本历史、受审核插件来源与未知安装恢复，以及默认官方JS客户端/可信已安装helper和同root-run原生Node/CUA。具体范围和测试区分见契约及[testing.md](testing.md)，不把有限函数/格式支持称作任意生态兼容。

必须区分三类剩余：

- **本批完成**：Node4项、真实quota race、类型化模型产物3项、同机共享CRDT3项及真实双页已通过；完整默认Rust310、额外原生依赖8、协议15、Web54组分段、browser7和状态/桌面/语音42项通过。新0.3包与实际安装/回退身份均已验收。首次Web整入口的fixture准备失败已保留并按真实UI恢复跟随后定向复验；不写成单次54组命令成功。
- **明确实现边界**：四区与唯一文件控制器并非无限独立编辑器；Node原生heap仅同root-run，跨run只支持显式序列化；有限表格函数/Office结构不等于完整Excel/任意Office版式编辑；TeX通用cache不覆盖所有包/字体；独立Git压缩包不证明Git对象SHA；npm精确版本/tag不覆盖任意范围/市场；单标签扩展不提供任意插件设备权限；Linux/Windows原生受限编译/渲染执行器尚未实现。需扩展这些范围时继续开发，不能用账号或硬件条件搪塞。
- **真实外部依赖/现场验收**：官方私有云账号/分享/额度/Space/Sites及第一方索引/发布服务、实际供应商模型/Realtime与语音质量、物理麦克风/TCC、真实SSH目标、Developer ID/公证凭据及线上feed。自建sandbox V8还需真正完整Xcode或匹配发行制品；它不再阻塞已实际通过的默认安装helper客户端。其它平台的代码实现和其目标主机执行验证分别记录。

用户指定沿用现有模型配置，真实能力请求只由用户明确检查触发；远程新主机默认SSH。没有调用付费供应商来替代假服务测试，也未触碰用户远程主机/私钥。持续本机分段语音不冒充供应商认证Realtime；run_js没有堆/OS内存硬限制的承诺。

精确的服务依赖和本地支持边界集中维护在[external-dependencies.md](../analysis/app-parity-20261029/external-dependencies.md)。

Baseline: openai/codex `c3d3b142d10f4316b46e35aad7e5317e7e506cb7`, and the
current LangGraph workbench's runtime, recovery, quality and integration contracts.
All new implementation lives in this fork. The reference project stays untouched.

## Sequence

1. Embed the official kernel in a Rust host; port the React UI and API contracts.
2. Implement provider configuration and Responses/Chat compatibility, without
   requiring an OpenAI account.
3. Port workspace tools, approvals, PTC, safe edits and objective check evidence.
4. Port persistent runs, reconnect, cancellation, unknown-outcome recovery,
   acceptance, goals and bounded child tasks.
5. Port projects/worktrees, skills/plugins/MCP, scheduled tasks and memories.
6. Verify contracts with fake models, filesystem/sandbox tests and UI integration.
7. Add upstream synchronization and reproducible build/distribution commands.

## Acceptance boundaries

- No runtime import from the reference repository and no reference data writes.
- Browser disconnect is independent of run cancellation.
- One active run per conversation; configuration changes are rejected while busy.
- All tools, including PTC nested calls, cross the same policy and evidence boundary.
- Native kernel agents inherit the host tool ceiling; all host mutations still require the current run policy and approval.
- Edits validate the observed version and restoration rejects later modifications.
- Unknown external effects are never blindly replayed and block completion.
- Finishing a model turn is distinct from passing objective acceptance.
- Old data imports are explicit, and a source database is never opened for writing.
- Upstream source and local extension differences remain reviewable.

Implementation and evidence status is maintained alongside the runtime and tests.

Capability convergence is staged in [kernel-capability-convergence.md](plans/kernel-capability-convergence.md).
The first batch replaces project Skills discovery and frontmatter parsing with
official implementations behind Workbench's project/size/authorization boundary;
saved import/plugin records and the native/PTC evidence path remain compatible.
Runtime semantics and the focused verification map are in runtime.md/testing.md.
Plugin/MCP transport now uses the official RMCP client and plugin metadata parser,
with host authority, approval, evidence and budget preserved. A bounded HTTP
stream constructor is tracked as an exact compatibility patch; see the plan and
MCP convergence report for current validation and limits. Batch 3 now adapts
official local file reads/deletion/directory creation and one shared official
command/sandbox executor. Exact text patches, atomic replacement, rename,
observed versions/restore, authorization/approval, evidence and budgets stay
host-owned. Positive/negative macOS execution and timeout/signal cleanup are
covered by focused tests; see the execution convergence report. This adds no
upstream patch or dependency. The later remaining-capability batch connects official skill selection/injection
and controlled package/configuration lifecycle; current boundaries are in runtime.md.

Todo/用户提问进一步收敛到内核实际 `update_plan` / `request_user_input` handler，
宿主通过生命周期和事件保留原 Todo/interaction 持久化、问答 UI、审批隔离、证据
与共享预算。PTC/旧名和纯文本提问仍是兼容适配；官方同步提问要求非空选项。
native 宿主限制失败暂停当前运行，不宣称与兼容 dispatch 的可恢复错误完全等价。
本批验证计划与报告见 `plans/todo-question-convergence-20261020.md`，当前协议及
测试选择以 runtime.md/testing.md 为准。

Official local memory P0/P1 adds typed opt-in settings, persistent chat use/version
bindings and the official read extension, separate from existing sourced project
facts. The read path permits only list/read/search, with scoped Chat namespace
adaptation and structured citation evidence. P2 adds truthful nexus writer eligibility,
independent background extraction/consolidation with bounded budgets, cancellation
and official reset. Focused pipeline verification passes, including actual native
consolidation writes and next-chat reads. P3 implements the statically evidenced
Settings/Personalization/slash/reset UI and connected general preferences; browser
regressions pass. Original runtime pixel comparison, real-provider learning quality
and installed rollout require their own verification. See runtime.md for the current API/semantics and
testing.md for verification; do not equate this with automatic learning parity.

Session protocol/state convergence now uses version-matched official wire types,
validates native identity before id-only resume, and serves native metadata/list/
turn pagination through controlled read-only connections. Host UI/audit/approval/
budget/unknown-effect authority stays separate; no automatic history rewrite or
replay. See `plans/session-convergence-20261020.md` and its report for validation.
User-facing fork, context rewind and worktree handoff now use official bounded
thread forks and WorktreeManager behind reviewed previews and durable operation
journals. Original history/audit/usage stay intact; ambiguous operations block
replay and require manual investigation. Current Legacy history is not rewritten
through the paginated-only thread/revert API. See
`plans/development-workflow-20261020.md`; runtime/testing docs define the contract.

## Current delivery

The current source runs conversations through Electron -> Rust policy/data
adapter -> owned official stdio app-server -> Codex core. The source plan is
`plans/app-server-migration-20261020.md`, with full Workbench regression evidence
in `../analysis/app-server-migration-20261020/report.md`; the installed application remains the
previous verified delivery until separately packaged and installed. Background
local-memory writing retains its existing host-scheduled official API because the
public app-server has no corresponding manual writer RPC.

The supervised app-server host, TypeScript workbench, provider boundary, filesystem
tools, PTC, approvals, persistence, recovery, acceptance/review, goals, child
lifecycle, projects/worktrees, MCP/plugins/skills, jobs, schedules and sourced
memories are implemented. Current behavior is documented in `runtime.md` and
the checks in `testing.md`; passing builds alone are not the migration gate.

The first browser phase adds a workbench-owned TypeScript/Playwright service,
typed tools and an embedded-kernel native/PTC form loop. Real-browser tests use
temporary local pages and deterministic models; cancellation preserves unknown
effects and stops late submissions. Runtime and evidence boundaries are in
`runtime.md` and `testing.md`.

The latest official baseline was fetched and merged while the workbench remained
an extension crate. No official kernel source patch is required for own models.

An Electron desktop host now reuses the React UI and owns a private Rust backend,
with a stable app origin, scoped native directory bridge and bundled browser
runtime. Deployment/data binding details are in `desktop.md`; packaged execution
and lifecycle evidence are tracked in `testing.md`. Browser display remains the
Web panel, not a native WebContentsView.

Developer panels add versioned editing, whole-file/hunk Git staging, merge-base branch
and first-parent commit comparisons, persisted read-only GitHub PR snapshots and scoped
inline review comments. Native/PTC Agents can read current-chat user PTY output and
Git review sources through bounded read-only tools through the app-server adapter.
Runtime boundaries and focused validation are in `runtime.md` and `testing.md`.

Interactive task support adds native turn steering, a durable per-thread queue,
background chat switching, seq-based automatic reconnection, and persistent editor/
composer drafts. Queue failures/restarts pause rather than replay, and desktop quit
flushes drafts before stopping the owned backend. Contracts and focused evidence
are in `runtime.md` and `testing.md`.

macOS14+ native application tools now use a workbench-owned Swift helper with
temporary per-chat and persistent application grants, window/AX/JPEG snapshots, approved fixed input,
global run leasing and durable unknown-input suspension. Native/PTC image and
approval paths pass deterministic model/driver checks. The installed app has
captured a real QQ window after OS permission repair. A separate native Cocoa
fixture verifies mouse buttons/multi-click, Unicode/multiline text, shortcuts,
drag endpoints and interrupted-input cleanup; minimized-window restoration
remains unverified. Snapshot validity now checks observed
input/content/window state rather than a fixed thirty-second timer.
Allowed apps reuse their access decision without per-action prompts; persistent
grants survive restart and can be revoked from the desktop panel.

## Remaining validation and limits

结构化附件第一阶段已接入PNG/JPEG和UTF-8文本不可变快照，复用developer scope、
官方typed image、现有队列和草稿。当前边界以runtime.md的“结构化附件”为准；PDF/Office
解析、富产物编辑和安装版发布仍是后续工作。验证入口见testing.md，本轮证据另行记录。

- Native drag and modifier shortcuts now pass controlled-window acceptance.
  A candidate independent AppKit cursor and PID-directed event delivery now
  replace global HID posting, with guarded private window-local metadata.
  Sixteen source-helper pointer-isolation checks pass, including simultaneous
  synthetic system mouse movement and SIGTERM/EOF cleanup. The candidate is
  installed; both actual OS privileges and automatic permission-page transitions
  passed on 2026-10-15. The actual installed helper also passed all sixteen
  controlled pointer-isolation checks, including synthetic competing mouse
  movement and SIGTERM/EOF release. Evidence and earlier interrupted attempts:
  `../analysis/automatic-permissions-20261015/report.md`.
  Follow-up actual QQ checks pass click, Unicode text, modifier shortcuts and
  text-selection drag with independent system-pointer samples. QQ title-bar
  window movement remains unverified/failed in the tested mode, and its search
  label is absent from the helper AX projection; coordinate acceptance is not
  AX-index acceptance. See `../analysis/qq-input-20261015/report.md`.
  Official unified cua_repl, clipboard paste/formatting,
  all-app/layout compatibility and non-macOS native drivers are not implemented
  or not verified. This is functional reconstruction, not recovered full native code.

- No paid/live model evaluation was performed. Each real provider must pass the
  function-calling and protocol checks; text is the default, image support is explicit.
- Browser screenshots now reach native/PTC Chat and Responses as typed image content when
  supports_images is explicitly enabled; multi-tab sessions and approved project file uploads
  use the same embedded tool boundary. Real visual comprehension/provider compatibility is
  not validated by deterministic fixture requests.
- iframe workflows, downloads, persistent sign-ins, external browser attachment,
  audio transport and native desktop browser
  views are not implemented. The Web panel previews and controls the same page only
  while the model is idle; it does not pause an active model and preserve the page.
  Standalone browser service requires Node.js and installed Chromium; desktop packages
  bundle their browser runtime as documented in desktop.md.
- Review refinement, native agent cold follow-up, scheduler restart, service
  port binding, interrupted rollout resumption and worktree initialization have
  implementation paths, but not all have dedicated end-to-end regression tests.
- macOS arm64 is the verified host. Linux/Windows packaging and sandbox behavior
  have not been verified on those hosts; Linux service ingress is not forwarded.
- Legacy LangGraph databases/checkpoints and secret configurations are not
  automatically imported. Existing state remains in the original project.
- General semantic/vector memory retrieval, arbitrary Python PTC execution,
  image generation/editing tools and every toolchain's global cache are outside the declared
  current runtime. PTC is a constrained Rust interpreter and memory retrieval is
  project-scoped keyword retrieval.

Keep these limits explicit when deciding to switch business traffic. The old
workbench remains available until the real-model and business-task evaluation
meets the user's requirements.


### 2026-10-15 P0/P1 壳层切片

固定参考 Codex 26.1007.71326 / build20398；原 ASAR 和 helper 摘要、逐范围字节证据、
REA 结果及安装验收在 ../analysis/p0-p1-20261015/。已建立可验证的 source/build/installed
身份和共享 content/bottom 控制域，接入真实终端及文件/评审/浏览器适配器；原生桌面
保留现接入。状态、生命周期和验证入口分别以 runtime.md/testing.md/desktop.md 为准。

不将此次切片标为全部原版 UI 已还原：原版运行画面、账户开关、全局 rail/导航显示、
命令快捷键和多内容同时分屏仍需独立证据/验收；P2/P3 内容内部结构没有借壳层迁移
重做。客户端 xterm 选区/滚动位置没有跨重挂载保持。稳定 Developer ID 与 TCC 连续性
仍是独立交付依赖；主程序 ad-hoc 重签后需要实读权限状态，不能复制勾选状态推定成功。

### 2026-10-15 导航与布局继续取证

同一原版安装包已补导航分支、全局入口、Contextual Customize、侧栏宽度与标题栏
证据；实现采用现有现代分支，原版账号实际门控仍未知。证据及逐项变更位于
`../analysis/navigation-layout-20261015/`。不将此标记为全部 UI 等同：原版运行画面、
账户偏好/混合手动排序协议、任务上下文与已安装插件详情导航、独立轨迹和模型徽标
的对应位置仍未完整复原；保留真实本地能力，不添加虚构云账户/入口。

### Native delegation migration

Workbench `subagent*` tools and the child-run scheduler are removed. Delegation,
full-history forks, messaging, waiting and interruption now use the official
Codex V2 controller in the supervised app-server. The host bridges tools/events, approvals and shared
run accounting. The narrow ToolPolicy/dynamic-tool inheritance patch is recorded
in upstream-patches/native-agent-host-policy.patch and checked by verify.sh.
Current protocol, compatibility and historical-data boundaries are in runtime.md;
focused fake-provider checks are in testing.md. No paid-model quality or installed
application acceptance is implied by source integration tests.

MCP elicitation继续复用官方RMCP和已有提问/审批样式，接入HTTP/stdio扁平类型表单、
URL确认、回复/拒绝/取消、截止清理和刷新草稿恢复。现代input_required使用一次性续传，
不放宽原操作重放保护。实现计划见[本批计划](plans/mcp-elicitation.md)；当前边界与API以
runtime.md为准，验证见testing.md。本批不含嵌套/秘密字段或原生签名验证挑战。

本批验收：192项工作台Rust通过，26组Web覆盖通过（最终runner会话等待基线修正后分段
收束），Clippy/格式/无默认特性编译与开发构建通过；细节及保留的失败证据见
[elicitation报告](../analysis/mcp-elicitation-20261027/report.md)。未替换安装版。

### 插件 Apps/hooks 受控切片（2026-10-27）

差距清单第3项接入了MCP App资源/隔离内容面板、App-only工具和独立受控操作，以及
项目内容信任下的官方同步MCP PreToolUse/PostToolUse hooks。正常、审批、取消、截止、
刷新/冷恢复和不重放沿用宿主路径。准确契约以runtime.md为准，计划见
[plugin-apps-hooks.md](plans/plugin-apps-hooks.md)。

本切片不表示第3项全部完成：agent/prompt/异步hook、全部内核事件、网络/
设备App权限、任意资源及通用DOM状态恢复仍待后续；同步命令hook与App消息/上下文
在下面的续批接入。
没有放开对话原生plugins/plugin_hooks/remote_plugin或新增上游补丁。

本批验收：201项工作台Rust、27组Web单次全集、11项shell状态、4项桌面单测和真实
Electron生命周期通过；Clippy/格式/无默认特性编译、限定上游边界及开发构建通过。
修正并复测了App初显布局，详见[Apps/hooks报告](../analysis/plugin-apps-hooks-20261027/report.md)。
开发构建已更新，未替换安装版；未重复未改动的writer/Swift驱动、安装签名和跨平台全集。

### 命令hooks与App上下文续批（2026-10-27）

同步PreToolUse/PostToolUse命令handler经内容信任后仍走宿主逐次审批、项目OS沙箱、
取消和证据，不启用官方engine的直接进程路径。App的ui/update-model-context经审批
替换保存的后续上下文，ui/message经审批启动官方聊天；支持刷新挂接、取消、截止、
撤权和冷回执恢复，未知投递不重发。准确范围以runtime.md为准，执行计划及验收记录
见[plugin-command-context.md](plans/plugin-command-context.md)。

最终验收：206项Rust单次全集（test-threads=4）、27组Web单次全集、11项shell状态、
4项桌面单测及真实Electron通过；Clippy、格式、无默认特性、上游边界和开发构建通过。
还验证了stdin临时目录符号链接拒绝、App等待期间普通用户队列不继承操作类型。
完整日志及此前失败见[命令/context报告](../analysis/plugin-command-context-20261027/report.md)。
开发Rust/Web已更新，安装版未替换；未重跑未改动的writer、Swift/TCC与发行全集。


### 提交与结束同步 hooks（2026-10-27）

续补UserPromptSubmit/Stop，普通首发、队列下一轮和已批准App消息沿用官方解析器及
宿主MCP/命令执行、逐次审批、共享预算、证据和阶段回执。刷新挂接已有审批，冷恢复
中断回执且不重放。Stop最多要求一次修订；每次Stop执行后都重新验收，包括检查通过
但修改工作区的情况，重复阻止暂停。准确边界见runtime.md及
[本批计划](plans/plugin-lifecycle-hooks.md)。

最终单次210项Rust、28组Web、11项状态、4项桌面单测和真实Electron通过，Clippy、
格式、无默认特性、上游边界和开发构建通过。修正macOS系统shell选择目录的只读
启动及官方Blocked的原因回传。早期宿主启动截止在相同二进制下原样隔离重验通过；
最终使用已准备产物顺序跑完整门禁，保留原截止和断言，不宣称冷启动性能通过。
日志、构建摘要及限制见[生命周期hooks报告](../analysis/plugin-lifecycle-hooks-20261027/report.md)。

第3项仍未全部完成：异步/prompt/agent handlers、其余原生事件和App网络/设备权限
继续待补。开发Rust/Web已更新，安装版未替换；未重跑未改动的writer/Swift/TCC和发行全集。


### 异步命令 hooks（2026-10-27）

当前四类事件的command处理器可配置async:true，复用官方schema/匹配/事件输入和
宿主审批、OS沙箱、预算、互斥、取消及证据链。回执先原子登记，模型和只读操作可
继续；最终验收、终态和队列推进前收束全部后台任务并关闭迟到登记入口。后台输出
不反向阻止原输入或触发修订。单项取消、超时、撤权及共享预算会清理进程，刷新复用
原PID/审批；冷回执中断并保存unknown，不自动重放。详细契约以runtime.md为准，见
[本批计划](plans/plugin-async-command-hooks.md)。

最终单次214项Rust、29组Web、11项状态、4项桌面单测及实际Electron通过；Clippy、
格式、无默认特性、上游边界和开发构建通过。另验证同运行失败不会被后续成功清除、
原2秒内等待有效PID、模型回答后取消整轮的终态，以及异步Stop修改文件后重新验收。
日志、截图、构建摘要及早期失败见
[异步hooks报告](../analysis/plugin-async-hooks-20261027/report.md)。

此切片不表示第3项全部完成：异步MCP、prompt/agent处理器、其他事件、自动向后续
模型注入异步结果、长期脱离运行的后台任务及App网络/设备仍待补。未重复未改动的
writer/Swift/TCC及发行全集；未调用付费模型，开发Rust/Web已更新，安装版未替换。


### Prompt / agent hooks（2026-10-28）

本批在当前四事件内增加宿主同步模型处理器，复用官方匹配/结果解释、逐次审批、
模型传输、Token预留、父预算及工具证据。prompt检查独立事件；agent通过临时官方
app-server执行只读项目检查，保持主聊天绑定，禁用嵌套hooks、写入、协作和连接。
原子回执保证已完成复用、未确认禁止重发；取消/截止/撤权等待进程退出，刷新恢复
审批和证据，冷回执记中断。契约见[runtime.md](runtime.md)，验证见
[testing.md](testing.md)和[本批报告](../analysis/plugin-model-hooks-20261028/report.md)。

仍未完成第3项全部能力：异步模型/MCP、其余原生事件、后台结果自动注入、脱离运行
长期存活的任务及App网络/设备权限仍待补。未开启正常聊天的原生任意插件，也未新增
上游hook补丁。开发产物更新，安装版保持原样。

最终218项Rust、30组Web、11项状态、4项桌面单测及实际Electron通过；Clippy、格式、
无默认特性、限定上游边界及构建通过。先预构建并启动产物预检，再串行执行全集；
首次macOS加载延迟的失败/采样保留，不作为首次加载性能通过的证据。


### 异步 MCP hooks（2026-10-28）

当前四事件的mcp_tool支持async:true/false，复用已有异步命令任务注册表、官方参数
展开、真实连接/工具权限、审批、父预算和证据，未增加传输/调度器或上游hook补丁。
后台结果只留证，终态/队列前收束；取消/截止等待连接清理，未知远端副作用按真实
external工具名核对，不假定撤销或自动重发。刷新保留任务/审批，冷回执中断不重放。
修复提交阶段后台只读MCP误触发原生聊天记忆绑定，保持同步MCP原有污染隔离。

本批4项专项与共享Apps/hooks 30项、最终31组Web、11项状态、4项桌面单测和实际
Electron通过。完整Rust包221通过、1项既有附件宿主首发15秒截止失败，独立复验仍
复现，包级门禁尚未全绿；不放宽原截止/断言。格式、Clippy、无默认特性、限定上游
边界和构建通过。契约见[runtime.md](runtime.md)，检查见[testing.md](testing.md)，
结果及加载限制见[本批报告](../analysis/async-mcp-hooks-20261028/report.md)。

仍待补：异步模型handlers、其余原生事件、后台结果自动注入、脱离所属运行长期任务
及App网络/设备能力。安装版未替换，未将本批视为完整插件能力或发行验收通过。


### 宿主首发门禁恢复（2026-10-28）

已关闭上一批完整Rust的宿主首发15秒截止失败。Cargo准备测试会复制宿主到新inode；
大开发镜像的符号表导致macOS首发加载延迟，预热旧副本不能证明新镜像可及时启动。
仅对Workbench包dev/test复用现有dev-small的符号裁剪，优化级、断言、release及原
Tokio/官方app-server启动链路不变。新镜像约319 MiB，实际首次就绪约5.9秒。

原附件用例未修改；新增未执行副本从spawn到真实health API及回收的15秒回归。
默认Cargo入口4线程完整223通过、0失败，1个OAuth子进程入口仍由父用例执行；
Clippy/格式/无默认特性/上游边界、原附件/模型hooks/异步MCP浏览器及实际Electron通过。
详见[首发修复报告](../analysis/host-first-start-20261028/report.md)。历史221/1日志保留，
不再把它作为当前门禁状态。该门禁恢复后才恢复后续差距清单工作。


### 异步 prompt / agent hooks（2026-10-28）

当前四事件的模型检查支持布尔async，复用既有后台注册表、官方匹配、模型执行器、
逐次审批、Token预留、父预算、只读官方agent和父子证据。模型/后台回执相互关联，
后台否定只要求整轮处理，不撤回输入、触发修订或注入模型。取消/截止/撤权及预算
耗尽等待预留、审批、子工具和agent进程收束，再推进队列；启动取消直接回收独立
只读临时会话。刷新复用原任务，冷回执中断不重放，不制造未知文件系统副作用。
契约见[runtime.md](runtime.md)，验证见[testing.md](testing.md)和
[本批报告](../analysis/plugin-async-model-hooks-20261028/report.md)。

本批新增4项多场景Rust及1组Web；完整Rust已227通过、0失败，共享Apps/hooks 34项
通过，保留原首发15秒断言；完整32组Web、11项状态、4项桌面单测和实际Electron
全部通过，格式/Clippy/无默认特性/上游边界及构建通过，本批计划已关闭。
仍待补其余原生事件、后台结果自动注入、脱离运行长期任务及App网络/设备能力；
安装版未替换，不将本项视为完整插件或发行验收通过。


### 剩余原生 hook 事件（2026-10-28）

本批接入SessionStart/End、SubagentStart/Stop、Pre/PostCompact、Interrupt、
Pre/PostModelRequest和PermissionRequest，受控配置覆盖全部14类官方事件。原生九类
事件由实际core分发，经显式thread extension宿主委托回到原命令/MCP/模型执行器，
复用现有审批、预算、后台注册表和证据；四个旧宿主阶段保持原边界。PermissionRequest
在宿主审批前执行，allow不能代替原人工批准。普通上游Hooks默认流程保留，新增接口
与SessionEnd关闭边界均纳入精确补丁校验，不开启任意插件自动发现/执行。

官方session_id是会话族，子智能体另有thread/agent身份，分别按受管登记验证。原生
回执绑定进程实例/调用序号与插件/处理器，冷恢复中断不重放；取消后只记实际终止事件，
不发起新效果。SessionEnd通过core真实shutdown触发，保持原12秒关闭总截止；
SessionEnd/Interrupt采用官方默认1秒、上限3秒。观察型输出遵守官方语义，异步输出
只留证；所有后台任务收束并重新验收后才保存终态与推进队列。当前契约见
[runtime.md](runtime.md#其余原生事件与权限请求)，验证选择见[testing.md](testing.md)。

完整Rust233通过、0失败（共享Apps/hooks 40项），保留原15秒首发断言，未执行副本
7.08秒通过。完整33组Web、11项状态、4项桌面单测及真实Electron通过；上游Hooks
182项、内核事件/证据6项及子智能体权限上限1项定向测试通过。最终原生专项6项再验
通过，包含跨会话族拒绝与终止事件短截止断言；格式/Clippy/无默认特性/精确上游边界、
开发构建及副本字节校验通过。本批计划已关闭，日志与限制见
[本批报告](../analysis/plugin-native-hook-events-20261028/report.md)。
安装版未替换；后台结果自动注入、脱离运行长期任务及App网络/设备能力仍待补。


### 原聊天定时续办（2026-10-29）

接续原差距清单第4项，在原once/cron调度器和schedule记录上增加heartbeat目标聊天、
完整编辑、权限/有限预算、通知策略及完成停止。复用官方已有会话上下文、start_run、
逐次工具审批、预算、数据库单聊天排他和队列规则；独立只读模式及原worktree绑定保留。
派发前持久认领并用原请求幂等标识启动；忙聊天/队列优先，预检后争用也保留到期槽
延后。取消收束原运行，失败/冷恢复暂停，未确认派发不重放，确认结果可核对收束。
结果、通知与认领在同一条件事务回写，旧回调不能覆盖恢复或新编辑。

界面支持创建/完整编辑草稿刷新、停止本次和结果聊天入口；通知为持久化工作台内
通知，结果按明确的精确比较策略去重，待处理通知随运行收束resolved，已读状态保留。
不引入邮件、OS通知、系统唤醒或云服务。当前契约见[runtime.md](runtime.md#原聊天定时续办)，
验证见[testing.md](testing.md#原聊天定时续办)和[本批计划](plans/thread-heartbeat-schedules.md)。

最终完整Rust240/0（新增续办6项与共享预算竞态回归1项，Apps/hooks共41项）、完整
34组Web、状态11项、桌面4项及真实Electron全部通过；Clippy/无默认特性/格式/构建、
固定副本/签名、限定上游边界及启动脚本通过。原15秒首发断言保留，最后首发用例
13.71秒通过。完整Web暴露既有模型hook父预算误记单项超时，已按绝对父预算修复，
原单项2秒/父预算3秒断言未改。早期239/0及失败探针保留，最终结果见
[本批报告](../analysis/thread-heartbeat-schedules-20261029/report.md)。本批计划已关闭，
安装版未替换；系统唤醒/OS通知、自动归档等边界按runtime.md保留。
