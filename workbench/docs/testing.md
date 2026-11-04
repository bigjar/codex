# 验证入口

2026-11-04用户提问卡片：在 `workbench/web` 运行 `npm run build && node tests/user-question-card.cjs`。独立测试使用真实React组件、受控深浅主题和合成请求，验证编号/方向键选择、明确提交、原始回答内容、多题保留、自定义回答、busy/新请求重置，以及320/430px长内容滚动和底部操作可见；`SCREENSHOT_DIR`可保存截图。测试不连接模型或读取用户资料。纯前端变更无需完整Rust/Desktop回归；构建和组件测试不能替代安装包验收。

```sh
workbench/scripts/verify.sh
```

该脚本检查上游源码边界、格式与 Clippy，运行工作台 Rust 测试，再构建并测试浏览器界面。
首次在无系统 Chrome 的机器运行需安装 Playwright Chromium：

```sh
cd workbench/web
npm ci
npx playwright install chromium
```

Linux 可用 `npx playwright install --with-deps chromium` 安装所需系统依赖。

## 按风险选择

| 风险 | 最小检查 |
| --- | --- |
| 文件、PTC、MCP、权限和证据 | `cargo test -p codex-workbench --test contracts` |
| API、插件配置、项目、worktree | `cargo test -p codex-workbench --test host_contracts` |
| 内核适配、模型、流式、审批、沙箱、子任务 | `cargo test -p codex-workbench --test embedded` |
| 界面、真实项目/聊天管理 | `npm run build && npm run test:browser` |
| 只改 UI 的某项行为 | `node tests/run.cjs thread-actions` 等指定测试 |
| 上游更新 | 完整 `verify.sh` |

Cargo 命令在 `codex-rs` 执行，npm 命令在 `workbench/web` 执行。受限磁盘或
本地开发可设置 `CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false`。
没有 embedded feature 的构建仅用于测试产品逻辑；Cargo 的 `required-features`
禁止它生成服务二进制，也不会覆盖现有的 embedded 服务。
正式启动使用 `workbench/bin/debug/codex-workbench` 的独立副本，启动前检查
`--build-info` 中的 `embedded` 标志。`test-launcher.sh` 验证缺失内核及旧版产物
会在访问数据目录前被拒绝。

## 证据范围

Rust 测试使用临时工作区和本地假 Chat/MCP 服务。embedded 测试启动实际产品二进制，
真实链接并运行官方内核，验证原生调用、PTC、Chat/Responses、流式、审批等待、沙箱、
共享子任务预算、客观验收/审查和事件回放；不替换为模拟内核。浏览器 runner 同样启动实际 Rust 产品，并使用独立
数据目录和固定模型。多数 UI 展示测试在浏览器内模拟 API；项目/聊天操作接真实 API。

构建或假模型测试通过不能证明真实模型的推理质量、所有提供商协议或跨平台沙箱兼容。
本次未调用收费服务，未运行上游整个 Codex 测试全集，因为上游内核源码未改变。
上游更新若改变核心接口或执行器，应扩大检查到相关官方测试。
