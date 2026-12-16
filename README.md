# agentdeck-web

把 AgentDeck 放到服务器上常驻运行，用浏览器访问。和桌面版并存：桌面版继续在本机用，这个项目面向「挂在服务器一直跑」。

## 组成

```
src/              Rust 服务端（axum）
  main.rs         路由和 HTTP 处理
  supervisor.rs   启动/停止引擎、抓日志
  issues.rs       提 issue、改状态、提交推送
  config.rs       配置读写
frontend/         React + TypeScript（从桌面版复制改造）
deploy/           Docker / Caddy 示例
```

服务端通过 HTTP 调引擎的 `/api/v1/*`，通过 GitHub API 处理 issue，通过 `git` 在 workspace 里提交推送。引擎仍然是 `agentdeck` 二进制，不 fork。

## 本地运行

需要：Rust、Node 18+、`agentdeck` 在 PATH（或配置 `engine_path`）、git。

```bash
# 1. 构建前端
cd frontend && npm install && npm run build && cd ..

# 2. 启动服务端（默认 127.0.0.1:8787，托管 frontend/dist）
cargo run
```

打开 http://127.0.0.1:8787 。

前端开发时用两个终端：

```bash
cargo run                 # 8787
cd frontend && npm run dev  # 5173，/api 代理到 8787
```

## 配置

配置文件在 `~/Library/Application Support/agentdeck-web/config.json`（Linux 为 `~/.config/agentdeck-web/config.json`）。首次启动时如果没有，会尝试沿用桌面版的 `agentdeck` 配置。

主要字段：

- `projects`：项目列表（WORKFLOW.md 路径、端口、.env、仓库、基础分支）
- `engine_path`：引擎路径，留空则在常见位置查找
- `github_token`：新建项目时填的 token
- `opencode_url`：`opencode serve` 的地址，默认 `http://127.0.0.1:49374`
- `dingtalk`：钉钉机器人

环境变量：

- `PORT`（默认 8787）、`HOST`（默认 127.0.0.1）
- `AGENTDECK_WEB_STATIC`：前端静态目录，默认 `frontend/dist`

## 功能

- 项目管理：新建（生成 WORKFLOW.md、建标签、校验）、导入已有、改端口/模型/状态标签
- 启动 / 停止 / 重启引擎，实时日志（SSE）
- 会话、重试、等待领取、需要处理、最近完成的运行、token 和花费
- 提 issue（Bug / 需求 / 想法），图片上传到仓库的 `agentdeck-assets` 分支
- 修改 issue 状态标签、提交并推送 workspace 改动
- 跳转 OpenCode Web（`opencode serve`）

生成的 `WORKFLOW.md` 里，git 凭据和 `create-pr.sh` 会优先读取 `~/.config/github-apps/installation-token`（GitHub App 安装令牌，可由定时任务刷新），文件不存在时回退到环境变量 `AGENTDECK_GITHUB_TOKEN`。这样 App token 轮换不需要重启引擎。

## 已知限制

- 默认没有登录鉴权；设置 `AGENTDECK_WEB_USER` / `AGENTDECK_WEB_PASSWORD` 可启用 Basic Auth，公网访问前必须加认证（或走反代，见 `docs/DEPLOY.md`）
- 不内嵌引擎看板，会话、日志、花费由本项目界面展示
- 钉钉 relay 监听 `relay_port`（默认 7679），需要在设置里启用钉钉推送并配置 webhook
- OpenCode 按钮打开配置的地址，不拼接具体会话链接
- 不做系统级通知（macOS 通知只在桌面版）

## 部署

见 `deploy/`：

- `Dockerfile`：构建前端和 Rust 服务端，运行在 Debian slim
- `docker-compose.yml`：服务端 + 数据卷，引擎二进制和 agent CLI 需要在镜像或容器内准备
- `Caddyfile.example`：反向代理 + Basic Auth 示例

详细的服务器部署步骤见 [`docs/DEPLOY.md`](docs/DEPLOY.md)，完整使用流程见 [`docs/USAGE.md`](docs/USAGE.md)。

服务器上还需要：

- 安装 `agentdeck` 引擎（或挂载已有二进制）
- 安装并登录 agent CLI（`claude` / `codex` / `opencode`）
- 持久化 workspace、数据库和配置
- 如果要从公网访问，**先加登录和 HTTPS 再开放**；内网使用也建议只监听 `127.0.0.1` 并由反代对外

## 和桌面版的区别

| 能力 | 桌面版 | Web 版 |
| --- | --- | --- |
| 运行 | 本机 Tauri App | 服务器常驻，浏览器访问 |
| 引擎 | 内置 sidecar | 服务器上安装，服务端启动 |
| 通知 | 钉钉 + macOS 通知 | 钉钉 |
| OpenCode | 本地桌面版/终端 | `opencode serve` 的网页 |
| 登录 | 不需要 | 内网可先不加，公网必须加 |

桌面版和 Web 版各自维护，引擎是唯一调度器。
