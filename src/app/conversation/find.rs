use super::*;

#[derive(Clone, Copy, Default, PartialEq)]
enum Jump {
    #[default]
    None,
    First,
    Latest(u8),
    Match(u8),
}

#[derive(Default)]
struct Row {
    first: usize,
    offsets: Vec<usize>,
}

#[derive(Default)]
pub(in crate::app) struct Find {
    thread: Option<String>,
    open: bool,
    focus: bool,
    composing: bool,
    field: Option<Id>,
    query: String,
    indexed: String,
    rows: Vec<Row>,
    dirty_from: usize,
    total: usize,
    cursor: usize,
    jump: Jump,
    start_requested: bool,
    inserted: usize,
    pending_history: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub row: usize,
    offset: usize,
    len: usize,
}

impl Row {
    fn refresh(&mut self, entry: &Entry, needle: &str, fold: bool) {
        self.offsets.clear();
        for (text, base) in [(&entry.label, 0), (&entry.body, entry.label.len())] {
            if text.len() < needle.len() {
                continue;
            }
            // ASCII case folding leaves byte offsets intact for mixed Chinese and English.
            let lowered;
            let source = if fold {
                lowered = text.to_ascii_lowercase();
                lowered.as_str()
            } else {
                text.as_str()
            };
            self.offsets
                .extend(source.match_indices(needle).map(|(at, _)| base + at));
        }
    }
}

impl Find {
    pub(in crate::app) fn open(&mut self, query: &str) {
        *self = Self {
            open: true,
            focus: true,
            query: query.into(),
            ..Default::default()
        };
    }

    pub(super) fn needs_history(&self) -> bool {
        self.start_requested || self.open && !self.composing && !self.query.trim().is_empty()
    }

