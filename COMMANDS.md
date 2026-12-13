# codex.rs 命令与兼容性

2026-12-14 · Windows x64 · codex.rs 0.6.0 · 内置 Rust 引擎 0.177.1

按[桌面端](https://learn.chatgpt.com/docs/reference/slash-commands)、[CLI](https://learn.chatgpt.com/docs/developer-commands?surface=cli) 和 [IDE](https://learn.chatgpt.com/docs/developer-commands?surface=ide) 的公开列表合并去重，含别名共 73 个命令名。61 个有本地处理路径，其中一部分有功能差异。12 个暂不可用。另有 /login、/terminal、/ultrafast、/find、/search、/archived、/files、/grep 和 /drafts 这 9 个名称。命令名称覆盖率不代表功能等价。客户端不启动外部 Codex 应用。

## 原生操作

| 命令 | 行为与限制 |
| --- | --- |
| `/new` `/clear` `/chat` `/resume` | 在当前目录新建、重置、以独立本地目录创建无项目对话、搜索本地会话。`/clear` 保留旧会话。 |
| `/search [词]` `/archived [词]` | 搜索本机聊天正文、浏览归档并恢复。支持分页，可从搜索结果进入原会话并查找对应文本。 |
| `/find [词]` | 查找当前聊天中的文字。Enter 下一处，Shift+Enter 上一处，Esc 关闭。匹配 ASCII 英文时忽略大小写。 |
| `/files [路径片段]` `/grep [词]` | 按文件路径筛选或搜索项目文本，预览、引用文件或选取代码行。搜索范围见 [README](README.md)。 |
| `/drafts` | 打开当前运行和手动保存的草稿，可筛选、追加、删除。`Ctrl+S` 保存到本机。 |
| `/project` `/local` `/cd` `/pwd` `/cwd` | 选择新对话的项目，切换当前会话的下轮目录，查看路径。选择项目时恢复该目录已保存的权限。用 `/cd` 改变现有会话的目录时回到只读。 |
| `/pin` `/rename` `/archive` `/delete` | 本机置顶、重命名、归档、永久删除。归档和删除都需要确认。 |
| `/fork` `/side` `/btw` | 创建持久分支或临时只读追问。临时会话使用独立引擎进程和原线程上下文，拒绝额外权限，不写回主对话。 |
| `/recap` | 在只读临时分支请求模型总结当前会话，保留主会话的上下文。和普通模型请求一样会消耗用量。 |
| `/presets` | 管理 9 个本机预设，可保存提示词、命令或当前模型、权限对应的命令。`/presets 3` 打开第 3 项，填入后按回车运行。预设随本客户端设置加密保存，和 CLI 分开管理。 |
| `/agents` `/subagents` | 列出最近会话或当前线程派生的会话，最多 100 项。/subagents 可在运行中预览子会话，保留主任务与草稿。/subagents 加任务描述会向模型明确请求分派，引擎和模型决定实际调用。 |
| `/plan` `/goal` | 切换计划模式，或用 `/plan 问题` 直接规划。`/goal 目标` 使用引擎目标接口。支持 `status`、`pause`、`resume`、`clear` 和输入区上方的操作按钮。在模型提供 persistent 档位且没有旧目标时，/goal 加任务描述会直接使用持续模式。 |
| `/review` `/compact` `/init` | 选择审查工作区、分支、提交或自定义目标，压缩会话，或请求模型整理 AGENTS.md。支持 `/review base main` 和 `/review commit <SHA>`。生成文件仍受沙箱限制。 |
| `/model` `/reasoning` `/fast` `/permissions` | 选择模型及推理档位。支持 `/model <ID>`、`/reasoning auto`、`/fast on`、`/fast off`。直连按模型目录返回的档位显示。聚合模型的实际能力由上游决定。`/permissions full` 必须再次确认。 |
| `/setup-default-sandbox` | 查询 Windows 沙箱状态。需要配置或更新时，用户确认后才由引擎发起系统配置。这不会将对话切到完全访问。 |
| `/debug-config` | 按优先级显示配置来源、启用状态与主要托管限制。隐藏原始配置，对额外策略只报告有无配置。 |
| `/status` `/usage` `/memories` | 查看上下文和限额、账号用量、记忆摘要。`/memories on` 和 `/memories off` 修改当前线程。部分账号不提供用量，客户端不提供付款功能。 |
| `/plugins` `/skills` `/mcp` `/apps` `/hooks` | 插件市场、技能启停、MCP 工具筛选与手动调用、连接器引用、钩子查看。可在命令后跟筛选词。 |
| `/ps` `/stop` | `/ps` 列出并刷新引擎后台终端，可确认终止指定进程。`/stop` 清理当前会话的后台终端。手工打开的 PowerShell 独立运行。 |
| `/diff` `/mention` `/copy` `/export` `/raw` | 查看 Git 状态和已跟踪文件差异、插入文件路径、复制最近回复、导出已加载的 Markdown 记录、切换 Markdown 原文。导出的工具输出可能含敏感信息。 |
| `/theme` `/config` `/experimental` `/warnings` | 切换深浅主题、打开客户端设置、调整当前进程的 beta 功能、查看最多 100 条引擎警告。 |
| `/feedback` `/logout` | 保存本地诊断 ZIP，默认不附日志、不上传。退出本应用的直连账号需要确认。 |
| `/quit` `/exit` | 确认后退出 codex.rs。内置终端及本地任务会随窗口关闭。 |

`$技能名` 和 `/技能名` 可以选择启用的技能。重名时请在列表中按路径选择。`/prompts:名称` 读取 `%LOCALAPPDATA%\codex.rs\home\prompts` 下顶层 Markdown 模板，支持 `$1` 到 `$9`、`$ARGUMENTS`、`$NAME` 和 `$$`。新建对话时重新加载。未知命令保留草稿。输入 `//goal` 可以发送字面量 `/goal`。

## 推理、速度和协作

- /persistent on 开启持续模式，/persistent off 退出。可直接输入 /persistent 加任务描述。该模式使用模型目录中的 persistent 推理档位，可能消耗更多用量。未提供此档位时保留草稿，仍可用 /goal 设置传统目标。
- /ultrafast on 与 /ultrafast off 控制极速服务。/fast 选择快速服务。可在模型或推理菜单里切换标准、快速和极速。服务档位与推理强度分别传递，支持程度由直连账号和模型目录决定。聚合模式不会把直连账号的档位套用到同名模型。
- /subagents 展示子代理、模型、状态和预览。用 /subagents 加任务描述请求协作，在任务运行时会追加到本轮。只在引擎实际返回子会话后展示结果。
- /permissions full 需要确认。勾选记忆后，重新打开相同目录可恢复权限。选择只读或在设置的项目页撤销即可清除。新目录、临时追问和自动化默认只读。/status 可查看最近一次引擎回报的权限。

## 独立客户端操作

- `/app` 显示本应用版本和引擎状态。`/login` 打开「账号与引擎」，`/config` 或 `Ctrl+,` 打开通用设置，`/terminal` 切换 PowerShell 面板。已移除 `/cli`。
- 新对话中 `/model <ID>` 优先匹配当前路线，找不到时尝试另一条路线。已有会话只能选择原路线上的模型。聚合模型使用保存的显示别名。
- `/worktree` 确认后从 HEAD 新建分离的 Git 工作树，在其中开始只读对话，不复制未提交的更改或原对话历史。
- `/keymap` 或 `Ctrl+/` 查看快捷键，暂不支持重映射。`/statusline` 控制分支和用量显示，`/title` 切换是否把对话标题显示在系统窗口标题中。
- `/import` 由用户选定 Claude Code 或 Cursor，点击检测后查看本地可迁移项并确认导入。导入前请检查作用范围，配置和钩子可能改变项目行为。

## 暂不可用

`/ide`、`/vim`、`/approve`、`/daybreak`、`/voice`、`/pets`、`/tui`、`/daemon`、`/cloud`、`/cloud-environment`、`/ide-context`、`/pet` 暂无独立实现。菜单标注不可用，提交时保留输入内容，不调用其他客户端，也不自动发送给模型。普通的命令执行、文件修改和权限审批仍由本地审批界面处理。

## 引擎与插件

直连使用本机引擎的 `thread/start`、`thread/resume`、`turn/start` 和 `turn/steer`。运行中按 Tab 排队普通消息，可在队列中取消。普通模型请求、排队和追加指令保留结构化技能及连接器引用。模型能使用的工具取决于账号、工作区信任、已安装插件、审批策略和宿主提供的接口。原版的桌面专用工具、原生交互面板和完整的云工作流仍有差异。

插件市场默认使用本地筛选。输入关键词后点击「通过引擎搜索市场」会把关键词交给引擎，可能查询远端市场。可以加载下一页。「管理市场来源」可添加本机目录或 HTTPS Git 仓库、更新 Git 来源、移除用户配置的来源。安装、卸载或变更来源前会显示确认。需要未支持的额外确认时阻止安装。

MCP 面板支持工具、资源、资源模板和 OAuth 入口。已有引擎会话时可读取列出的资源，或检查参数后直接调用工具。手动调用使用服务已授予的权限，可能修改外部数据。结果预览最多显示 65,536 个字符。常规表单支持文本、整数、数值、布尔和单选，复杂字段回退到 JSON 对象。未支持的专用身份验证不提交。

## 验证范围

隔离测试使用内置 Rust 引擎、模拟模型和临时 PowerShell MCP 服务。分别在 Responses 和 Chat Completions 路径验证模型发起工具调用、确认、执行和结果回传。另覆盖资源发现与读取、表单提交与拒绝、技能启停、本地市场来源添加和移除，以及插件搜索、详情、安装、停用、启用、卸载。

会话测试覆盖目标暂停、切换权限后恢复及清除，草稿与图片保留，压缩期间禁止重复提交，跨轮复用消息 ID，持久和临时分支，消息排队、编辑、重排和取消，正文搜索和归档恢复，以及三种沙箱权限。Windows 沙箱只实测了状态查询。未执行系统级安装，未购买模型用量、授权第三方账号或安装真实用户插件。未逐一验证在线市场授权和专有插件界面。
