# 为什么同一个任务在 Mac 和 Windows 上手感不同

资料与测量日期为 2026 年 12 月 14 日。这里区分 OpenAI 官方桌面应用与独立实现的 codex.rs。

## 差异出现在哪一步

举例来说，你一边在编辑器里打字，一边让助手去另一个窗口填表。决定这两件事能否并行的关键，是助手与人是否共用同一套前台输入。

| 环节 | 官方应用公开行为 | 对任务的影响 |
| --- | --- | --- |
| macOS | [OpenAI 产品说明](https://openai.com/index/codex-for-almost-everything/)描述了独立光标和并行代理。[使用说明](https://learn.chatgpt.com/docs/computer-use)列出了屏幕录制和辅助功能授权。 | 限定在目标应用的操作可以在后台进行，用户能继续在其他应用工作。 |
| Windows | [官方文档的 Windows foreground use 小节](https://learn.chatgpt.com/docs/computer-use)要求目标应用在当前桌面可见。执行时可能移动指针、键入和占用前台。 | 人和助手同时操作，焦点可能变化。官方建议需要隔离桌面时使用虚拟机。 |
| 命令行 | [Windows 沙箱说明](https://learn.chatgpt.com/docs/windows/windows-sandbox)介绍了本机 Windows 的命令执行环境。 | 切换为 WSL 能改变命令和路径的兼容性，无法给 Windows 桌面增加一套独立输入。 |

OpenAI [公开的 App Server 架构](https://openai.com/index/unlocking-the-codex-harness/)解释了多种客户端如何复用任务循环。公开材料不足以证明 Mac 默认使用更强的模型，也无法据此断言两台机器的模型、插件、权限、路由或版本完全一致。Apple 提供了按窗口捕获的 [ScreenCaptureKit](https://developer.apple.com/documentation/ScreenCaptureKit)，这只说明平台具备该能力。OpenAI 没有在上述资料里披露完整的底层调用链。

## codex.rs 在 Windows 上怎么做

[独立 MCP 进程](src/control.rs)通过 Windows UI Automation 获取应用公开的控件。开启「设置 → 通用 → 电脑操作」后，原生输入框可以直接写入，按钮可以直接调用。实现不发送全局按键、不移动系统指针。目标程序自身仍可能切换焦点或打开对话框。启用会覆盖新打开的窗口，敏感项目结束后可随时关闭。

1. 用进程号、窗口标题缩小范围。新版会更新窗口索引，核对窗口归属，避免误操作同名窗口或重复使用失效的控件编号。
2. 读取时筛选控件并批量缓存属性。操作前更新缓存和校验身份。这样能减少跨进程往返。相关约束见微软的[缓存说明](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-cachingforclients)及[线程模型](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-threading)。
3. 对同一窗口中目标明确、无需中途决策的操作，一次传入 1 到 8 步，配合 `after` 读取结果。需要等待界面变化时另行读取。省去多次模型往返，通常比压缩本地点击时间更有价值。
4. 提交前整批检查参数。中途失败会返回已完成步数 `completed`、出错位置 `failedStep`（从 1 开始）及 `stepState`。状态未知时先检查结果，避免重复提交。重读失败不会撤销已经完成的操作。

0.8.5 通过 [AutoSetFocus](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationclient/nf-uiautomationclient-iuiautomation2-get_autosetfocus) 关闭 UI Automation 的自动聚焦，并在执行前核实该选项。读取时同时返回控件可用操作，跳过用户正在输入的字段。若目标程序自己激活一个窗口，或者操作过程中用户切换了前台，剩下的步骤会停止，已经发生的操作仍然生效。

密码框、不可见控件、部分自绘应用和提权窗口有局限。若应用没有暴露相应控件，当前实现不会自动改用全屏鼠标操作。原生 API 或应用自身支持的命令接口更适合此类任务。

## 0.8.5 复测

在 Windows x64 发布包中对两个独立测试窗口运行以下脚本三次，每轮 40 个样本。三轮均通过前台窗口和撤权检查。每轮首次读取分别耗时 153.78、30.23、36.76 毫秒，单列以便判断冷启动开销。首轮同时存在编译和回归测试负载。

| 标准控件操作 | 三轮中位数范围 | 三轮 P95 范围 |
| --- | ---: | ---: |
| 读取控件 | 16.84–18.97 ms | 19.33–34.79 ms |
| 按已读编号填写 | 2.11–2.71 ms | 3.11–4.75 ms |
| 读取并填写 | 19.30–21.45 ms | 22.33–38.22 ms |
| 按自动化 ID 直接填写 | 15.24–16.94 ms | 18.54–25.44 ms |

这些数字只计量本机的 UI Automation 调用。客户端增加了焦点核对和控件能力检查。不同进程负载、控件提供程序和网络延迟都会影响整体耗时。

## 0.8.4 本机基准

用 PowerShell 7 对 Windows x64 发布文件运行三轮 [测试脚本](tools/test-computer-use.ps1)，每轮 40 个样本。脚本创建两个测试窗口，按测试进程筛选，检查前台窗口、撤权、编号失效和批量操作。每轮首次读取单独计时，之前已枚举窗口。

```powershell
./tools/test-computer-use.ps1 -Executable ./codex-rs-windows-x64.exe -Samples 40
```

| 本机步骤 | 三轮中位数范围 | 三轮 P95 范围 |
| --- | ---: | ---: |
| 读取控件 | 15.52–16.92 ms | 17.26–22.55 ms |
| 按已读编号填写 | 1.78–2.14 ms | 2.88–3.72 ms |
| 读取并填写 | 17.67–19.01 ms | 19.61–24.37 ms |
| 按自动化 ID 直接填写 | 14.40–15.13 ms | 16.13–19.52 ms |

三轮均通过前台窗口检查。数据仅覆盖本机标准控件，未计入网络、模型生成、第三方应用加载或异步刷新。没有在同一条件下实测 Mac。实际排查时应分别记录模型调用次数、工具耗时、等待页面更新的时间和焦点变化次数。
