use super::*;
use crate::config::accounts::Session;

#[derive(Default)]
pub(super) struct AccountEditor {
    manual: Option<Manual>,
    paste: bool,
    paste_text: String,
    remove: Option<String>,
    rename: Option<(String, String)>,
    notice: String,
}

#[derive(Default)]
struct Manual {
    label: String,
    access: String,
    refresh: String,
    workspace: String,
}

impl AccountEditor {
    fn fields(&mut self, ui: &mut Ui, session: &mut Session) {
        let Some(form) = &mut self.manual else { return };
        ui.add_space(6.0);
        for (label, value, private, limit) in [
            (
                tr("本机备注（可选）", "Local label (optional)"),
                &mut form.label,
                false,
                60,
            ),
            ("Access Token", &mut form.access, true, 65536),
            (
                tr("Refresh Token（可选）", "Refresh Token (optional)"),
                &mut form.refresh,
                true,
                65536,
            ),
            (
                tr(
                    "Account ID（可从 AT 识别时留空）",
                    "Account ID (optional if in AT)",
                ),
                &mut form.workspace,
                true,
                256,
            ),
        ] {
            ui.label(label);
            ui.push_id(label, |ui| {
                ui.add(
                    TextEdit::singleline(value)
                        .password(private)
                        .char_limit(limit)
                        .desired_width(ui.available_width() - 26.0),
                );
            });
        }
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            if ui.pixel_button(tr("加密保存", "Save encrypted")).clicked() {
                match session.add(&form.label, &form.access, &form.refresh, &form.workspace) {
                    Ok(()) => {
                        self.notice = tr(
                            "已保存。选择登录以启用。",
                            "Saved. Choose Sign in to activate.",
                        )
                        .into();
                        close = true;
                    }
                    Err(_) => {
                        self.notice = tr(
                            "保存失败。请检查 AT、Account ID、重复账号及本机存储。",
                            "Could not save. Check the AT, account ID, duplicates and storage.",
                        )
                        .into()
                    }
                }
            }
            if ui.pixel_button(tr("取消", "Cancel")).clicked() {
                close = true;
                self.notice.clear();
            }
        });
        if close {
            self.manual = None;
        }
    }
}

