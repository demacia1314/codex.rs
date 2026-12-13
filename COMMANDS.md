# codex.rs 命令与兼容性

2026-12-13 · Windows x64 · codex.rs 0.2.0 · 本机 Codex CLI 0.177.1

按[桌面端](https://learn.chatgpt.com/docs/reference/slash-commands)、[CLI](https://learn.chatgpt.com/docs/developer-commands?surface=cli) 和 [IDE](https://learn.chatgpt.com/docs/developer-commands?surface=ide) 的公开列表合并去重，含别名共 73 个命令名。菜单中另有 `/cli` 和 `/terminal`。不同版本、平台和账号可用的命令有差异。菜单测试检查这些名称能被找到且没有重复。

| 处理方式 | 数量 | 操作 |
| --- | ---: | --- |
| Rust 客户端 | 48 | 本地操作，或由当前 app-server 处理，具体差异见下表 |
| 官方 CLI | 20 | 在内置终端打开 CLI，等待就绪，点击「填入」后按回车 |
| 原版桌面端 | 5 | 使用 `codex://` 打开新对话并预填命令，仍需在目标应用中确认 |

## 原生操作

| 命令 | 行为与限制 |
| --- | --- |
| `/new` `/clear` `/chat` `/resume` | 在当前目录新建、重置、以独立本地目录创建无项目对话、搜索已加载历史。`/clear` 保留旧会话。 |
| `/project` `/local` `/cd` `/pwd` `/cwd` | 选择新对话的项目，切换当前会话的下轮目录，查看路径。切换目录会回到只读权限。 |
| `/pin` `/rename` `/archive` `/delete` | 本机置顶、重命名、归档、永久删除。归档和删除都需要确认。 |
| `/fork` `/side` `/btw` | 创建持久分支或临时只读追问。临时会话使用独立引擎进程和原线程上下文，拒绝额外权限，不写回主对话。 |
| `/agents` `/subagents` | 列出最近会话或当前线程派生的会话，最多 100 项。 |
| `/plan` `/goal` | 切换计划模式，或用 `/plan 问题` 直接规划。`/goal 目标` 使用引擎目标接口。支持 `status`、`pause`、`resume`、`clear` 和输入区上方的操作按钮。没有模拟原版 Persistent 模式。 |
| `/review` `/compact` `/init` | 选择审查工作区、分支、提交或自定义目标，压缩会话，或请求模型整理 AGENTS.md。支持 `/review base main` 和 `/review commit <SHA>`。生成文件仍受沙箱限制。 |
| `/model` `/reasoning` `/fast` `/permissions` | 选择模型及推理档位。支持 `/model <ID>`、`/reasoning auto`、`/fast on`、`/fast off`。直连按模型目录返回的档位显示。聚合模型的实际能力由上游决定。`/permissions full` 必须再次确认。 |
| `/status` `/usage` `/memories` | 查看上下文和限额、账号用量、记忆摘要。`/memories on` 和 `/memories off` 修改当前线程。部分账号不提供用量，客户端不提供付款功能。 |
| `/plugins` `/skills` `/mcp` `/apps` `/hooks` | 插件市场、技能启停、MCP 工具筛选与手动调用、连接器引用、钩子查看。可在命令后跟筛选词。 |
| `/ps` `/stop` | 查看或清理此会话的后台终端。手工打开的 PowerShell 独立运行。 |
| `/diff` `/mention` `/copy` `/export` `/raw` | 查看 Git 状态和已跟踪文件差异、插入文件路径、复制最近回复、导出已加载的 Markdown 记录、切换 Markdown 原文。导出的工具输出可能含敏感信息。 |
| `/theme` `/config` `/experimental` `/warnings` | 切换深浅主题、打开客户端设置、调整当前进程的 beta 功能、查看最多 100 条引擎警告。 |
| `/feedback` `/logout` | 保存本地诊断 ZIP，默认不附日志、不上传。退出共享 Codex 账号需要确认。 |

`$技能名` 和 `/技能名` 可以选择启用的技能。重名时请在列表中按路径选择。`/prompts:名称` 读取 `CODEX_HOME/prompts` 下顶层 Markdown 模板，支持 `$1` 到 `$9`、`$ARGUMENTS`、`$NAME` 和 `$$`。新建对话时重新加载。未知命令保留草稿。输入 `//goal` 可以发送字面量 `/goal`。

## 需要其他客户端的命令

官方 CLI 负责 `/ide`、`/keymap`、`/vim`、`/setup-default-sandbox`、`/exit`、`/approve`、`/import`、`/presets`、`/daybreak`、`/voice`、`/app`、`/quit`、`/debug-config`、`/statusline`、`/title`、`/pets`、`/tui`、`/recap`、`/worktree` 和 `/daemon`。CLI 使用自身配置、权限和账号，实际支持以终端内的 `/` 菜单为准。可在 CLI 继续空闲的直连会话。聚合路由会打开新的 CLI 会话。不要同时在两个客户端写入同一线程。

`/cloud`、`/cloud-environment`、`/ide-context`、`/persistent` 和 `/pet` 提供原版桌面应用入口，依赖本机协议关联和目标端能力。新对话只传入命令及可用的目录，不迁移当前对话上下文。`/persistent` 还可显式改用本地 `/goal`。

## 引擎与插件

直连使用本机引擎的 `thread/start`、`thread/resume`、`turn/start` 和 `turn/steer`。运行中按 Tab 排队普通消息，可在队列中取消。普通模型请求、排队和追加指令保留结构化技能及连接器引用。模型能使用的工具取决于账号、工作区信任、已安装插件、审批策略和宿主提供的接口。原版的桌面专用工具、原生交互面板和完整的云工作流仍有差异。

隔离测试覆盖本地插件发现、详情、安装、停用、启用、卸载，技能启停，MCP 本地服务发现和回显调用，目标暂停及清除，持久和临时分支，消息排队和取消，模拟模型调用以及三种沙箱权限。没有为测试购买用量、授权第三方账号或安装真实用户插件。
