# Codex 工作台

这是位于 Codex fork 内的 Rust + TypeScript 工作台。一个 Rust 主程序直接链接官方
Codex agent 内核，并提供 HTTP API 和 React 界面。PTC 由 Rust 解析与解释，不运行
Python；启动时不需要另一个 `codex app-server`。

官方源码基线记录在 [upstream.lock](upstream.lock)。工作台实现位于
`codex-rs/workbench` 和 `workbench`，未修改官方内核源码。原 LangGraph 项目和数据
保持独立；本工作台不读取它的密钥或数据库。

## 启动

需要仓库指定的 Rust 工具链、Node.js 22.12 或更新版本，以及 Git。

```sh
cd /Users/wangjie/Documents/code/codex
workbench/scripts/build.sh
workbench/scripts/start.sh
```

打开 http://127.0.0.1:8001 。在模型设置中填写自己的模型名称、API 地址和协议。
支持 OpenAI 兼容 Chat Completions 和 Responses；使用自己的 API Key，不要求
OpenAI/ChatGPT 账户。无认证的本地服务可留空 Key。模型必须支持函数工具调用；
Responses 服务必须提供兼容 SSE 事件。Chat 可选择流式输出。

默认项目是本 fork，也可通过界面打开其他目录。开发界面运行
`cd workbench/web && npm run dev`，端口为 5175，代理 Rust API 8001。
数据保存在 `workbench/data`，启动参数 `--data`、`--workspace`、`--web`、`--port`
可以修改这些位置。不要让两个进程共用同一个数据目录。
构建脚本将带内核的程序发布到 `workbench/bin/debug`（或 `release`），启动脚本
使用该副本并检查内核标志，开发测试不会覆盖正在交付的产物。可使用
`WORKBENCH_BIN=/绝对路径/codex-workbench workbench/scripts/start.sh` 选择其他已校验的构建。

## 当前功能

- 原生工具调用和 PTC；文件读写、版本校验、恢复、搜索、Git、测试和命令沙箱。
- 审批与用户提问、Todo、持续目标、Token/时间预算、停滞检测、客观验收与审查。
- 持久化对话、运行记录、事件重连、取消、恢复和未知副作用核对。
- 有限权限的同步/异步子任务、交接、后续任务、共享预算和父任务取消。
- 项目管理、Git worktree 预览/初始化/合入、后台进程、定时只读任务。
- Skills、声明式插件、HTTP MCP、项目覆盖设置及有来源的项目记忆。

实现与验证范围见 [runtime.md](docs/runtime.md)、[testing.md](docs/testing.md) 和
[migration.md](docs/migration.md)。测试使用本地假模型，未替你调用付费模型；换用
真实提供商后的质量与协议兼容性需要按该服务验证。旧 LangGraph 历史不会自动导入。

## 更新官方内核

```sh
workbench/scripts/sync-upstream.sh status
workbench/scripts/sync-upstream.sh merge
```

`status` 仅拉取并显示版本。`merge` 在当前产品分支合并上游，要求先提交本地改动；
随后编译并运行工作台测试，成功后提交同步记录。冲突或验证失败时保留合并状态，
修复后再验证，不自动丢弃本地工作。内核 API 适配集中在
`codex-rs/workbench/src/runtime/embedded.rs`。

官方没有承诺 Rust 内部 API 永远兼容。可以持续跟进上游，但不能保证每次更新
无需适配；本方案通过源码边界和回归检查控制这个问题。

## 打包

```sh
workbench/scripts/package.sh release
```

产物位于 `workbench/dist`，包含链接内核的原生程序、静态界面和启动脚本。
仅启动工作台无需 Rust、Node 或 Python；执行项目检查仍需对应的项目工具链。
使用相同操作系统与 CPU 架构的包。解压后可运行 `./start.sh --workspace /你的项目路径`。
当前验证平台是 macOS arm64；其他平台的打包与沙箱行为需单独验证。
