# 使用流程

从提需求到合并的完整流程。引擎是唯一调度器，桌面版和 Web 版都只是控制面板。

## 组件分工

```
GitHub issue / PR      任务队列和协作界面
        │
AgentDeck 引擎          读 WORKFLOW.md，轮询、调度、重试、建 PR
        │
coding agent CLI        在 workspace 里改代码（opencode / claude / codex）
        │
workspace + 分支        agentdeck/<issue>，提交后开 PR

AgentDeck 桌面版        本机控制台 + 钉钉/macOS 通知
AgentDeck Web           服务器常驻，浏览器访问
OpenCode                手动接管改代码（桌面版或网页版）
```

## 1. 首次准备

1. 装好引擎、agent CLI 并登录、git、GitHub Token
2. 新建项目：仓库 `owner/repo`、项目目录、基础分支、端口、Token
   - 生成 `WORKFLOW.md`（状态标签、hooks、reactions、通知、`token_rates`）
   - 自动创建状态标签
   - 用 `agentdeck validate` 校验
3. 配置通知（钉钉 webhook + 加签）
4. 可选：启动 `opencode serve`，配置 `opencode_url`

## 2. 提想法 / 需求 / Bug

在桌面版或 Web 版点「提想法」：

1. 选项目、选类型：**Bug / 需求 / 想法**（默认 Bug）
2. 写描述、选图片（多选，上传到仓库 `agentdeck-assets` 分支）
3. 「整理成 issue」：按类型生成标题和正文
   - Bug：现象、复现步骤、期望结果
   - 需求：背景、要做的事、验收标准
   - 想法：想解决什么、初步想法、待确认
4. 确认后「创建 issue」，标签自动：

| 类型 | 标签 | 引擎是否领取 |
| --- | --- | --- |
| Bug | `bug` + `status:todo` | 是 |
| 需求 | `status:todo` | 是 |
| 想法 | `idea` | 否，等人改成 `status:todo` |

类型由人决定，模型只按选定的类型写正文。没有 agent CLI 时正文退化成原文，类型仍按你选的走。

## 3. 引擎自动执行

1. 按 `query_filter` 轮询（`status:todo` 等）
2. 领取 issue → 切 `status:doing` → 建/切分支 `agentdeck/<issue>`
3. 把 issue 内容和 `comment_feed` 评论交给 agent，按 prompt 实现
4. 收尾：提交、推送、`create-pr.sh` 建 PR，标签改 `status:review`
5. 失败按策略重试；卡住升级成 `status:blocked`，出现在「需要处理」
6. 事件通过 webhook 推到桌面版 → 钉钉 / macOS 通知

## 4. 查看进度

「最近完成的运行」每行：

| 列 | 含义 |
| --- | --- |
| 结果 | 这次 run 的结果：成功 / 失败 / 已取消 / 需要人工 / 预算停止 / 额度受限 |
| 状态 | issue 当前的 GitHub 标签：待办 / 进行中 / 待评审 / 已完成 / 阻塞 |
| 用时 / Token / 花费 | 这次运行的消耗 |
| 操作 | OpenCode、提交、状态下拉 |

「结果」和「状态」是两回事：成功 + 待评审 = 跑完了等人审核；成功 + 已完成 = 已过审核。

## 5. 审核与手动收尾

- 审核通过：GitHub 合并 PR，状态改「已完成」
- 还要改：保持「待评审」，或加 `agentdeck:fix` / 评论后改回「待办」让 agent 继续

「提交」按钮：显示 `git status` 的改动列表，确认后 `git add -A` + commit + push，没有 PR 时自动建 PR。issue 正在运行时会被拒绝，避免和引擎同时操作工作区。

「状态」下拉：替换状态标签，其他标签（`bug`、`agentdeck:fix`）保留。改标签不会自动 close issue，GitHub 的 open/closed 仍然单独管理。

## 6. 手动接管（在 OpenCode 改）

1. 点「OpenCode」打开对应 workspace/会话
2. 改代码
3. 回桌面版/Web 版点「提交」推送，或让 OpenCode 里 commit/push
4. 状态改「待评审」或「已完成」

注意：

- 该 issue 正在运行时不要改，先停项目或等这一轮结束
- 暂停任务：标签改成 `status:blocked` 或去掉状态标签，引擎下一轮停掉，工作区保留
- 改成 `status:done`（终态）会触发工作区清理，确认已 push
- 未提交/未推送就重启引擎，`before_run` 可能重置分支导致改动丢失
- 彻底重置某个 issue：关闭它的 PR、删除远端分支、删除本地工作区、标签改回 `status:todo`

## 7. 跨仓库前后端协作（前端驱动）

前端仓库先动：

1. 前端 agent 实现页面，接口先用 mock/契约
2. 收尾写 `.agentdeck/api-needs.md`（接口、字段、错误码、是否可 mock）
3. 自动在后端仓库建 issue（标签 `from-frontend` + `status:todo`），贴前端 issue/分支/PR
4. 后端 agent 对比 `openapi.yaml` 和现有实现：
   - 已满足 → 评论说明，改 `status:done`，不动代码
   - 需改/新增 → 更新契约、实现、补测试、建 PR
   - 冲突或破坏性变更 → `status:blocked` 等人工裁决
5. 后端 PR 合并后，前端 issue 加 `agentdeck:fix`（或改回 `status:todo`），做第二轮联调：切真实接口、更新类型、截图验证

规则：**前端提需求，后端定契约**。`openapi.yaml` 是唯一真相，接口保持向后兼容，破坏性变更走版本或特性开关。

## 8. 环境区分

| 环境 | 用途 | 触发 |
| --- | --- | --- |
| local / dev | 本地开发和验证 | 手动启动 |
| staging / test | 联调、验收 | PR 合并自动部署 |
| production | 正式用户 | 手动审批发布 |

- agent 只访问 local/staging；生产凭证不进仓库、不进 workspace
- 前端用 `.env.*` 区分 API 地址
- issue 验收标准写清在哪个环境验证、跑什么命令

## 9. 花费估算

- 引擎按模型单价估算，价格来自 `token_rates`、下载的价格表或内置表
- 新项目模板自带默认 OpenRouter 模型的 `token_rates`；换模型要补，否则显示 `—`
- 只影响之后的运行，已完成的记录不会补算
- 单价来自 OpenRouter/LiteLLM 列表价，实际账单可能有差异

## 10. 桌面版和 Web 版

| 能力 | 桌面版 | Web 版 |
| --- | --- | --- |
| 运行 | 本机 App | 服务器常驻，浏览器访问 |
| 引擎 | 内置 sidecar | 服务器安装，服务端启动 |
| 通知 | 钉钉 + macOS 通知 | 钉钉 |
| OpenCode | 本地桌面版/终端 | `opencode serve` 网页 |
| 登录 | 不需要 | 内网可先不加，公网必须加 |

两者可以并存，但**同一个项目不要同时启动两个引擎**（端口冲突）。
