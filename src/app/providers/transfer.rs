use super::*;
use crate::config::provider_archive::{self, Import, Problem};

enum Complete {
    Saved,
    Loaded(Import),
}

#[derive(Default)]
pub(super) struct Transfer {
    job: Option<mpsc::Receiver<Result<Complete, Problem>>>,
    preview: Option<Preview>,
}

struct Preview {
    encrypted: bool,
    rows: Vec<Candidate>,
}

struct Candidate {
    provider: Provider,
    selected: bool,
    conflict: bool,
    shared_aliases: usize,
}

fn endpoint(provider: &Provider) -> String {
    reqwest::Url::parse(provider.base.trim())
        .map(|url| url.to_string().trim_end_matches('/').to_owned())
        .unwrap_or_else(|_| provider.base.trim().trim_end_matches('/').to_owned())
}

impl Preview {
    fn new(import: Import, existing: &[Provider]) -> Self {
        let mut names: HashSet<_> = existing
            .iter()
            .map(|p| p.display_name().to_lowercase())
            .collect();
        let mut addresses: HashSet<_> = existing.iter().map(endpoint).collect();
        let mut aliases: HashSet<_> = existing
            .iter()
            .flat_map(|p| p.mappings().map(|(alias, _)| alias.to_owned()))
            .collect();
        let mut rows = Vec::with_capacity(import.providers.len());
        for mut provider in import.providers {
            let mut suffix = 1;
            let original = provider.name.clone();
            while !names.insert(provider.name.to_lowercase()) {
                suffix += 1;
                provider.name = format!("{original} ({suffix})");
            }
            let conflict = !addresses.insert(endpoint(&provider)) || suffix > 1;
            let shared_aliases = provider
                .mappings()
                .filter(|(alias, _)| !aliases.insert((*alias).into()))
                .count();
            rows.push(Candidate {
                provider,
                selected: !conflict,
                conflict,
                shared_aliases,
            });
        }
        Self {
            encrypted: import.encrypted,
            rows,
        }
    }

    fn append(self, draft: &mut Vec<Provider>) -> usize {
        let first = draft.len();
        draft.extend(
            self.rows
                .into_iter()
                .filter(|entry| entry.selected)
                .map(|entry| entry.provider),
        );
        draft.len() - first
    }

    fn show(&mut self, ctx: &Context) -> Option<bool> {
        let mut choice = None;
        let dialog = crate::app::overlay(ctx,Id::new("provider-import-preview")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 100.0).clamp(360.0, 650.0));
            ui.heading(if self.encrypted {
                tr("预览加密备份", "Preview encrypted backup")
            } else {
                tr("预览 JSON 模板", "Preview JSON template")
            });
            ui.label(if self.encrypted {
                tr("包含密钥。新条目默认停用，保存后才写入本机设置。", "Includes keys. Entries start disabled. Save to persist changes.")
            } else {
                tr("不含密钥。新条目默认停用，需自行填写密钥并保存。", "No keys included. Entries start disabled. Add keys and save.")
            });
            if self.rows.iter().any(|r| r.conflict) {
                ui.colored_label(ui.visuals().warn_fg_color, tr(
                    "同名或同地址的条目默认跳过。勾选可作为副本追加，重名时自动编号。",
                    "Matching names or addresses are skipped by default. Select to append a copy. Duplicate names are numbered."
                ));
            }
            ui.separator();
            ScrollArea::vertical().max_height((ctx.content_rect().height() - 340.0).clamp(110.0,420.0))
                .show(ui, |ui| {
                    for (i, entry) in self.rows.iter_mut().enumerate() {
                        ui.push_id(i, |ui| {
                            let p = &entry.provider;
                            ui.horizontal_wrapped(|ui| {
                                ui.pixel_checkbox(&mut entry.selected, short(&p.name, 38)).on_hover_text(&p.name);
                                if entry.conflict {
                                    ui.colored_label(ui.visuals().warn_fg_color, tr("冲突", "Conflict"));
                                }
                                ui.weak(if p.chat_api { "Chat Completions" } else { "Responses" });
                            });
                            ui.label(short(&p.base, 74)).on_hover_text(&p.base);
                            ui.horizontal_wrapped(|ui| {
                                ui.small(format!("{} {} · {} {} · {} {}", tr("模型", "Models"), p.models.len(),
                                    tr("权重", "Weight"), p.weight, tr("重合别名", "Shared aliases"), entry.shared_aliases));
                                if self.encrypted {
                                    ui.small(format!("Key × {}", p.keys.iter().filter(|k| !k.is_empty()).count()));
                                }
                            });
                            ui.separator();
                        });
                    }
                });
            let count = self.rows.iter().filter(|r| r.selected).count();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{count} / {}", self.rows.len()));
                if ui.pixel_button(tr("取消", "Cancel")).clicked() {
                    choice = Some(false);
                }
                if count > 0 && primary(ui, tr("追加到草稿", "Append to draft")).clicked() {
                    choice = Some(true);
                }
            });
        });
        if dialog.should_close() {
            Some(false)
        } else {
            choice
        }
    }
}