impl App {
    pub(in crate::app) fn imported_accounts(&mut self, ui: &mut Ui) {
        let mut import = false;
        preferences::section(
            ui,
            tr("本机 ChatGPT 账号", "Local ChatGPT accounts"),
            |ui| {
                ui.small(tr(
                    "仅导入本人的账号。Windows 加密保存凭据，退出后保留本机记录。",
                    "Only import your own accounts. Windows encrypts credentials and keeps them after sign-out.",
                ))
                .on_hover_text(tr(
                    "使用 Windows DPAPI 加密。登录后引擎使用 AT，仅向 OpenAI 刷新授权。",
                    "Protected with Windows DPAPI. The engine uses your AT and refreshes only with OpenAI.",
                ));
                let allow_switch = self.chat.ready
                    && !self.chat.any_busy()
                    && self.side.is_none()
                    && self.tools.running.is_none()
                    && self.chat.login.is_none()
                    && !self.chat.waiting("account/login/start")
                    && !self.chat.waiting("account/logout")
                    && !self.chat.waiting("account/read")
                    && !self.chat.external_auth.refreshing();
                let browser_account =
                    self.chat.external_auth.active().is_none() && !self.chat.account.is_empty();
                let editor = &mut self.provider_ui.accounts;
                let session = &mut self.chat.external_auth;
                let mut login = None;
                let mut remove = None;
                let mut rename = None;
                for (key, label) in &session.profiles {
                    let active = session.active() == Some(key.as_str());
                    ui.push_id(key, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if let Some((editing, draft)) = &mut editor.rename
                                && editing == key
                            {
                                ui.add(
                                    TextEdit::singleline(draft)
                                        .char_limit(60)
                                        .desired_width(190.0),
                                );
                                if ui
                                    .pixel_small_button(tr("保存备注", "Save label"))
                                    .clicked()
                                {
                                    rename = Some((key.clone(), draft.clone()));
                                }
                                if ui.pixel_small_button(tr("取消", "Cancel")).clicked() {
                                    editor.rename = None;
                                }
                                return;
                            }
                            ui.strong(label);
                            if ui.pixel_small_button(tr("备注", "Label")).clicked() {
                                editor.remove = None;
                                editor.rename = Some((key.clone(), label.clone()));
                            }
                            if active {
                                ui.colored_label(accent(ui), tr("当前账号", "Active"));
                            } else if editor.remove.as_ref() == Some(key) {
                                if ui.pixel_button(tr("确认移除", "Confirm removal")).clicked()
                                {
                                    remove = Some(key.clone());
                                }
                                if ui.pixel_button(tr("取消", "Cancel")).clicked() {
                                    editor.remove = None;
                                }
                            } else {
                                ui.add_enabled_ui(allow_switch && !browser_account, |ui| {
                                    if ui
                                        .pixel_button(if session.active().is_some() {
                                            tr("切换", "Switch")
                                        } else {
                                            tr("登录", "Sign in")
                                        })
                                        .clicked()
                                    {
                                        login = Some(key.clone());
                                    }
                                });
                                if ui.pixel_small_button(tr("移除", "Remove")).clicked() {
                                    editor.remove = Some(key.clone());
                                }
                            }
                        });
                    });
                }
                if browser_account && !session.profiles.is_empty() {
                    ui.small(tr(
                        "请先退出当前浏览器或设备码账号，再切换。",
                        "Sign out of the browser or device account before switching.",
                    ));
                }
                if let Some((key, label)) = rename {
                    if session.rename(&key, &label).is_ok() {
                        editor.rename = None;
                        editor.notice.clear();
                    } else {
                        editor.notice = tr(
                            "备注无效或重复，请检查本机存储。",
                            "Invalid or duplicate label. Check local storage.",
                        )
                        .into();
                    }
                }
                if let Some(key) = remove {
                    editor.remove = None;
                    editor.notice = if session.remove(&key).is_ok() {
                        tr("已移除本机账号。", "Account removed.")
                    } else {
                        tr(
                            "移除失败。请先退出账号，再检查本机存储。",
                            "Could not remove account. Sign out and check local storage.",
                        )
                    }
                    .into();
                }
                ui.horizontal_wrapped(|ui| {
                    import = ui.pixel_button(tr("导入 JSON", "Import JSON")).clicked();
                    if ui
                        .pixel_button(tr("粘贴 JSON 字符串", "Paste JSON string"))
                        .clicked()
                    {
                        editor.paste = true;
                        editor.paste_text.clear();
                        editor.notice.clear();
                    }
                    if editor.manual.is_none()
                        && ui.pixel_button(tr("手动添加", "Add manually")).clicked()
                    {
                        editor.manual = Some(Manual::default());
                        editor.notice.clear();
                    }
                    ui.weak(RichText::new("sub2api · AT / RT · Account ID").size(12.));
                });
                editor.fields(ui, session);
                if let Some(key) = login {
                    match session.begin(&key) {
                        Ok(params) => {
                            self.chat.error.clear();
                            editor.notice.clear();
                            self.chat.rpc("account/login/start", params);
                        }
                        Err(_) => {
                            editor.notice = tr(
                                "无法读取账号，请重新连接。",
                                "Account unavailable. Reconnect the engine.",
                            )
                            .into()
                        }
                    }
                }
                if !editor.notice.is_empty() {
                    ui.add_space(4.0);
                    let tone = crate::app::notice::Tone::classify(&editor.notice, false);
                    crate::app::notice::inline_callout(ui, &editor.notice, tone);
                }
            },
        );
        if import {
            self.file_dialog(FileAction::Open, |d| d.add_filter("JSON", &["json"]), |app, path| {
                app.provider_ui.accounts.notice = match app.chat.external_auth.import(&path) {
                    Ok(count) => format!("{} · {count}", tr("已加密导入，选择登录以启用", "Imported securely. Choose Sign in to activate")),
                    Err(_) => tr("导入失败。请检查 JSON 格式、重复账号、AT 和 Account ID。原有账号未更改。", "Import failed. Check the JSON, duplicate accounts, AT and account ID. Existing accounts are unchanged.").into(),
                };
            });
        }
        if self.provider_ui.accounts.paste {
            let ctx = ui.ctx().clone();
            let mut close = false;
            let mut import_pasted = false;
            let editor = &mut self.provider_ui.accounts;
            crate::app::overlay(&ctx, Id::new("paste-chatgpt-account-json")).show(&ctx, |ui| {
                ui.set_max_width((ui.max_rect().width() - 32.0).clamp(280.0, 620.0));
                ui.heading(tr("粘贴账号 JSON", "Paste account JSON"));
                ui.label(tr(
                    "粘贴 AT / RT 和 Account ID 的 JSON。内容只用于本次导入并按本机加密保存。",
                    "Paste the JSON containing AT, RT and Account ID. It is imported once and encrypted on this device.",
                ));
                ui.add_space(6.0);
                ui.add(
                    TextEdit::multiline(&mut editor.paste_text)
                        .desired_rows(10)
                        .desired_width(ui.available_width())
                        .hint_text("{\"accounts\":[{\"credentials\":{...}}]}"),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui.pixel_button(tr("加密导入", "Import securely")).clicked() {
                        import_pasted = true;
                    }
                    if ui.pixel_button(tr("取消", "Cancel")).clicked() {
                        close = true;
                    }
                });
            });
            if import_pasted {
                let text = editor.paste_text.trim().to_owned();
                editor.notice = match self.chat.external_auth.import_json(&text) {
                    Ok(count) => {
                        editor.paste = false;
                        editor.paste_text.clear();
                        format!(
                            "{} · {count}",
                            tr("已加密导入，选择登录以启用", "Imported securely. Choose Sign in to activate")
                        )
                    }
                    Err(_) => tr(
                        "导入失败。请检查 JSON 格式、重复账号、AT 和 Account ID。原有账号未更改。",
                        "Import failed. Check the JSON, duplicate accounts, AT and account ID. Existing accounts are unchanged.",
                    )
                    .into(),
                };
            }
            if close {
                editor.paste = false;
                editor.paste_text.clear();
            }
        }
    }
}
