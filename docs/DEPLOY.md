# 服务器部署

把 agentdeck-web 常驻在服务器上，用浏览器访问。默认只监听 `127.0.0.1`，由 SSH 隧道或反向代理对外。

## 1. 服务器要求

- Linux（macOS 同样适用），x86_64 或 arm64
- 已安装：`agentdeck` 引擎、一个 coding agent CLI（`opencode` / `claude` / `codex`）并已登录、`git`
- 构建需要：Node 18+、Rust stable、C 编译工具（`build-essential`）

```bash
sudo apt-get update
sudo apt-get install -y git curl build-essential

# 引擎，默认装到 ~/.local/bin/agentdeck
curl -sSL https://get.xiaoguang126.com/install.sh | sh

# Node 20+ 和 Rust（已安装可跳过）
curl https://sh.rustup.rs -sSf | sh

# agent CLI 登录（按实际使用的选一个）
opencode auth login
```

确认：

```bash
agentdeck --version
git --version
```

## 2. 上传并构建

本地把项目同步到服务器（排除构建产物）：

```bash
rsync -av --exclude target --exclude node_modules --exclude frontend/dist \
  ~/Developer/agentdeck-web/ user@server:/opt/agentdeck-web/
```

服务器上：

```bash
cd /opt/agentdeck-web
cd frontend && npm install && npm run build && cd ..
cargo build --release
```

产物：

- 服务端：`target/release/agentdeck-web`
- 前端静态文件：`frontend/dist`

## 3. 启动

前台试跑：

```bash
cd /opt/agentdeck-web
HOST=127.0.0.1 PORT=8787 AGENTDECK_WEB_STATIC=/opt/agentdeck-web/frontend/dist \
  ./target/release/agentdeck-web
```

后台运行：

```bash
HOST=127.0.0.1 PORT=8787 AGENTDECK_WEB_STATIC=/opt/agentdeck-web/frontend/dist \
  nohup ./target/release/agentdeck-web > /tmp/agentdeck-web.log 2>&1 &
```

确认：

```bash
curl http://127.0.0.1:8787/api/config
```

### systemd（推荐长期运行）

`/etc/systemd/system/agentdeck-web.service`：

```ini
[Unit]
Description=AgentDeck Web
After=network.target

[Service]
User=agentdeck
WorkingDirectory=/opt/agentdeck-web
Environment=HOST=127.0.0.1
Environment=PORT=8787
Environment=AGENTDECK_WEB_STATIC=/opt/agentdeck-web/frontend/dist
Environment=PATH=/home/agentdeck/.local/bin:/usr/local/bin:/usr/bin:/bin
ExecStart=/opt/agentdeck-web/target/release/agentdeck-web
Restart=always

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now agentdeck-web
sudo systemctl status agentdeck-web
```

## 4. 访问

### 内网 / 本机（推荐先这样）

SSH 隧道，不开放任何端口：

```bash
ssh -L 8787:127.0.0.1:8787 user@server
# 浏览器打开 http://127.0.0.1:8787
```

### 公网

用 Caddy 反向代理，并**必须**加登录：

```caddyfile
agentdeck.example.com {
    basic_auth {
        admin $2a$14$REPLACE_WITH_HASH
    }
    reverse_proxy 127.0.0.1:8787
}
```

```bash
caddy hash-password --plaintext 'your-password'
```

- 云安全组只开放 443（和限制来源 IP 的 SSH），不要直接暴露 8787
- 团队多人用可以换成 oauth2-proxy 接 GitHub/Google 登录
- 示例见 `deploy/Caddyfile.example`

## 5. 配置

配置文件：

- macOS：`~/Library/Application Support/agentdeck-web/config.json`
- Linux：`~/.config/agentdeck-web/config.json`

首次启动如果不存在，会尝试沿用桌面版的 `agentdeck` 配置。主要字段：

| 字段 | 说明 |
| --- | --- |
| `projects` | 项目列表（WORKFLOW.md、端口、.env、仓库、基础分支） |
| `engine_path` | 引擎路径，留空则在常见位置查找 |
| `github_token` | 新建项目时填的 token |
| `opencode_url` | `opencode serve` 地址，默认 `http://127.0.0.1:49374` |
| `dingtalk` | 钉钉机器人配置 |

环境变量：

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `HOST` | `127.0.0.1` | 监听地址 |
| `PORT` | `8787` | 监听端口 |
| `AGENTDECK_WEB_STATIC` | `frontend/dist` | 前端静态目录 |

在浏览器里新建或导入项目时，目录、`WORKFLOW.md`、`.env` 都必须是**服务器上的绝对路径**。

## 6. OpenCode Web（可选）

「OpenCode」按钮打开的是 `opencode_url` 指向的地址，需要先在服务器上起 OpenCode 服务：

```bash
opencode serve --hostname 127.0.0.1 --port 4096
```

systemd 示例 `/etc/systemd/system/opencode.service`：

```ini
[Unit]
Description=OpenCode server
After=network.target

[Service]
User=agentdeck
WorkingDirectory=/home/agentdeck
ExecStart=/home/agentdeck/.opencode/bin/opencode serve --hostname 127.0.0.1 --port 4096
Restart=always

[Install]
WantedBy=multi-user.target
```

浏览器第一次访问需要配对：

```bash
opencode pair
```

把打印的配对链接粘贴到 OpenCode 网页里。链接是一次性的，不要外传。服务在服务器上时，把 4096 一并做隧道或反代：

```bash
ssh -L 8787:127.0.0.1:8787 -L 4096:127.0.0.1:4096 user@server
```

OpenCode 和 agentdeck-web 要用**同一个用户**运行，才能共享会话和登录态。

## 7. 更新

```bash
cd /opt/agentdeck-web
# 同步新代码
cd frontend && npm install && npm run build && cd ..
cargo build --release
sudo systemctl restart agentdeck-web
```

引擎单独更新用安装脚本，重启 agentdeck-web 后会使用新二进制。

## 8. 备份

需要持久化和备份的目录：

- `~/.config/agentdeck-web/`（配置）
- `~/AgentDeck/`（项目目录、workspace、引擎数据库 `.agentdeck.db`）
- `~/.local/share/opencode/`（OpenCode 会话和登录态）
- `~/.local/bin/agentdeck`（引擎二进制）

## 9. 常见问题

**端口被占用**

```bash
lsof -nP -iTCP:8787 -sTCP:LISTEN
```

多半是上次的进程还在（`Ctrl+Z` 会挂起但保留端口），`kill` 掉再启动。换端口用 `PORT=8788`，注意前端 dev 代理也要同步改。

**OpenCode 打不开**

- 确认 `curl -I http://127.0.0.1:49374` 有响应
- 服务器部署时 `opencode_url` 不能填 `127.0.0.1`（那是浏览器自己的机器），要填隧道或反代后的地址
- 第一次需要 `opencode pair` 的配对链接

**配置改了不生效**

配置文件在服务端，改完重启 `agentdeck-web`；`WORKFLOW.md` 的改动引擎会热加载，不需要重启。

**花费显示 `—`**

模型没有匹配到价格。在 `WORKFLOW.md` 的 `token_rates` 里补该模型单价（USD / 百万 token）。
