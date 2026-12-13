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
        _ if let Some(id) = entry.agent_id.as_deref() => Art::agent(id),
        _ if entry.label.starts_with("Collaboration ·") || entry.label.starts_with("协作 ·") => {
            Art::Network
        }
        Some(Activity::Search) => Art::Search,
        Some(Activity::Skill) => Art::Star,
        Some(Activity::Instructions) => Art::Files,
        _ if entry.label.starts_with("文件变更") || entry.label.starts_with("File changes") => {
            Art::Files
        }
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
    let label = painter.text(
        left + vec2(52., 0.),
        Align2::LEFT_CENTER,
        &status,
        font.clone(),
        tone,
    );
    if !first.expanded && rect.right() - label.right() > 68. {
        let limit = ((rect.right() - label.right() - 24.) / (font.size * 0.63)).max(4.) as usize;
        painter.text(
            label.right_center() + vec2(16., 0.),
            Align2::LEFT_CENTER,
            short(preview(detail).trim_start_matches("MCP · "), limit),
            FontId::monospace(font.size.min(14.)),
            muted(ui),
        );
    }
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