    fn prepend(&mut self, entries: &[Entry], count: usize) {
        if count == 0 || self.rows.is_empty() || self.query != self.indexed || count > entries.len()
        {
            return;
        }
        let needle = self.indexed.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return;
        }
        let fold = needle.bytes().any(|b| b.is_ascii_alphabetic());
        let mut added = 0;
        let mut prefix = Vec::with_capacity(count);
        for entry in &entries[..count] {
            let mut row = Row {
                first: added,
                ..Default::default()
            };
            row.refresh(entry, &needle, fold);
            added += row.offsets.len();
            prefix.push(row);
        }
        // Keep the selected occurrence on its original text while older
        // results arrive. No rescanning previously indexed message bodies.
        if self.total > 0 {
            self.cursor += added;
        } else if added > 0 {
            self.jump = Jump::Match(3);
        }
        for row in &mut self.rows {
            row.first += added;
        }
        self.total += added;
        self.rows.splice(..0, prefix);
        self.dirty_from = self.dirty_from.saturating_add(count);
    }

    fn refresh(&mut self, entries: &[Entry]) {
        let changed = self.indexed != self.query;
        if changed {
            self.rows.clear();
            self.indexed.clone_from(&self.query);
            self.cursor = 0;
        }
        let dirty = std::mem::replace(&mut self.dirty_from, usize::MAX);
        let start = dirty.min(self.rows.len()).min(entries.len());
        if !changed && start == entries.len() && self.rows.len() == start {
            return;
        }
        let needle = self.indexed.trim().to_ascii_lowercase();
        let old_total = self.total;
        self.total = 0;
        if !needle.is_empty() {
            let fold = needle.bytes().any(|b| b.is_ascii_alphabetic());
            self.rows.resize_with(entries.len(), Row::default);
            if start > 0 {
                let prev = &self.rows[start - 1];
                self.total = prev.first + prev.offsets.len();
            }
            for (row, entry) in self.rows[start..].iter_mut().zip(&entries[start..]) {
                row.refresh(entry, &needle, fold);
                row.first = self.total;
                self.total += row.offsets.len();
            }
        }
        self.cursor = self.cursor.min(self.total.saturating_sub(1));
        if changed || old_total == 0 && self.total > 0 {
            self.jump = if self.total > 0 {
                Jump::Match(3)
            } else {
                Jump::None
            };
        }
    }

    pub(super) fn selected(&self) -> Option<Hit> {
        if self.total == 0 {
            return None;
        }
        let index = self.rows.partition_point(|row| row.first <= self.cursor) - 1;
        let row = &self.rows[index];
        Some(Hit {
            row: index,
            offset: row.offsets[self.cursor - row.first],
            len: self.indexed.trim().len(),
        })
    }

    fn step(&mut self, previous: bool) {
        if self.total > 0 {
            self.cursor = (self.cursor + if previous { self.total - 1 } else { 1 }) % self.total;
            self.jump = Jump::Match(3);
            self.focus = true;
        }
    }

    pub(in crate::app) fn after_send(&mut self) {
        *self = Self {
            jump: Jump::Latest(3),
            ..Default::default()
        };
    }

    pub(super) fn following(&self) -> bool {
        self.jump == Jump::None && self.total == 0
    }

    pub(super) fn target(&self, ui: &Ui, rect: Rect) {
        if matches!(self.jump, Jump::Match(_)) {
            ui.scroll_to_rect(rect, Some(Align::Center));
        }
    }

    pub(super) fn finish_scroll(&mut self, ui: &Ui, start: Pos2) {
        // First locate an estimated offscreen row, then correct for actual
        // heights when its neighbors and the match have entered the viewport.
        match self.jump {
            Jump::First => {
                ui.scroll_to_rect(Rect::from_min_size(start, Vec2::ZERO), Some(Align::Min))
            }
            Jump::Latest(left) => {
                ui.scroll_to_cursor(Some(Align::Max));
                if left > 1 {
                    self.jump = Jump::Latest(left - 1);
                    ui.ctx().request_repaint();
                    return;
                }
            }
            Jump::Match(left) if left > 1 => {
                self.jump = Jump::Match(left - 1);
                ui.ctx().request_repaint();
                return;
            }
            _ => {}
        }
        self.jump = Jump::None;
    }

    fn bar(&mut self, ui: &mut Ui, entries: &[Entry], enabled: bool) -> bool {
        let mut close = false;
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.horizontal_wrapped(|ui| {
            let width = ui.available_width();
            let roomy = width > 420.0;
            if roomy {
                ui.label(RichText::new(tr("查找", "Find")).color(muted(ui)));
            }
            let reserve = if roomy { 306.0 } else { 236.0 };
            let edit = ui.add(
                crate::widgets::TextEdit::singleline(&mut self.query)
                    .hint_text(tr("在当前对话中查找", "Find in conversation"))
                    .desired_width((width - reserve).clamp(68.0, 475.0))
                    .char_limit(512),
            );
            self.field = Some(edit.id);
            if self.focus && enabled {
                edit.request_focus();
                self.focus = false;
            }
            let owns_input = enabled && (edit.has_focus() || edit.lost_focus());
            let mut block_enter = self.composing;
            if owns_input {
                ui.input(|input| {
                    for event in &input.events {
                        if let Event::Ime(ime) = event {
                            block_enter = true;
                            self.composing =
                                matches!(ime, ImeEvent::Enabled | ImeEvent::Preedit(_));
                        }
                    }
                });
            } else {
                self.composing = false;
            }
            if roomy && tool(ui, Icon::Eraser, tr("清空查找", "Clear search")).clicked() {
                self.query.clear();
                self.focus = true;
            }
            self.refresh(entries);
            let position = if self.total == 0 { 0 } else { self.cursor + 1 };
            ui.label(
                RichText::new(format!(
                    "{position}/{}{}",
                    self.total,
                    if self.pending_history { "…" } else { "" }
                ))
                .size(13.0)
                .color(if self.total == 0 && !self.query.trim().is_empty() {
                    ui.visuals().warn_fg_color
                } else {
                    muted(ui)
                }),
            );
            if owns_input && !block_enter {
                ui.input_mut(|input| {
                    close = input.consume_key(Modifiers::NONE, Key::Escape);
                    if input.consume_key(Modifiers::SHIFT, Key::Enter) {
                        self.step(true);
                    } else if input.consume_key(Modifiers::NONE, Key::Enter) {
                        self.step(false);
                    }
                });
            }
            ui.add_enabled_ui(self.total > 0, |ui| {
                if tool(
                    ui,
                    Icon::ArrowLeft,
                    tr("上一处 · Shift+Enter", "Previous · Shift+Enter"),
                )
                .clicked()
                {
                    self.step(true);
                }
                if tool(ui, Icon::ArrowRight, tr("下一处 · Enter", "Next · Enter")).clicked() {
                    self.step(false);
                }
            });
            ui.separator();
            if tool(
                ui,
                Icon::ChevronsUp,
                tr("首条消息 · Ctrl+Home", "First message · Ctrl+Home"),
            )
            .clicked()
            {
                self.jump = Jump::First;
                self.focus = true;
            }
            if tool(
                ui,
                Icon::ChevronsDown,
                tr("最新消息 · Ctrl+End", "Latest message · Ctrl+End"),
            )
            .clicked()
            {
                self.jump = Jump::Latest(3);
                self.focus = true;
            }
            close |= tool(ui, Icon::X, tr("关闭查找 · Esc", "Close find · Esc")).clicked();
        });
        close
    }
}

