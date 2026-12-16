use super::*;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub(in crate::app) enum Scope {
    #[default]
    Content,
    Project,
    Archive,
}

impl App {
    pub(in crate::app) fn browse_archive(&mut self, term: &str) {
        self.page = Page::Chat;
        self.sidebar = true;
        self.nav.searching = true;
        self.nav.search_scope = Scope::Archive;
        self.nav.search_time = None;
        self.chat.invalidate_search();
        self.search = term.into();
        self.focus_search = true;
    }

    pub(super) fn history_modes(&mut self, ui: &mut Ui) -> bool {
        if std::mem::take(&mut self.chat.library.restored) {
            self.notice = tr(
                "已恢复会话，可从项目历史打开。",
                "Restored. Open it from the project history.",
            )
            .into();
        }
        if !self.nav.searching {
            return false;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (kind, label) in [
                (Scope::Content, tr("全文", "Content")),
                (Scope::Project, tr("项目", "Project")),
                (Scope::Archive, tr("归档", "Archived")),
            ] {
                if ui
                    .pixel_selectable_label(self.nav.search_scope == kind, label)
                    .clicked()
                {
                    self.nav.search_scope = kind;
                    self.nav.search_time = None;
                    self.chat.invalidate_search();
                    self.focus_search = true;
                }
            }
            if self.nav.search_scope != Scope::Project
                && tool(ui, Icon::RefreshCw, tr("重新搜索", "Search again")).clicked()
            {
                self.chat.invalidate_search();
            }
        });
        self.nav.search_scope == Scope::Archive
            || (self.nav.search_scope == Scope::Content && !self.search.trim().is_empty())
    }

    pub(super) fn history_results(&mut self, ui: &mut Ui, height: f32) -> Option<Thread> {
        let archived = self.nav.search_scope == Scope::Archive;
        let term = self.search.trim();
        if let Some(left) = self
            .nav
            .search_time
            .and_then(|t| Duration::from_millis(260).checked_sub(t.elapsed()))
        {
            ui.ctx().request_repaint_after(left);
            ui.allocate_space(vec2(1.0, height));
            return None;
        }
        self.nav.search_time = None;
        if self
            .chat
            .library
            .query
            .as_ref()
            .is_none_or(|(key, old)| key != term || *old != archived)
        {
            self.chat.search_history(term, archived, false);
        }
        let mut open = None;
        let mut action = None;
        let mut restore = None;
        let mut more = false;
        let view = &self.chat.library;
        ScrollArea::vertical()
            .id_salt(("matches", term, archived))
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !view.error.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, &view.error);
                } else if view.request.is_none() && view.hits.is_empty() {
                    ui.weak(if archived {
                        tr("没有匹配的归档会话", "No archived chats found")
                    } else {
                        tr("没有匹配的会话", "No matching chats")
                    });
                }
                for (thread, snippet) in &view.hits {
                    ui.push_id(&thread.id, |ui| {
                        let label = short(&thread.title, 33);
                        if archived {
                            ui.add(Label::new(RichText::new(label).strong()).truncate())
                                .on_hover_text(&thread.title);
                        } else {
                            if let Some(choice) = actions::history_row(
                                ui,
                                &self.chat,
                                thread,
                                self.settings.pinned.contains(&thread.id),
                                (false, None),
                                ("", 0, 0),
                                self.nav.selection.as_ref(),
                            ) {
                                if choice == actions::Action::Open {
                                    open = Some(thread.clone());
                                } else {
                                    action = Some((thread.clone(), choice));
                                }
                            }
                        }
                        if !snippet.trim().is_empty() {
                            ui.add(
                                Label::new(
                                    RichText::new(short(&snippet.replace(['\r', '\n'], " "), 78))
                                        .small(),
                                )
                                .wrap(),
                            )
                            .on_hover_text(snippet);
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.weak(short(
                                file_name(&thread.cwd),
                                if archived { 12 } else { 19 },
                            ))
                            .on_hover_text(&thread.cwd);
                            if archived {
                                if ui
                                    .pixel_small_button(tr("永久删除…", "Delete permanently…"))
                                    .clicked()
                                {
                                    action = Some((thread.clone(), actions::Action::Delete));
                                }
                                ui.add_enabled_ui(view.restoring.is_none(), |ui| {
                                    if ui.pixel_small_button(tr("恢复", "Restore")).clicked() {
                                        restore = Some(thread.id.clone());
                                    }
                                });
                            } else {
                                ui.small(age(thread.updated));
                            }
                        });
                        ui.separator();
                    });
                }
                if view.request.is_some() || view.restoring.is_some() {
                    ui.spinner();
                } else if view.cursor.is_some()
                    && ui.pixel_button(crate::i18n::text("加载更多")).clicked()
                {
                    more = true;
                }
            });
        if let Some(id) = restore {
            self.chat.restore_archived(&id);
        }
        if more {
            self.chat.search_history(term, archived, true);
        }
        if let Some((thread, choice)) = action {
            self.history_action(thread, choice);
        }
        open
    }
}
