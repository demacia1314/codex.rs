# codex.rs

> A native Rust desktop client for the local Codex app-server.

Windows x64 · 0.2.0 · 非官方客户端

独立的 Rust 桌面客户端。界面使用 egui 与 wgpu（Direct3D 12），路由服务使用 Tokio、Axum 和 reqwest。本机 `codex.exe app-server` 负责模型会话、上下文、沙箱、工具执行与审批。客户端不需要 Electron、Node.js 或 WebView，也不打包 Codex 引擎。

## 运行

1. 双击 `codex-rs-windows-x64.exe`。从源码构建时，程序位于 `target\release\codex-rs.exe`。首次运行默认使用现有的 Codex 配置。客户端尝试定位桌面版、npm 安装的原生引擎或 PATH 中的 `codex.exe`。失败时，打开「设置」选择本机可信的 `codex.exe`，不能选择 `.cmd` 或 `.ps1`。直连使用已有登录或配置，不内置登录界面。
2. 选择项目目录。默认沙箱为只读，需要改文件时在输入区切换到「工作区写入」。审批由本机引擎按需发起；请核对命令、目录和权限后再允许。一次处理一个活动任务，运行期间可以查看设置和日志。
3. `Enter` 发送，`Shift+Enter` 换行，`Ctrl+N` 新对话，`Ctrl+K` 搜索已加载的历史。右键会话可置顶或复制目录。左侧历史首批加载 75 条，可继续加载。打开旧会话只读取历史，发送时才恢复执行。勿在多个客户端同时写入同一会话。
4. 使用「+」添加本地图片。模型需要支持图像输入。工具输出可折叠，右侧面板显示本轮计划和变更。面板中的 diff 是引擎通知，不是完整的 Git 客户端。
5. 输入 `/` 打开命令菜单，输入 `$` 浏览已启用的技能。上下键选择，Tab 补全，Enter 确认，Esc 收起。任务运行期间，Enter 追加普通指令，Tab 将普通消息排到下一轮。详见[命令与兼容性](COMMANDS.md)。
6. 「设置 → 应用更新」可以关闭自动检查，或手动检查本仓库的稳定版 GitHub Release。更新要求 `v` 前缀版本号和 `codex-rs-windows-x64.exe` 资产。下载后校验 SHA-256，确认安装后保留上一版备份并重启。未发布 Release 时无需下载。校验和不能替代代码签名。

## 工作区

- 项目树支持展开、折叠、搜索和置顶。顶部箭头前进或后退，标题右侧菜单支持重命名、分支和归档。聊天支持流式 Markdown、代码块、图片、计划、用量、停止和权限审批。
- 点击 Git 图标查看当前工作区状态和相对 HEAD 的已跟踪更改。未跟踪文件仅列名称。Git 面板提交已暂存的变更，不会自动暂存或推送。需要系统已安装 Git。
- 「插件」提供已安装列表、插件市场、技能、MCP、连接器和 Hooks。可以查看来源和声明的组件，确认安装或卸载，并启停支持的本地插件及技能。操作会影响共用同一 `CODEX_HOME` 的客户端。仅安装可信来源的插件。手动调用 MCP 工具会使用该服务的实际权限，可能改变外部数据。
- 「自动化」为本客户端的本地定时功能，应用运行时按间隔触发，使用单独的只读会话，拒绝权限申请。最多同时执行一个自动化任务，不会在退出后唤醒电脑。运行可能产生模型费用；结果显示在本页，历史由引擎管理。

## 主题与动画

左下角太阳或月亮快速切换深浅色，齿轮进入「设置 → 外观」。可以预览、编辑、导入和导出一套双模式自定义配色；保存外观后生效。独立 Rust API、JSON Schema 与可导入示例见 [主题制作 API](theme-api/README.md) 和 [潮汐主题包](theme-api/examples/lagoon.json)。

侧栏、项目折叠、详情、终端和配色切换使用时间驱动的动画，输入框、生成状态和像素图标有交互反馈。在「外观」勾选「减少动态效果」并保存可跳过主要过渡。

## PowerShell 与终端接口