impl App {
    pub(super) fn find_bar(&mut self, ctx: &Context) {
        let enabled = !self.console.focused(ctx)
            && self.chat.approvals.is_empty()
            && self.nav.manage.is_none()
            && !self.chat.confirm_full_access
            && self.slash.dialog.is_empty()
            && self.side.is_none()
            && !self.files.open
            && !self.changes.visible()
            && !self.shelf.open
            && self.queue.is_none();
        if self
            .find
            .thread
            .as_ref()
            .is_some_and(|id| *id != self.chat.active.id)
        {
            self.find = Find::default();
        }
        if enabled && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F)) {
            if self.find.open {
                self.find.focus = true;
            } else {
                self.find.open("");
            }
        }
        let focused = ctx.memory(|memory| memory.focused());
        if enabled
            && (focused.is_none()
                || focused == self.find.field
                || focused == Some(Id::new("draft")) && self.chat.draft.is_empty())
        {
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::CTRL, Key::Home) {
                    self.find.start_requested = true;
                    self.find.thread = Some(self.chat.active.id.clone());
                    self.find.jump = Jump::First;
                } else if i.consume_key(Modifiers::CTRL, Key::End) {
                    self.find.start_requested = false;
                    self.find.jump = Jump::Latest(3);
                }
            });
        }
        if self.find.start_requested {
            if !self.chat.pages.more() {
                self.find.jump = Jump::First;
                self.find.start_requested = false;
            } else if self.chat.pages.failed || ctx.input(|i| i.raw_scroll_delta.y != 0.) {
                self.find.start_requested = false;
            }
        }
        if !self.find.open {
            return;
        }
        self.find.pending_history = self.chat.pages.more() && !self.chat.pages.failed;
        let added = self.chat.pages.inserted.saturating_sub(self.find.inserted);
        self.find.inserted = self.chat.pages.inserted;
        self.find.prepend(&self.chat.entries, added);
        self.find.dirty_from = self.find.dirty_from.min(std::mem::replace(
            &mut self.chat.search_dirty_from,
            usize::MAX,
        ));
        if self.find.thread.is_none() {
            self.find.thread = Some(self.chat.active.id.clone());
        }
        if enabled && self.find.focus {
            self.focus_draft = false;
        }
        let close = TopBottomPanel::top("conversation-find")
            .frame(
                Frame::NONE
                    .fill(ctx.style().visuals.faint_bg_color)
                    .inner_margin(Margin::symmetric(8, 4)),
            )
            .show(ctx, |ui| {
                ui.add_enabled_ui(enabled, |ui| self.find.bar(ui, &self.chat.entries, enabled))
                    .inner
            })
            .inner;
        if close {
            self.find = Find::default();
            self.focus_draft = true;
        }
    }
}