fn message(problem: Problem) -> String {
    match problem {
        Problem::File => tr("文件读写失败，请检查路径和权限。", "Unable to read or write the file. Check the path and permissions."),
        Problem::Exists => tr("文件已存在，请换一个文件名。", "File already exists. Choose a different name."),
        Problem::Size => tr("文件上限 4 MiB，请选择含 1 至 256 个供应商的文件。", "Use a file up to 4 MiB with 1–256 providers."),
        Problem::Invalid => tr("供应商文件格式或版本不受支持。", "Invalid provider file or unsupported version."),
        Problem::Encryption => tr("无法加密或解密。请使用原 Windows 用户并检查备份是否损坏。", "Encryption failed. Use the original Windows account and check the backup."),
        Problem::Secrets => tr("JSON 模板不能包含密钥。请检查名称、地址和模型映射，或使用加密备份。", "Keys are not allowed in templates. Check names, URLs and mappings or use an encrypted backup."),
        Problem::Row(i) => return if crate::i18n::english() {
            format!("Invalid provider #{i}. Check the URL, keys, mappings and weight (1–100).")
        } else {
            format!("第 {i} 个供应商无效，请检查地址、密钥、映射和权重（1–100）。")
        },
    }.into()
}

impl super::Editor {
    pub(in crate::app) fn transfer_busy(&self) -> bool {
        self.transfer.job.is_some() || self.transfer.preview.is_some()
    }
}

impl Transfer {
    fn run(
        &mut self,
        ctx: &Context,
        task: impl FnOnce() -> Result<Complete, Problem> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        let ctx = ctx.clone();
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(task());
            ctx.request_repaint();
        });
    }
}

impl App {
    pub(super) fn provider_transfer_controls(&mut self, ui: &mut Ui) {
        if self.provider_ui.transfer.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("正在处理供应商文件…", "Processing providers…"));
            });
            return;
        }
        ui.vertical(|ui| {
            ui.add_enabled_ui(self.discovery.is_none(), |ui| {
                if ui
                    .pixel_button(tr("导入供应商", "Import providers"))
                    .clicked()
                {
                    ui.close();
                    self.file_dialog(
                        FileAction::Open,
                        |d| {
                            d.add_filter(
                                tr("供应商模板或加密备份", "Template or encrypted backup"),
                                &["json", "dpapi"],
                            )
                        },
                        |app, path| {
                            app.provider_ui.transfer.run(&app.ctx, move || {
                                provider_archive::read(&path).map(Complete::Loaded)
                            });
                        },
                    );
                }
            });
            if !self.settings.providers.is_empty() {
                ui.separator();
                ui.weak(tr("导出已保存的配置", "Export saved providers"));
                for (encrypted, label, ext, hint) in [
                    (
                        false,
                        tr("JSON 模板", "JSON template"),
                        "json",
                        tr(
                            "不含密钥。分享前请检查地址、名称和模型。",
                            "No keys. Review URLs, names and models before sharing.",
                        ),
                    ),
                    (
                        true,
                        tr("加密备份", "Encrypted backup"),
                        "dpapi",
                        tr(
                            "包含密钥，仅供原 Windows 用户恢复。",
                            "Includes keys. Restore with the original Windows account.",
                        ),
                    ),
                ] {
                    if ui.pixel_button(label).on_hover_text(hint).clicked() {
                        ui.close();
                        self.file_dialog(
                            FileAction::Save,
                            |d| {
                                d.set_title(hint)
                                    .add_filter(label, &[ext])
                                    .set_file_name(format!("codex-rs-providers.{ext}"))
                            },
                            move |app, path| {
                                let providers = app.settings.providers.clone();
                                app.provider_ui.transfer.run(&app.ctx, move || {
                                    provider_archive::write(&path, &providers, encrypted)?;
                                    Ok(Complete::Saved)
                                });
                            },
                        );
                    }
                }
            }
        });
        ui.add_space(4.0);
    }
}

