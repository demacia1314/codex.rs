//! All workspace entry points share selection, draft and task semantics.
use super::*;
use eframe::egui::emath::RectAlign;

enum Choice {
    Existing(String),
    Add,
    Remote,
}

fn project_row(ui: &mut Ui, path: &str, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(path);
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, path));
    let hot = ui
        .ctx()
        .animate_bool(response.id, response.hovered() || response.has_focus());
    let color = accent(ui);
    let p = ui.painter();
    if selected || hot > 0. {
        crate::widgets::panel(
            p,
            rect,
            color.gamma_multiply(if selected {
                0.12 + hot * 0.06
            } else {
                hot * 0.08
            }),
            Stroke::new(1_f32, color.gamma_multiply(0.27 * hot)),
        );
    }
    pixel::paint(
        ui,
        if selected {
            Art::MintFolder
        } else {
            Art::Folder
        },
        rect.left_center() + vec2(17., 0.),
        21.,
        hot,
    );
    let name = file_name(path);
    let parent = path.strip_suffix(name).unwrap_or_default();
    let left = rect.left() + 36.;
    let width = (rect.width() - 62.).max(1.);
    for (s, size, ink, offset) in [
        (
            if name.is_empty() { path } else { name },
            14.,
            if selected { color } else { ink(ui) },
            if parent.is_empty() { 0. } else { -9. },
        ),
        (parent, 12., muted(ui), 9.),
    ] {
        if s.is_empty() {
            continue;
        }
        let mut job = text::LayoutJob::simple(s.to_owned(), FontId::proportional(size), ink, width);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = p.layout_job(job);
        let y = rect.center().y + offset - galley.size().y * 0.5;
        p.galley(pos2(left, y), galley, ink);
    }
    if selected {
        p.text(
            rect.right_center() - vec2(15., 0.),
            Align2::CENTER_CENTER,
            char::from(Icon::Check),
            FontId::new(16., FontFamily::Name("icons".into())),
            color,
        );
    }
    response.clicked()
}

impl App {
    pub(in crate::app) fn workspace_dropdown(
        &mut self,
        ui: &mut Ui,
        response: Response,
        welcome: bool,
    ) {
        if self.chat.busy && self.chat.turn.is_empty() {
            response.on_disabled_hover_text(tr(
                "任务结束后可切换工作区",
                "Switch workspaces after the turn finishes",
            ));
            return;
        }
        let cwd = &self.chat.active.cwd;
        let tip = tr("切换工作区", "Switch workspace");
        let response = response.on_hover_text(format!("{tip}\n{cwd}").trim_end());
        #[cfg(any(test, feature = "ui-smoke"))]
        {
            let probe = (
                response.rect.center(),
                Popup::default_response_id(&response),
            );
            let name = if welcome {
                "welcome-workspace-picker"
            } else {
                "workspace-picker"
            };
            ui.data_mut(|d| d.insert_temp(Id::new(name), probe));
        }
        let mut choice = None;
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - 40.).clamp(216., 344.);
        let align = if welcome {
            RectAlign::BOTTOM
        } else {
            RectAlign::TOP_START
        };
        let frame = Frame::popup(ui.style()).fill(ui.visuals().window_fill().to_opaque());
        Popup::menu(&response)
            .align(align)
            .width(width)
            .frame(frame)
            .show(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 3.;
                ui.add_space(2.);
                ui.horizontal(|ui| {
                    ui.add_space(6.);
                    ui.strong(tr("工作目录", "Working folder"));
                });
                let projects = workspace_choices(cwd, &self.settings.projects, &self.chat.history);
                if !projects.is_empty() {
                    ui.separator();
                    let above = response.rect.top() - screen.top();
                    let below = screen.bottom() - response.rect.bottom();
                    let space = if welcome && below >= 210. {
                        below
                    } else {
                        above.max(below)
                    };
                    // Fit whole rows at rest and keep the two actions reachable.
                    let rows = ((space - 140.) / 47.).floor().clamp(1., 6.);
                    ScrollArea::vertical()
                        .max_height(rows * 47. - 3.)
                        .min_scrolled_height(44.)
                        .id_salt(("workspace-list", response.id))
                        .show_rows(ui, 44., projects.len(), |ui, range| {
                            for &path in &projects[range] {
                                if project_row(ui, path, path == cwd) {
                                    choice = Some(Choice::Existing(path.to_owned()));
                                    ui.close();
                                }
                            }
                        });
                }
                ui.separator();
                if actions::item(
                    ui,
                    Icon::FolderOpen,
                    tr("添加其他文件夹…", "Add another folder…"),
                    "",
                    false,
                ) {
                    choice = Some(Choice::Add);
                }
                if actions::item(
                    ui,
                    Icon::Monitor,
                    tr("远程设备…", "Remote computer…"),
                    "Link",
                    false,
                ) {
                    choice = Some(Choice::Remote);
                }
            });
        match choice {
            Some(Choice::Existing(path)) => self.select_workspace(path),
            Some(Choice::Add) => self.project(),
            Some(Choice::Remote) => {
                self.devices.browse_projects();
                self.open_link(ui.ctx());
            }
            None => {}
        }
    }
}
