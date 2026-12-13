use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    System,
    Chinese,
    English,
}

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn resolve(language: Language, locale: &str) -> bool {
    match language {
        Language::Chinese => false,
        Language::English => true,
        Language::System => !locale.to_ascii_lowercase().starts_with("zh"),
    }
}

pub fn activate(language: Language) {
    static LOCALE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let mut buffer = [0u16; 85];
        let length = unsafe {
            windows_sys::Win32::Globalization::GetUserDefaultLocaleName(
                buffer.as_mut_ptr(),
                buffer.len() as i32,
            )
        };
        if length > 1 {
            String::from_utf16_lossy(&buffer[..length as usize - 1])
        } else {
            "en-US".into()
        }
    });
    ENGLISH.store(resolve(language, &LOCALE), Ordering::Relaxed);
}

pub fn text(original: &str) -> &str {
    if english() {
        translate(original)
    } else {
        original
    }
}

fn translate(original: &str) -> &str {
    match original {
        "计划模式" => "Plan mode",
        "推理强度" => "Reasoning effort",
        "应用更新" => "App updates",
        "自动检查更新" => "Check automatically",
        "检查更新" => "Check for updates",
        "安装并重启" => "Install and restart",
        "下载更新" => "Download update",
        "正在下载" => "Downloading",
        "放弃更新" => "Discard download",
        "正在安装更新…" => "Installing update…",
        "正在检查更新…" => "Checking for updates…",
        "当前已是最新版本" => "You’re up to date",
        "暂时没有可用的稳定版" => "No stable release is available yet",
        "发现新版本" => "New version available",
        "校验通过，安装时将保留旧版备份。" => {
            "Verified. Installation keeps a backup of the current version."
        }
        "更新失败" => "Update failed",
        "通过 GitHub Releases 获取稳定版，安装前会请求确认。" => {
            "Stable releases come from GitHub. You choose when to install."
        }
        "版本标签无效" => "Invalid release tag",
        "缺少 Windows 更新包" => "Windows download is missing",
        "缺少有效的 SHA-256 校验值" => "Missing or invalid SHA-256 checksum",
        "更新包大小异常" => "Invalid update size",
        "更新包校验失败" => "Update verification failed",
        "无法定位安装目录" => "Installation folder not found",
        "请先移走已有备份" => "Move the existing backup first",
        "请从备份恢复" => "Restore the backup from",
        "请等待当前任务结束" => "Wait for active tasks to finish",
        "请先结束所有终端会话，包括隐藏的标签页" => {
            "End all terminal sessions, including hidden tabs, first"
        }
        "请先处理聊天或自动化草稿" => {
            "Finish or clear chat and automation drafts first"
        }
        "请先保存或撤销设置更改" => "Save or discard your settings changes first",
        "需要你的回答" => "Your input is needed",
        "填写回答" => "Enter an answer",
        "提交回答" => "Submit answers",
        "跳过" => "Skip",
        "  已置顶" => "  Pinned",
        "  项目" => "  Projects",
        " 分钟" => " min",
        "Chat Completions 流中断或输出不完整" => {
            "Chat Completions stream was interrupted or incomplete"
        }
        "Codex 引擎" => "Codex engine",
        "Codex 请求修改文件" => "Codex requests file changes",
        "Codex 请求执行命令" => "Codex requests command execution",
        "Codex 请求额外权限" => "Codex requests additional permissions",
        "内置引擎已退出，请检查配置并重连" => {
            "The built-in engine stopped. Check settings and reconnect."
        }
        "Codex 配置" => "Codex configuration",
        "DPAPI 返回空数据" => "DPAPI returned empty data",
        "\n… 输出已截断" => "\n… Output truncated",
        "上下文" => "Context",
        "上次运行" => "Last run",
        "上游拒绝请求，请检查模型、协议及请求参数" => {
            "Upstream rejected the request. Check the model, protocol and parameters"
        }
        "上移" => "Move up",
        "下移" => "Move down",
        "中" => "Medium",
        "中断  ·  Ctrl+C" => "Interrupt  ·  Ctrl+C",
        "主题" => "Theme",
        "主题名" => "Theme name",
        "主题已导出" => "Theme exported",
        "仅本机允许 HTTP，远程地址需使用 HTTPS" => {
            "HTTP is only allowed on localhost. Remote addresses require HTTPS"
        }
        "今天想做点什么？" => "What would you like to build?",
        "代理将能够访问工作区之外的文件、执行命令和联网，并跳过操作审批。仅对可信项目启用。" => {
            "The agent can access files outside the workspace, run commands and use the network without approval prompts. Enable only for trusted projects."
        }
        "任务内容" => "Task prompt",
        "优先级" => "Priority",
        "低" => "Low",
        "供应商" => "Providers",
        "供应商与 Key 均匀分配" => "Distribute requests across providers and keys",
        "供应商与路由" => "Providers and routing",
        "供应商名称" => "Provider name",
        "侧栏" => "Sidebar",
        "保存" => "Save",
        "保存外观" => "Save appearance",
        "保存设置" => "Save settings",
        "修复背包排序" => "Fix inventory sorting",
        "修复车库预览掉帧" => "Fix garage preview frame drops",
        "修复问题" => "Fix a bug",
        "停止" => "Stop",
        "停止自动化" => "Stop automation",
        "允许" => "Allow",
        "关闭" => "Close",
        "关闭窗口" => "Close window",
        "减少动态效果" => "Reduce motion",
        "分支对话" => "Fork conversation",
        "切换主题" => "Switch theme",
        "切换深色 / 浅色" => "Toggle dark / light",
        "切换车漆时会卡一下，保留原来的预览动画。" => {
            "Changing paint causes a frame drop. Keep the existing preview animation."
        }
        "刚刚" => "Just now",
        "创建定时任务" => "Create scheduled task",
        "删除供应商" => "Delete provider",
        "删除计划" => "Delete schedule",
        "刷新会话" => "Refresh conversations",
        "刷新状态" => "Refresh status",
        "前进" => "Forward",
        "加载更多" => "Load more",
        "匹配的供应商均不可用或正在冷却，请检查路由记录及模型配置" => {
            "Matching providers are unavailable or cooling down. Check routing logs and model configuration"
        }
        "协议   " => "Protocol   ",
        "发送" => "Send",
        "取消" => "Cancel",
        "取消置顶" => "Unpin",
        "变更预览" => "Change preview",
        "只读" => "Read-only",
        "后退" => "Back",
        "启动内置引擎失败" => "Could not start the built-in engine",
        "启动器更新" => "Launcher update",
        "启用完全访问" => "Enable full access",
        "启用完全访问？" => "Enable full access?",
        "固定一家" => "Pin provider",
        "图片" => "Image",
        "在当前项目中新建 PowerShell" => "New PowerShell in current project",
        "在此新建对话" => "New conversation here",
        "在资源管理器中打开" => "Open in File Explorer",
        "地图" => "Map",
        "地址   " => "Address   ",
        "地址中不能包含凭据、查询参数或片段" => {
            "The address must not contain credentials, query parameters or fragments"
        }
        "复制回复" => "Copy response",
        "复制目录" => "Copy directory",
        "外观" => "Appearance",
        "外观已保存" => "Appearance saved",
        "完全访问" => "Full access",
        "官网改版" => "Website redesign",
        "审查工作区更改" => "Review workspace changes",
        "审查当前工作区未提交的更改，按严重程度列出问题及其文件位置。" => {
            "Review uncommitted workspace changes. List issues by severity with file locations."
        }
        "导入双模式主题" => "Import dark and light theme",
        "导出双模式主题" => "Export dark and light theme",
        "小地图标记优化" => "Improve minimap markers",
        "尚无请求记录" => "No requests yet",
        "展开侧栏" => "Expand sidebar",
        "工作区写入" => "Workspace write",
        "工作详情" => "Task details",
        "已压缩上下文" => "Context compacted",
        "已启用" => "Enabled",
        "已将粘贴内容的换行替换为空格，请检查后再回车" => {
            "Pasted line breaks were replaced with spaces. Review before pressing Enter"
        }
        "已暂停" => "Paused",
        "已结束" => "Ended",
        "已运行 ./gradlew test" => "Ran ./gradlew test",
        "应用设置" => "Application settings",
        "应用运行期间 · 只读" => "While app is running · read-only",
        "引擎尚未连接" => "Engine is not connected",
        "请启用此供应商并检查固定路由" => {
            "Enable this provider and check the pinned route"
        }
        "模型名称不能包含逗号、等号或换行" => {
            "Model names cannot contain commas, equals signs or newlines"
        }
        "内置引擎启动超时，请重新连接" => {
            "Built-in engine startup timed out. Reconnect to retry."
        }
        "引擎已断开，请重新连接" => "Engine disconnected. Reconnect to continue",
        "引擎没有返回会话 ID" => "The engine returned no conversation ID",
        "强调色" => "Accent",
        "归档" => "Archive",
        "归档会话" => "Archive conversation",
        "归档当前会话？" => "Archive this conversation?",
        "当前输入需要 Responses 协议" => "This input requires the Responses protocol",
        "打开项目" => "Open project",
        "执行超时" => "Execution timed out",
        "找不到本机应用数据目录" => "Local application data directory is unavailable",
        "拒绝" => "Deny",
        "按供应商顺序，失败时切换" => {
            "Try providers in order, switching after a failure"
        }
        "描述任务" => "Describe a task",
        "提交已暂存的更改" => "Commit staged changes",
        "提交说明" => "Commit message",
        "插件" => "Plugins",
        "插件与技能" => "Plugins and skills",
        "搜索" => "Search",
        "搜索会话或项目" => "Search conversations or projects",
        "搜索名称" => "Search by name",
        "撤销未保存修改" => "Discard unsaved changes",
        "撤销未保存的外观修改" => "Discard unsaved appearance changes",
        "收起" => "Collapse",
        "收起侧栏" => "Collapse sidebar",
        "文件" => "Files",
        "文件变更" => "File changes",
        "新增主页" => "Add home screen",
        "新对话" => "New conversation",
        "新建对话" => "New conversation",
        "无效的 JSON" => "Invalid JSON",
        "暂无计划或变更" => "No plan or changes yet",
        "更新菜单" => "Update menu",
        "最多同时打开 10 个终端，请先结束一个会话" => {
            "Up to 10 terminals can be open. Close a session first"
        }
        "最大化 / 还原" => "Maximize / restore",
        "最小化" => "Minimize",
        "未启用" => "Disabled",
        "未找到 PowerShell" => "PowerShell not found",
        "未指定模型" => "No model selected",
        "未返回模型 ID，可手动填写" => "No model IDs returned. Enter them manually",
        "本地" => "Local",
        "本地设置" => "Local settings",
        "极高" => "Extra high",
        "查看改动" => "View changes",
        "查看更改" => "View changes",
        "模型 ID 或 别名=上游模型，每行一个" => {
            "Model ID or alias=upstream-model, one per line"
        }
        "模型列表过大" => "Model list is too large",
        "模型映射" => "Model mappings",
        "次要文字" => "Secondary text",
        "正在拉取模型…" => "Fetching models…",
        "正在运行" => "Running",
        "正文" => "Text",
        "此权限仅用于当前对话。新对话会恢复为只读。" => {
            "This permission applies to the current conversation. New conversations return to read-only."
        }
        "每隔" => "Every",
        "气泡" => "Bubble",
        "沙箱权限" => "Sandbox permissions",
        "浅色" => "Light",
        "测试" => "Tests",
        "测试通过。连续切换 100 次车漆，模型只加载了 1 次，动画没有重置。" => {
            "Tests pass. After 100 paint changes the model loaded once and the animation never reset."
        }
        "深色" => "Dark",
        "添加到输入框" => "Add to composer",
        "添加图片" => "Add image",
        "添加项目" => "Add project",
        "清空日志" => "Clear logs",
        "理解代码" => "Understand code",
        "界面语言" => "Interface language",
        "移除" => "Remove",
        "移除图片" => "Remove image",
        "移除项目" => "Remove project",
        "立即运行" => "Run now",
        "简体中文" => "简体中文",
        "管理供应商" => "Manage providers",
        "终端" => "Terminal",
        "终端单次粘贴不能超过 64 KiB" => "A single terminal paste cannot exceed 64 KiB",
        "终端底色" => "Terminal background",
        "终端文字" => "Terminal text",
        "终端繁忙，本次输入未发送" => "Terminal is busy. Input was not sent",
        "结束此终端会话" => "End terminal session",
        "置顶会话" => "Pin conversation",
        "聚合" => "Aggregate",
        "聚合供应商" => "Aggregated providers",
        "聚合模式需要至少一个已启用的模型" => {
            "Aggregation requires at least one enabled model"
        }
        "背景" => "Background",
        "自动" => "Auto",
        "自动化" => "Automations",
        "自定义" => "Custom",
        "补测试" => "Add tests",
        "计划" => "Plan",
        "设置" => "Settings",
        "设置已保存" => "Settings saved",
        "询问后续问题" => "Ask a follow-up",
        "请为当前修改补充回归测试。" => {
            "Add regression tests for the current changes."
        }
        "请先选择项目文件夹" => "Select a project folder first",
        "请启用指定的供应商，或切换路由策略" => {
            "Enable the pinned provider or change the routing strategy"
        }
        "请在供应商页配置并选择可用模型" => {
            "Configure and select an available model on the Providers page"
        }
        "请填写供应商名称" => "Enter a provider name",
        "请填写基础地址，通常以 /v1 结尾" => {
            "Enter the API base address, usually ending in /v1"
        }
        "请填写完整的 API 地址" => "Enter the complete API address",
        "请定位并修复这个问题：" => "Find and fix this issue",
        "请审查工作区尚未提交的改动，重点指出可能的回归。" => {
            "Review uncommitted workspace changes, focusing on potential regressions."
        }
        "请梳理这个项目的结构、关键入口和运行方式。" => {
            "Explain this project's structure, main entry points and how to run it."
        }
        "请等聚合任务完成再保存" => {
            "Wait for the aggregated request to finish before saving"
        }
        "调整聊天频道" => "Adjust chat channels",
        "调整面板高度" => "Resize panel height",
        "跟随系统" => "Follow system",
        "路由与预期不符，已停止发送" => {
            "Routing differs from the expected provider. Sending stopped"
        }
        "路由日志" => "Routing logs",
        "路由策略" => "Routing strategy",
        "轮询" => "Round robin",
        "输入区" => "Composer",
        "边框" => "Border",
        "返回供应商" => "Back to providers",
        "返回对话" => "Back to conversation",
        "连续快速切换颜色也测一下。" => {
            "Also test rapidly switching colors repeatedly."
        }
        "退出搜索" => "Exit search",
        "选区" => "Selection",
        "选择工作目录" => "Select working directory",
        "选择项目" => "Select project",
        "配置数据为空" => "Configuration is empty",
        "重命名会话" => "Rename conversation",
        "重新读取" => "Reload",
        "重新连接引擎" => "Reconnect engine",
        "重构载具终端" => "Refactor vehicle terminal",
        "重置当前模式的配色" => "Reset colors for current mode",
        "重连" => "Reconnect",
        "错误" => "Error",
        "问题出在换色时重新加载了整个车型。现在只更新车漆材质，车身模型会继续复用。\n\n预览动画和相机角度都会保留。" => {
            "Changing paint reloaded the entire vehicle. It now updates the paint material while reusing the model.\n\nThe preview animation and camera angle are preserved."
        }
        "隐藏终端" => "Hide terminal",
        "需要确认" => "Approval required",
        "项目列表" => "Projects",
        "高" => "High",
        "默认" => "Default",
        "默认模型" => "Default model",
        "无法验证登录链接" => "Could not verify the sign-in URL",
        "登录未完成" => "Sign-in did not complete",
        "登录回调端口不可用，请改用设备码登录。" => {
            "The sign-in callback port is unavailable. Use device code sign-in."
        }
        _ => original,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_system_locale_and_respects_override() {
        for locale in ["zh-CN", "zh-TW", "zh-HK", "ZH-Hans"] {
            assert!(!resolve(Language::System, locale));
        }
        for locale in ["en-US", "ja-JP", "fr-FR", ""] {
            assert!(resolve(Language::System, locale));
        }
        assert!(!resolve(Language::Chinese, "en-US"));
        assert!(resolve(Language::English, "zh-CN"));
    }

    #[test]
    fn critical_controls_and_multiline_text_are_translated() {
        assert_eq!(translate("完全访问"), "Full access");
        assert_eq!(translate("跟随系统"), "Follow system");
        assert_eq!(translate("描述任务"), "Describe a task");
        assert!(translate("\n… 输出已截断").starts_with('\n'));
        assert_eq!(translate("user-generated title"), "user-generated title");
    }
}
