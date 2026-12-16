use super::*;
use crate::chat::{Activity, unwrap_shell};

pub(super) fn preview(entry: &Entry) -> &str {
    let text = if let Some(s) = entry.caption.as_deref() {
        s
    } else if entry.activity == Some(Activity::Command) {
        unwrap_shell(entry.label.trim())
    } else {
        &entry.label
    };
    text.lines()
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| tr("命令", "Command"))
}

fn line_summary(lines: usize) -> String {
    match (lines, crate::i18n::english()) {
        (0, _) => tr("无文本输出", "No text").to_owned(),
        (1, true) => "1 line".to_owned(),
        (_, true) => format!("{lines} lines"),
        (_, false) => format!("{lines} 行输出"),
    }
}

fn status(entry: &Entry) -> Option<(Option<crate::chat::Outcome>, String)> {
    use crate::chat::Outcome::*;
    if entry.running {
        return Some((Some(Running), tr("运行中", "Running").into()));
    }
    if entry.command.is_some_and(|c| c.declined) {
        return Some((None, tr("已拒绝", "Declined").into()));
    }
    if entry.failed && entry.activity.is_some() {
        let mut text = tr("失败", "Failed").to_owned();
        if let Some(code) = entry.command.and_then(|c| c.exit) {
            text.push_str(&format!(" ({code})"));
        }
        if let Some(c) = entry.command {
            text.push_str(&format!(" · {}", line_summary(c.lines)));
        }
        return Some((Some(Error), text));
    }
    entry.command.map(|result| {
        (
            Some(Finished),
            format!("{} · {}", tr("完成", "Done"), line_summary(result.lines)),
        )
    })
}

