use super::*;
use crate::{
    i18n::text,
    update::{State, VERSION},
};

impl App {
    fn restart_blocker(&self) -> Option<&'static str> {
        if self.chat.busy
            || self.shelf.pending()
            || self.changes.pending()
            || self.provider_ui.transfer_busy()
            || self.chat.login.is_some()
            || self.chat.external_auth.pending()
            || self.chat.external_auth.refreshing()
            || self.chat.waiting("account/logout")
            || self.chat.import_id.is_some()
            || self.chat.waiting("externalAgentConfig/import")
            || self.side.is_some()
            || self.chat.waiting("plugin/install")
            || self.chat.waiting("plugin/uninstall")
            || self.chat.waiting("config/value/write")
            || self.tools.running.is_some()
            || self.tools.job.is_some()
            || self.discovery.is_some()
        {
            return Some(text("请等待当前任务结束"));
        }
        if self.console.has_sessions() {
            return Some(text("请先结束所有终端会话，包括隐藏的标签页"));
        }
        if !self.chat.draft.is_empty()
            || !self.chat.images.is_empty()
            || !self.tools.prompt.is_empty()
            || !self.tools.commit.is_empty()
        {
            return Some(text("请先处理聊天或自动化草稿"));
        }
        let edit = &self.edit;
        let saved = &self.settings;
        if self.provider_ui.import.is_some()
            || edit.language != saved.language
            || edit.typography != saved.typography
            || edit.projects != saved.projects
            || edit.dark != saved.dark
            || edit.custom_theme != saved.custom_theme
            || edit.theme != saved.theme
            || edit.reduced_motion != saved.reduced_motion
            || self.providers_changed()
        {
            return Some(text("请先保存或撤销设置更改"));
        }
        None
    }

    pub(super) fn update_settings(&mut self, ui: &mut Ui) {
        preferences::section(ui, text("应用更新"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("codex.rs  v{VERSION}"));
                let mut automatic = !self.settings.disable_update_checks;
                if ui
                    .pixel_checkbox(&mut automatic, text("自动检查更新"))
                    .changed()
                {
                    let mut next = self.settings.clone();
                    next.disable_update_checks = !automatic;
                    match next.save() {
                        Ok(()) => {
                            self.settings = next;
                            self.edit.disable_update_checks = !automatic;
                            if !automatic && matches!(self.updater.state, State::Checking) {
                                self.updater.cancel();
                            }
                        }
                        Err(error) => self.notice = error.to_string(),
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let action = match &self.updater.state {
                        State::Checking | State::Downloading(_) => text("取消"),
                        State::Available(_) => text("下载更新"),
                        State::Ready(..) => text("安装并重启"),
                        _ => text("检查更新"),
                    };
                    let ready = matches!(self.updater.state, State::Ready(..));
                    if ui
                        .add_enabled(
                            !ready || self.restart_blocker().is_none(),
                            crate::widgets::Button::new(action).selected(ready),
                        )
                        .clicked()
                    {
                        if matches!(self.updater.state, State::Checking | State::Downloading(_)) {
                            self.updater.cancel();
                        } else {
                            self.updater.start(ui.ctx());
                        }
                    }
                });
            });
            match &self.updater.state {
                State::Idle => {
                    ui.small(text("通过 GitHub Releases 获取稳定版，安装前会请求确认。"));
                }
                State::Checking => {
                    ui.small(text("正在检查更新…"));
                }
                State::Current => {
                    ui.small(text("当前已是最新版本"));
                }
                State::NoRelease => {
                    ui.small(text("暂时没有可用的稳定版"));
                }
                State::Available(package) => {
                    ui.colored_label(
                        accent(ui),
                        format!("{} v{}", text("发现新版本"), package.version),
                    );
                }
                State::Downloading(percent) => {
                    ui.small(format!("{} {percent}%", text("正在下载")));
                    let (bar, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
                    ui.painter().rect_filled(bar, 0, surface(ui));
                    let filled = Rect::from_min_size(
                        bar.min,
                        vec2(bar.width() * *percent as f32 / 100.0, bar.height()),
                    );
                    ui.painter().rect_filled(filled, 0, accent(ui));
                }
                State::Ready(package, _) => {
                    ui.small(format!(
                        "v{} · {}",
                        package.version,
                        text("校验通过，安装时将保留旧版备份。")
                    ));
                    if let Some(reason) = self.restart_blocker() {
                        ui.colored_label(ui.visuals().error_fg_color, reason);
                    }
                    if ui.pixel_small_button(text("放弃更新")).clicked() {
                        self.updater.cancel();
                    }
                }
                State::Failed(message) => {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        format!("{} · {message}", text("更新失败")),
                    );
                }
                State::Installing | State::Restarting => {}
            }
        });
    }
}