- 选择项目后，点击标题栏绿色终端图标，或按 `Ctrl` + 反引号。使用 Windows ConPTY，优先运行标准安装目录下的 PowerShell 7，回退到系统 Windows PowerShell，启动参数为 `-NoLogo -NoProfile`。这是真实的本地终端，**手动输入的命令以当前 Windows 用户权限运行，不受聊天只读沙箱限制**。终端内容不会自动加入聊天，PowerShell 自身可能记录历史。
- 加号在当前项目创建持久会话，下拉菜单切换会话，最多 10 个。标签显示的是启动项目，`cd` 后以提示符为准。拖动上沿改变高度，双箭头扩大或还原，叉号隐藏，垃圾桶结束该会话。切换项目时隐藏之前的面板，后台会话仍然保留。
- 滚轮回看最多 3,000 行，拖选后 `Ctrl+C` 复制，无选区时 `Ctrl+C` 中断，`Ctrl+V` 粘贴。为避免误执行，粘贴会将换行和控制符转为空格，单次最多 64 KiB。支持常见光标键、命令历史和 Tab；尚未覆盖所有全屏 TUI、鼠标报告及终端转义序列。
- 自定义终端后端入口为 `src/terminal.rs` 的 `TerminalBackend`。实现 `name()` 和 `run()`，接收项目目录、初始字符行列、`Input::Bytes` 和 `Input::Resize`，通过 `Output::write` 回送 UTF-8/VT 数据，完成调整后调用 `Output::resized`。输入通道断开时释放进程，返回退出码。在 `src/app/console.rs` 的 `Dock::create` 注册实现；若需要自绘，字符网格在 `src/app/console/grid.rs`。这一接口在源码级接入，不是动态 DLL 插件。

## 聚合供应商

1. 「供应商」→「添加供应商」，选择 Responses 或 Chat Completions，填写名称、API 基础地址及 Key。通常地址以 `/v1` 结尾，不要附加 `/responses`、`/chat/completions` 或 `/models`。仅允许本机使用 HTTP。无须授权的本地服务可保留唯一的 Key 为空。
2. 可手动填入模型，或用第一把 Key 请求 `GET /models`。拉取结果会合并到编辑区，保存前请移除不希望参与聚合的模型。模型一行一个，允许使用 `别名=实际模型ID`。例如为两家分别填写 `coding=upstream-a` 和 `coding=upstream-b`，即可按 `coding` 路由。
3. 选择「聚合」和路由策略，保存，回到新对话，从模型菜单选择聚合模型。「Codex 直连」指使用用户的 Codex 配置，可能是官方服务，也可能是已配置的其他服务。既有会话不跨直连与聚合路线切换。聚合会话每次请求均使用**当前**供应商配置和路由策略。
4. 优先级从上往下，轮询按模型轮转，固定一家只在该供应商内轮换 Key。HTTP 401、402、403、429 触发单 Key 冷却，默认 45 秒；支持以秒表示的 `Retry-After`，范围 1 至 3600 秒。连接异常、408 或 5xx 会暂停该上游 15 秒，尝试下一家。其他 4xx 不自动重试，已开始的流不跨家重放。首部等待超时 45 秒。超时切换不能排除上游已计费的可能。
5. 顶部日志图标显示最近 100 次转发尝试，记录供应商、上游模型、Key 序号、HTTP 状态以及收到响应头所用的时间。HTTP 成功不代表整条流已完成。日志只驻留内存。

## 数据和限制

- 上游能看到路由给它的请求，包括提示词、上下文、工具结果和附件。仅启用可信的供应商。多个上游共用别名时，应确认它们的模型能力、隐私条款和费用都能接受。
- 设置写入 `%LOCALAPPDATA%\codex.rs\settings.dpapi`，由 Windows DPAPI 按当前用户加密，原子替换。此保护不隔离同一 Windows 账号下有权限运行的其他程序。临时网关 `codex-relay` 只监听随机的 `127.0.0.1` 端口，生成临时 Bearer 令牌，通过子进程配置传入，不向上游转发本机 Codex 的登录头。
- 不修改原应用安装文件，不向全局 `config.toml` 写入供应商。引擎仍会在原有 `CODEX_HOME` 读写正常的会话和运行数据。卸载时删除可执行文件和独立设置即可；不要删除共享的 Codex 会话目录。
- Responses 路径原样转发流，优先使用此协议。Chat Completions 兼容模式需要 SSE 和标准函数调用，覆盖文本、图片、普通函数工具与结果回传；不等同于 Responses 全部能力，不转换自定义工具、服务端内建工具或专有推理格式。供应商兼容性需要按实际模型确认。
- 仍有功能需要官方 CLI、桌面宿主或特定账号。部分依赖原版内嵌浏览器、电脑操作、交互式插件界面或专有工具的插件可能无法运行。测试环境为 Windows x64、Rust 1.100.1 和 Codex CLI 0.177.1。自动化测试使用临时目录和本机模拟模型 API。未完成所有线上账号、第三方插件、付费模型及在线升级场景的验证。二进制未签名。

## 构建和验证

需 Rust stable MSVC、Visual Studio C++ 生成工具及 Windows SDK。在源码目录运行：

```powershell
cargo build --locked --release
cargo test --locked --release --workspace
cargo test --locked --release --workspace -- --include-ignored --nocapture
cargo clippy --locked --release --workspace --all-targets --all-features -- -D warnings
```

带 `--include-ignored` 的测试需要已安装的 Codex 引擎。长对话测试使用 egui 无窗口画布，模拟 1,000 条消息、120 次滚动，输出 CPU 布局耗时，不等于整机帧率。`ui-smoke` 仅用于开发时检查窗口渲染，常规发布不要启用。