pub(super) fn caption(ui: &Ui, entry: &Entry) -> std::sync::Arc<eframe::egui::Galley> {
    let mut job = eframe::egui::text::LayoutJob::default();
    let decoration = ui.spacing().indent + ui.spacing().button_padding.x * 2. + 6.;
    job.wrap.max_width = (ui.available_width() - decoration).max(36.);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let mut gap = 0.;
    if let Some((state, label)) = status(entry) {
        let color = state.map_or_else(
            || muted(ui),
            |state| super::super::shell::status_badge(ui, state).1,
        );
        job.append(
            &label,
            0.,
            TextFormat::simple(TextStyle::Small.resolve(ui.style()), color),
        );
        gap = 10.;
    }
    // Cap work even for an entire shell script on a single line.
    let text = short(
        preview(entry),
        (job.wrap.max_width / 4.).clamp(8., 640.) as usize,
    );
    job.append(
        &text,
        gap,
        TextFormat::simple(
            TextStyle::Monospace.resolve(ui.style()),
            if entry.failed {
                ui.visuals().error_fg_color
            } else {
                muted(ui)
            },
        ),
    );
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

pub(super) fn art(entry: &Entry) -> Art {
    match entry.activity {
        Some(Activity::Mcp) => Art::Plugin,
        Some(Activity::Tool) => Art::Chip,
        Some(Activity::Command) => {
            let cmd = preview(entry);
            if cmd.starts_with("cargo test")
                || cmd.starts_with("pytest")
                || cmd.starts_with("npm test")
            {
                Art::Flask
            } else if cmd.starts_with("Get-Content ")
                || cmd.starts_with("cat ")
                || cmd.starts_with("type ")
            {
                Art::Files
            } else if cmd.starts_with("rg ")
                || cmd.starts_with("grep ")
                || cmd.starts_with("Select-String ")
            {
                Art::Search
            } else if cmd.starts_with("git ") {
                Art::Network
            } else {
                Art::Terminal
            }
        }
        _ if entry.summary => Art::Chip,
        _ if let Some(i) = entry.agent_slot => super::children::agent_art(i),
        _ if entry.label.starts_with("Collaboration ·") || entry.label.starts_with("协作 ·") => {
            Art::Network
        }
        Some(Activity::Search) => Art::Search,
        Some(Activity::Skill) => Art::Star,
        Some(Activity::Instructions) => Art::Files,
        _ if entry.file_change => Art::Files,
        _ => Art::Chat,
    }
}
fn title(rows: &[Entry]) -> (String, &Entry, bool) {
    let n = rows.len();
    let mut text = match (rows[0].activity, crate::i18n::english()) {
        (Some(Activity::Skill), true) => format!("{n} skill reads"),
        (Some(Activity::Skill), false) => format!("读取技能 {n} 次"),
        (Some(Activity::Instructions), true) => format!("{n} instruction reads"),
        (Some(Activity::Instructions), false) => format!("读取指令 {n} 次"),
        (Some(Activity::Mcp), true) => format!("{n} MCP calls"),
        (Some(Activity::Mcp), false) => format!("{n} 次 MCP 调用"),
        (Some(Activity::Command), true) => format!("{n} commands"),
        (Some(Activity::Search), true) => format!("{n} searches"),
        (_, true) => format!("{n} tool calls"),
        (Some(Activity::Command), false) => format!("{n} 条命令"),
        (Some(Activity::Search), false) => format!("{n} 次搜索"),
        (_, false) => format!("{n} 次工具调用"),
    };
    let mut running = None;
    let mut failed = None;
    let mut failures = 0;
    for item in rows {
        if item.running {
            running = Some(item);
        }
        if item.failed {
            failed = Some(item);
            failures += 1;
        }
    }
    if running.is_some() {
        text.push_str(tr(" · 运行中", " · Running"));
    }
    if failures > 0 {
        if crate::i18n::english() {
            text.push_str(&format!(" · {failures} failed"));
        } else {
            text.push_str(&format!(" · {failures} 次失败"));
        }
    }
    if failures == 0
        && running.is_none()
        && let Some(total) = rows.iter().try_fold(0usize, |sum, r| {
            r.command.map(|c| sum.saturating_add(c.lines))
        })
    {
        text.push_str(&format!(
            " · {} · {}",
            tr("完成", "Done"),
            line_summary(total)
        ));
    }
    (
        text,
        running.or(failed).unwrap_or(&rows[n - 1]),
        failures > 0,
    )
}

pub(super) fn header(ui: &mut Ui, rows: &[Entry]) -> bool {
    let first = &rows[0];
    let (status, detail, failed) = title(rows);
    let font = TextStyle::Button.resolve(ui.style());
    let height = (font.size + 12.).max(30.);
    let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let id = ui.id().with(("activity", &first.turn_id, &first.id));
    let phase = ease(ui.ctx().animate_bool(id, first.expanded));
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let tone = if failed {
        ui.visuals().error_fg_color
    } else if detail.running {
        super::super::shell::status_badge(ui, crate::chat::Outcome::Running).1
    } else {
        ink(ui)
    };
    if res.hovered() || res.has_focus() {
        painter.rect_filled(rect, 4, ink(ui).gamma_multiply(0.055));
    }
    let left = rect.left_center();
    pixel::paint(ui, art(first), left + vec2(12., 0.), 23., 0.);
    let arrow = left + vec2(37., 0.);
    let rot = eframe::egui::emath::Rot2::from_angle(phase * std::f32::consts::FRAC_PI_2);
    painter.add(Shape::line(
        [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)]
            .map(|v| arrow + rot * v)
            .to_vec(),
        Stroke::new(1.7_f32, muted(ui)),
    ));
    let max_width = (rect.width() - 54.).max(1.);
    let mut job = eframe::egui::text::LayoutJob::default();
    job.wrap.max_width = max_width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.append(&status, 0., TextFormat::simple(font.clone(), tone));
    if !first.expanded {
        let excerpt = short(
            preview(detail).trim_start_matches("MCP · "),
            (max_width / 4.).clamp(8., 640.) as usize,
        );
        job.append(
            &excerpt,
            14.,
            TextFormat::simple(FontId::monospace(font.size.min(14.)), muted(ui)),
        );
    }
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let res = if galley.elided {
        res.on_hover_text(&status)
    } else {
        res
    };
    painter.galley(left + vec2(52., -galley.size().y * 0.5), galley, tone);
    res.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::CollapsingHeader,
            ui.is_enabled(),
            first.expanded,
            &status,
        )
    });
    res.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn show_command_after_windows_or_posix_shell() {
        for (cmd, expected) in [
            (
                r#""C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe" -Command "Get-Content README.md""#,
                "Get-Content README.md",
            ),
            (
                r#""C:\Program Files\PowerShell\7\pwsh.EXE" -NoProfile -c 'cargo test'"#,
                "cargo test",
            ),
            ("cmd /d /s /c git diff", "git diff"),
            ("/usr/bin/bash -lc 'ls -la'", "ls -la"),
            ("rg -c foo", "rg -c foo"),
            (
                "pwsh -File script.ps1 -c abc",
                "pwsh -File script.ps1 -c abc",
            ),
        ] {
            assert_eq!(unwrap_shell(cmd), expected);
        }
    }
    #[test]
    fn output_is_separate_from_status_and_setup_is_only_hidden_in_preview() {
        let setup = "[Console]::OutputEncoding = [Text.UTF8Encoding]::new(); $OutputEncoding = [Text.UTF8Encoding]::new(); ";
        let raw = format!("powershell.exe -Command \"{setup}rg choice\"");
        let item = |out: &str, code: i32| {
            Entry::parse(
                &serde_json::json!({
                    "type":"commandExecution", "command":raw, "status":"completed",
                    "aggregatedOutput":out, "exitCode":code
                }),
                "turn",
            )
            .unwrap()
        };
        let a = item("", 0);
        assert_eq!(preview(&a), "rg choice");
        assert_eq!(a.label, raw);
        assert_eq!(unwrap_shell(setup), setup);
        assert!(a.body.is_empty());
        assert!(status(&a).unwrap().1.contains(&line_summary(0)));
        let b = item("good\r\nnext\n", 0);
        assert_eq!(b.body, "good\r\nnext\n");
        assert!(status(&b).unwrap().1.contains(&line_summary(2)));
        assert!(title(&[a, b]).0.contains(&line_summary(2)));
        let c = item("invalid option", -1);
        assert!(status(&c).unwrap().1.contains("(-1)"));
        assert!(c.failed);
        assert_eq!(c.body, "invalid option");
        let mut in_progress = Entry {
            running: true,
            ..Default::default()
        };
        assert!(matches!(
            status(&in_progress),
            Some((Some(crate::chat::Outcome::Running), _))
        ));
        in_progress.running = false;
        assert!(status(&in_progress).is_none());
    }
    #[test]
    fn failure_cannot_be_masked_by_a_later_success() {
        let mut rows: Vec<_> = (0..5)
            .map(|i| Entry {
                activity: Some(Activity::Command),
                label: i.to_string(),
                failed: i == 2,
                ..Default::default()
            })
            .collect();
        let (_, item, bad) = title(&rows);
        assert!(bad);
        assert_eq!(item.label, "2");
        rows[4].running = true;
        let (_, item, bad) = title(&rows);
        assert!(bad && item.running);
    }
}