impl App {
    pub(super) fn poll_provider_transfer(&mut self, ctx: &Context) {
        let transfer = &mut self.provider_ui.transfer;
        if let Some(job) = &transfer.job {
            let outcome = match job.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err(Problem::File),
            };
            transfer.job = None;
            match outcome {
                Ok(Complete::Loaded(file)) => {
                    self.notice.clear();
                    transfer.preview = Some(Preview::new(file, &self.edit.providers));
                }
                Ok(Complete::Saved) => {
                    self.notice = tr("已导出供应商配置。", "Providers exported.").into();
                }
                Err(problem) => self.notice = message(problem),
            }
            ctx.request_repaint();
        }
        let Some(preview) = &mut transfer.preview else {
            return;
        };
        let Some(confirmed) = preview.show(ctx) else {
            return;
        };
        let Some(preview) = transfer.preview.take() else {
            return;
        };
        if confirmed {
            let first = self.edit.providers.len();
            let count = preview.append(&mut self.edit.providers);
            if count > 0 {
                self.provider_ui.index = first;
                self.provider_ui.mappings = false;
                self.provider_ui.search.clear();
                self.provider_ui.reset_scroll = true;
                self.notice = if crate::i18n::english() {
                    format!("{count} disabled providers added to the draft. Save to apply.")
                } else {
                    format!("已追加 {count} 个停用的供应商到草稿，请检查后保存。")
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(name: &str, base: &str, alias: &str) -> Provider {
        Provider {
            name: name.into(),
            base: base.into(),
            models: vec![Mapping::parse(alias)],
            enabled: false,
            ..Default::default()
        }
    }

    #[test]
    fn preview_leaves_existing_routes_unchanged_and_only_appends_selected_drafts() {
        let mut original = provider("One", "https://one.invalid/v1", "coding");
        original.enabled = true;
        let saved = Settings {
            providers: vec![original.clone()],
            strategy: Strategy::Pinned(original.id.clone()),
            ..Default::default()
        };
        let mut draft = saved.clone();
        let import = Import {
            encrypted: false,
            providers: vec![
                provider("one", "https://two.invalid", "alias"),
                provider("Same origin", "https://ONE.invalid:443/v1/", "coding"),
                provider("Unique", "https://three.invalid", "coding"),
                provider("Unique", "https://four.invalid", "other"),
            ],
        };
        let mut preview = Preview::new(import, &draft.providers);
        assert_eq!(
            preview.rows.iter().map(|r| r.selected).collect::<Vec<_>>(),
            [false, false, true, false]
        );
        assert_eq!(preview.rows[2].shared_aliases, 1);
        assert_eq!(preview.rows[0].provider.name, "one (2)");
        assert_eq!(preview.rows[3].provider.name, "Unique (2)");
        assert!(draft == saved);
        preview.rows[0].selected = true;
        assert_eq!(preview.append(&mut draft.providers), 2);
        assert!(
            saved.providers.as_slice() == std::slice::from_ref(&original)
                && draft.providers[0] == original
        );
        assert!(draft.providers[1..].iter().all(|p| !p.enabled));
        assert!(draft.strategy == saved.strategy);
        assert_eq!(saved.active().count(), 1);
        let after_save = saved.provider_changes(&draft, None).unwrap();
        assert_eq!(after_save.providers.len(), 3);
        assert_eq!(after_save.models(), ["coding"]);
    }
}
