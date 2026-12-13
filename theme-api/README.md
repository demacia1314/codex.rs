# codex.rs 主题制作 API v1

一份 UTF-8 JSON 文件定义同一主题的深色和浅色两套配色。可以直接修改 [潮汐](examples/lagoon.json)，也可以通过这个独立的 Rust 库生成文件。无需编译桌面程序，无需连接网络服务，也无需提交 API Key。客户端不执行主题中的脚本或加载外部资源。

## 在客户端使用

1. 左下角齿轮进入「设置 → 外观」。点上传图标导入 JSON，也可以切到「自定义」直接点色块修改。默认配色和自定义配色互不覆盖。
2. 点击深色或浅色预览图，选中要编辑的模式。编辑时会实时预览；不满足可读性检查时，保留最后一次可读配色。绕圈箭头重置当前模式，撤销图标恢复上一次保存的外观。
3. 「保存外观」只保存外观，不改供应商、项目和引擎配置。离开设置页时，未保存配色不会应用于聊天。太阳或月亮按钮快速切换并记住模式。下载图标导出当前主题包的两个模式。

## Rust 接入

在自己的 `Cargo.toml` 中用本地路径依赖本库，路径相对于调用方的清单文件：

```toml
[dependencies]
codex-theme = { path = "../codex.rs/theme-api" }
```

```rust
use codex_theme::{Rgb, ThemePack};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut theme = ThemePack { name: "薄荷".into(), ..ThemePack::default() };
    theme.dark.accent = Rgb::new(0x74F5CC);
    theme.light.accent = Rgb::new(0x006D58);
    let json = theme.to_json()?;
    let checked = ThemePack::from_json(json.as_bytes())?;
    assert_eq!(checked.palette(true), theme.dark);
    std::fs::write("mint.json", json)?;
    Ok(())
}
```

在客户端源码根目录运行 `cargo run --locked -p codex-theme --example create` 可查看完整输出。`ThemePack::default()` 提供内置双色模板，`ThemePack::validate()` 检查两套配色，`from_json` 和 `to_json` 自动校验。直接使用 `serde_json::from_slice` 时需自行调用 `validate`。`Rgb([red, green, blue])` 接受三个 8 位通道，`Rgb::new(0xRRGGBB)` 读取整数的低 24 位，`Rgb::contrast` 返回相对亮度对比值。

## JSON 合约

结构定义见 [theme.schema.json](theme.schema.json)。顶层仅含 `version: 1`、`name`、`dark` 和 `light`。文件最大 64 KiB，名称 1 到 48 个字符，不能全空白或含控制字符。两套配色都要求下列所有字段，颜色采用 `#RRGGBB`，不接受透明度、缩写、未知字段和未知版本。

| 字段 | 用途 |
| --- | --- |
| `background` | 主窗口、聊天背景 |
| `sidebar` | 项目树、详情栏、次级控件 |
| `surface` | 输入框、浮层、代码底色 |
| `bubble` | 用户消息气泡 |
| `text` | 正文与主要图标 |
| `muted` | 辅助文字和时间 |
| `accent` | 选中标识、链接、光标、生成动效 |
| `border` | 分隔线、控件轮廓 |
| `selection` | 文本选区和选中控件 |
| `danger` | 错误、停止、删除行统计 |
| `terminal` | 终端字符区背景 |
| `terminal_text` | 终端默认文字，显式 ANSI 色仍由终端处理 |

Rust 运行时还会检查 `text` 对 `background`、`sidebar`、`surface`、`bubble`、`selection` 的对比度，以及 `terminal_text` 对 `terminal` 的对比度。每一项至少为 3:1。Schema 只校验结构，不能代替运行时检查。主题文件只交换外观数据，不含登录信息、供应商配置或会话记录。客户端当前保留一套自定义主题，可以通过导出和导入在多套主题间切换。