impl Hit {
    /// Keep collapsed tools and reasoning summaries folded. A short excerpt
    /// surfaces matches inside hidden output without laying out the entire log.
    pub(super) fn highlight(self, ui: &mut Ui, entry: &Entry, mono: bool) -> Rect {
        let (source, at) = if self.offset < entry.label.len() {
            (&entry.label, self.offset)
        } else {
            (&entry.body, self.offset - entry.label.len())
        };
        let Some(found) = source.get(at..at + self.len) else {
            return ui.label(&entry.body).rect;
        };
        let before = &source[..at];
        let after = &source[at + self.len..];
        let compact = !entry.label.is_empty();
        let start = if compact {
            before.char_indices().rev().nth(47).map_or(0, |(i, _)| i)
        } else {
            0
        };
        let end = if compact {
            after.char_indices().nth(64).map_or(after.len(), |(i, _)| i)
        } else {
            after.len()
        };
        let font = if mono {
            TextStyle::Monospace
        } else {
            TextStyle::Body
        };
        let format = TextFormat {
            font_id: font.resolve(ui.style()),
            color: ink(ui),
            ..Default::default()
        };
        let mut job = text::LayoutJob::default();
        if start > 0 {
            job.append("…", 0.0, format.clone());
        }
        job.append(&before[start..], 0.0, format.clone());
        let anchor = job.text.chars().count();
        job.append(
            found,
            0.0,
            TextFormat {
                background: Color32::from_rgb(255, 207, 97),
                color: Color32::from_rgb(38, 32, 16),
                ..format.clone()
            },
        );
        job.append(&after[..end], 0.0, format.clone());
        if end < after.len() {
            job.append("…", 0.0, format);
        }
        let galley = WidgetText::from(job).into_galley(
            ui,
            Some(TextWrapMode::Wrap),
            ui.available_width(),
            font,
        );
        let caret = galley.pos_from_cursor(text::CCursor::new(anchor));
        let response = ui.add(Label::new(galley).selectable(true));
        let rect = caret.translate(response.rect.min.to_vec2());
        #[cfg(test)]
        ui.data_mut(|data| {
            data.insert_temp(Id::new("find-result-geometry"), (rect, ui.clip_rect()))
        });
        rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keyboard_find_navigates_without_sending_and_returns_focus_to_draft() {
        let ctx = Context::default();
        let settings = Settings::default();
        let mut app = App::new(&ctx, settings.clone(), Gateway::new(settings).unwrap());
        app.chat.active.id = "test".into();
        app.chat.draft = "keep me".into();
        app.chat.entries.push(Entry {
            id: "one".into(),
            body: "中文 CODE code".into(),
            ..Default::default()
        });
        let render = |app: &mut App, events| {
            let input = RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(850.0, 690.0))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| app.conversation(ctx));
        };
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        render(&mut app, vec![]);
        render(&mut app, vec![key(Key::F, Modifiers::CTRL)]);
        assert!(app.find.open);
        render(&mut app, vec![Event::Paste("code".into())]);
        assert_eq!(app.find.total, 2);
        render(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(app.find.cursor, 1);
        render(&mut app, vec![key(Key::Enter, Modifiers::SHIFT)]);
        assert_eq!(app.find.cursor, 0);
        render(&mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(!app.find.open);
        assert!(ctx.memory(|m| m.has_focus(Id::new("draft"))));
        assert_eq!(app.chat.draft, "keep me");
        assert!(!app.chat.busy);
    }

    #[test]
    fn reused_text_appends_without_replacing_a_draft() {
        let mut draft = String::new();
        append_to_draft(&mut draft, "已有草稿");
        append_to_draft(&mut draft, "追加一条\n");
        append_to_draft(&mut draft, "English");
        assert_eq!(draft, "已有草稿\n追加一条\nEnglish");
    }

    #[test]
    fn jumps_to_an_unmeasured_result_inside_a_long_virtual_transcript() {
        let ctx = Context::default();
        fonts(&ctx);
        let mut find = Find::default();
        let mut cache = CommonMarkCache::default();
        let mut entries: Vec<_> = (0..1000)
            .map(|i| Entry {
                id: i.to_string(),
                body: if i == 675 {
                    format!("{}目标", "filler line\n".repeat(95))
                } else {
                    format!("message {i}")
                },
                ..Default::default()
            })
            .collect();
        let mut heights = Heights::default();
        let mut render = |find: &mut Find, entries: &mut [Entry], cache: &mut CommonMarkCache| {
            let mut offset = 0.0;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(620.0, 420.0))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let area = ScrollArea::vertical()
                        .stick_to_bottom(find.following())
                        .animated(false)
                        .show(ui, |ui| {
                            let start = ui.next_widget_position();
                            let _ = transcript(
                                ui,
                                entries,
                                cache,
                                false,
                                find,
                                &mut heights,
                                (&mut Default::default(), None),
                            );
                            find.finish_scroll(ui, start);
                        });
                    offset = area.state.offset.y;
                });
            });
            offset
        };
        render(&mut find, &mut entries, &mut cache);
        assert!(entries[675].size.is_none());
        find.open("目标");
        find.refresh(&entries);
        for _ in 0..4 {
            render(&mut find, &mut entries, &mut cache);
        }
        let (caret, clip) = ctx.data(|d| {
            d.get_temp::<(Rect, Rect)>(Id::new("find-result-geometry"))
                .unwrap()
        });
        assert!(
            clip.y_range().contains(caret.center().y),
            "{caret:?} outside {clip:?}"
        );
        assert!(entries.iter().filter(|e| e.size.is_some()).count() < 100);
        find.jump = Jump::First;
        assert_eq!(render(&mut find, &mut entries, &mut cache), 0.0);
        find.jump = Jump::Latest(3);
        assert!(render(&mut find, &mut entries, &mut cache) > 40000.0);
    }

    #[test]
    fn search_tracks_replaced_text_appends_and_shrinks() {
        let mut entries: Vec<_> = (0..1000)
            .map(|_| Entry {
                body: "abc".into(),
                ..Default::default()
            })
            .collect();
        let mut find = Find::default();
        find.open("abc");
        find.refresh(&entries);
        find.refresh(&entries);
        assert_eq!(find.total, 1000);
        entries[480].body.replace_range(.., "xyz");
        find.dirty_from = 480;
        find.refresh(&entries);
        assert_eq!(find.total, 999);
        find.cursor = 480;
        assert_eq!(find.selected().unwrap().row, 481);
        entries.truncate(23);
        find.refresh(&entries);
        assert_eq!(find.selected().unwrap().row, 22);
        entries.push(Entry {
            body: "abc ABC".into(),
            ..Default::default()
        });
        find.refresh(&entries);
        assert_eq!(find.total, 25);
        entries.clear();
        find.refresh(&entries);
        assert!(find.selected().is_none());
    }

    #[test]
    fn finds_mixed_text_per_occurrence_and_updates_streamed_rows() {
        let mut find = Find::default();
        let mut entries = vec![
            Entry {
                body: "你好RuSt Rust".into(),
                ..Default::default()
            },
            Entry {
                body: "unrelated".into(),
                ..Default::default()
            },
            Entry {
                label: "RUST".into(),
                body: "rust".into(),
                ..Default::default()
            },
        ];
        find.open("rust");
        find.refresh(&entries);
        assert_eq!(find.total, 4);
        assert_eq!(find.selected().unwrap().offset, "你好".len());
        find.step(true);
        let hit = find.selected().unwrap();
        assert_eq!((hit.row, hit.offset), (2, 4));
        find.step(false);
        assert_eq!(find.cursor, 0);
        find.step(false);
        assert_eq!(find.selected().unwrap().offset, "你好RuSt ".len());
        let first_allocation = find.rows[0].offsets.as_ptr();
        entries[2].body.push_str(" Rust");
        find.dirty_from = 2;
        find.refresh(&entries);
        assert_eq!(find.total, 5);
        assert_eq!(find.rows[0].offsets.as_ptr(), first_allocation);
        entries[2].body = "unrelated".into();
        find.dirty_from = 2;
        find.refresh(&entries);
        assert_eq!(find.total, 3);
        find.query = "你好".into();
        find.refresh(&entries);
        assert_eq!(find.total, 1);
        assert_eq!(find.selected().unwrap().len, "你好".len());
        find.query.clear();
        find.refresh(&entries);
        assert!(find.selected().is_none());
    }
}
