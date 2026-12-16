use super::*;
use crate::updates::{Failure, Stage};

impl Link {
    pub(super) fn version(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        ui.add_space(20.);
        let (status, label, color) = match &self.updater.stage {
            Stage::Idle => (
                l("检查已签名的稳定版", "Signed stable releases").into(),
                l("检查更新", "Check"),
                palette(ui).sub,
            ),
            Stage::Checking => (
                l("正在检查更新…", "Checking for updates…").into(),
                "",
                palette(ui).sky,
            ),
            Stage::Available(v) => (
                format!("{} v{}", l("发现新版本", "Available"), v.version),
                l("下载更新", "Download"),
                palette(ui).mint,
            ),
            Stage::Downloading(n) => (
                format!("{} {n}%", l("正在下载", "Downloading")),
                l("取消", "Cancel"),
                palette(ui).sky,
            ),
            Stage::Ready(v) => (
                format!("v{v} · {}", l("校验通过", "Verified")),
                l("安装更新", "Install"),
                palette(ui).mint,
            ),
            Stage::Installing => (
                l("请在系统窗口中确认安装", "Confirm in the system installer").into(),
                "",
                palette(ui).gold,
            ),
            Stage::Current => (
                l("已是最新版本", "Up to date").into(),
                l("再次检查", "Check"),
                palette(ui).mint,
            ),
            Stage::CheckFailed => (
                l("暂时无法检查版本", "Cannot check for updates").into(),
                l("重试", "Retry"),
                palette(ui).gold,
            ),
            Stage::Failed(reason) => (
                match reason {
                    Failure::Network => l("下载中断", "Download interrupted"),
                    Failure::Manifest => l("校验清单不可用", "Manifest unavailable"),
                    Failure::TooLarge => l("更新包超出上限", "APK exceeds size limit"),
                    Failure::Storage => l("无法写入安装包", "Cannot save APK"),
                    Failure::Checksum => l("安装包校验失败", "Checksum mismatch"),
                    Failure::Package => l("安装包或签名不匹配", "APK or signature mismatch"),
                    Failure::Blocked => l("系统阻止安装", "Install blocked"),
                    Failure::Incompatible => l("设备不兼容", "Incompatible APK"),
                    Failure::Installer => l("系统安装失败", "Installation failed"),
                }
                .into(),
                l("重试", "Retry"),
                palette(ui).rose,
            ),
            Stage::Cancelled => (
                l("已取消，缓存已清理", "Cancelled").into(),
                l("检查更新", "Check"),
                palette(ui).sub,
            ),
            Stage::Permission => (
                l("允许安装后请再检查", "Allow installs, then check again").into(),
                l("检查更新", "Check"),
                palette(ui).gold,
            ),
            Stage::Unsupported => (
                l("模拟器版本", "Emulator build").into(),
                "",
                palette(ui).sub,
            ),
        };
        let r = space(ui, 72.).shrink2(vec2(0., 3.));
        let c = palette(ui);
        surface(ui.painter(), r, c.face, Stroke::new(1_f32, c.edge));
        let (left, right) = (
            r.with_min_x(r.left() + 12.).with_max_x(r.right() - 114.),
            r.with_min_x(r.right() - 106.)
                .with_max_x(r.right() - 10.)
                .shrink2(vec2(0., 10.)),
        );
        line(
            ui,
            left.left_top() + vec2(0., 22.),
            left.width(),
            concat!("codex.rs  v", env!("CARGO_PKG_VERSION")),
            15.,
            c.text,
        );
        let w = if label.is_empty() {
            r.width() - 24.
        } else {
            left.width()
        };
        line(ui, left.left_top() + vec2(0., 45.), w, &status, 12.5, color);
        if !label.is_empty()
            && action(
                ui,
                right,
                ("update", std::mem::discriminant(&self.updater.stage)),
                label,
                Tone::Subtle,
                true,
            )
        {
            self.updater.act(ui.ctx());
        }
        if matches!(self.updater.stage, Stage::CheckFailed | Stage::Failed(_)) {
            let title = l("打开下载页", "Open downloads");
            let response = ui.add_sized([ui.available_width(), 44.], egui::Link::new(title));
            crate::hyperlink::handle(response, crate::release::DOWNLOADS, title, en, true);
        }
        match &self.updater.stage {
            Stage::Failed(reason) => {
                let help = match reason {
                    Failure::Network | Failure::Manifest => l(
                        "请检查网络或系统代理，然后重试。",
                        "Check the connection and system proxy, then retry.",
                    ),
                    Failure::TooLarge => l(
                        "请从下载页获取完整 APK。",
                        "Get the full APK from the download page.",
                    ),
                    Failure::Storage => l(
                        "请检查可用存储空间后重试。",
                        "Check available storage and try again.",
                    ),
                    Failure::Checksum | Failure::Package => l(
                        "已拒绝安装。请重新检查官方版本。",
                        "Installation stopped. Check the official release again.",
                    ),
                    Failure::Blocked | Failure::Installer => l(
                        "请检查系统的安装权限和设备限制。",
                        "Check installation permissions and device restrictions.",
                    ),
                    Failure::Incompatible => l(
                        "请确认手机支持 ARM64 和当前 Android 版本。",
                        "Check ARM64 support and the required Android version.",
                    ),
                };
                body(ui, help, 13., palette(ui).sub);
            }
            Stage::Ready(_) => {
                body(
                    ui,
                    l(
                        "安装由 Android 确认，完成或取消会自动清理安装包。",
                        "Android confirms installation. The update file is removed automatically.",
                    ),
                    13.,
                    palette(ui).sub,
                );
                let r = space(ui, 46.);
                if action(
                    ui,
                    r,
                    "discard-update",
                    l("删除安装包", "Discard download"),
                    Tone::Text,
                    true,
                ) {
                    self.updater.discard(ui.ctx());
                }
            }
            Stage::Downloading(n) => {
                block(
                    ui.painter(),
                    r.left_bottom() - vec2(0., 2.),
                    r.width() * (*n as f32 / 100.),
                    2.,
                    palette(ui).sky,
                );
            }
            _ => {}
        }
    }
}
