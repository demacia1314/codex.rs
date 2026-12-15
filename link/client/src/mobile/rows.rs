//! Measure new rows once. Only the open transcript retains measurements.
//! Keep the actual row widget alive near the viewport, including both edges
//! and any small touch targets that extend outside the visible artwork.
use super::*;
use std::sync::Weak;

#[derive(Default)]
pub(crate) struct Cache {
    layout: Option<Id>,
    font: Weak<FontData>,
    measured: Vec<Option<(Id, Vec2)>>,
}

const EFFECT: Duration = Duration::from_millis(190);

pub(super) fn animate(ui: &mut Ui, start: Instant) {
    if ui.style().animation_time <= 0. {
        return;
    }
    let t = (start.elapsed().as_secs_f32() / EFFECT.as_secs_f32()).min(1.);
    if t < 1. {
        let left = (1. - t).powi(3);
        ui.multiply_opacity(1. - 0.48 * left);
        ui.add_space(12. * left);
        ui.ctx().request_repaint();
    }
}

impl Cache {
    pub(super) fn paint(
        &mut self,
        ui: &mut Ui,
        rows: &[V],
        en: bool,
        (can_fork, reply, pinned): (bool, &mut ReplyDraft<'_>, Option<usize>),
        mut player: Option<(&mut capture::Capture, &DraftKey)>,
        echo: Option<(&str, Instant)>,
    ) -> Option<String> {
        let mut branch = None;
        let effect = echo.filter(|(_, t)| t.elapsed() < EFFECT && ui.style().animation_time > 0.);
        let newest_user = effect.and_then(|_| rows.iter().rposition(|row| row["user"] == true));
        self.show(ui, rows, en, effect.map(|(turn, _)| turn), |ui, i, row| {
            if pinned == Some(i) {
                return;
            }
            let turn = txt(&row["turnId"]);
            let fork = can_fork
                && row["user"] != true
                && row["kind"].is_null()
                && !turn.is_empty()
                && rows.get(i + 1).is_none_or(|next| next["turnId"] != turn);
            if Some(i) == newest_user
                && let Some((_, start)) = effect.filter(|(id, _)| *id == turn)
            {
                animate(ui, start);
            }
            if remote::message(
                ui,
                en,
                row,
                fork,
                reply,
                player.as_mut().map(|(capture, key)| (&mut **capture, *key)),
            ) {
                branch = Some(turn.to_owned());
            }
        });
        branch
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        rows: &[V],
        en: bool,
        animating: Option<&str>,
        mut draw: impl FnMut(&mut Ui, usize, &V),
    ) {
        let font = ui.fonts(|f| {
            f.definitions()
                .font_data
                .get("pocket-cjk")
                .map(Arc::downgrade)
                .unwrap_or_default()
        });
        let spacing = ui.spacing();
        let layout = Id::new((
            ui.id(),
            ui.available_width().to_bits(),
            ui.pixels_per_point().to_bits(),
            spacing.item_spacing.x.to_bits(),
            spacing.item_spacing.y.to_bits(),
            spacing.interact_size.y.to_bits(),
            ui.visuals().dark_mode,
            en,
        ));
        if self.layout != Some(layout) || !self.font.ptr_eq(&font) {
            self.measured.clear();
            self.font = font;
            self.layout = Some(layout);
        }
        self.measured.resize(rows.len(), None);
        let clip = ui.clip_rect().expand(48.);
        for (i, (row, slot)) in rows.iter().zip(&mut self.measured).enumerate() {
            let turn = txt(&row["turnId"]);
            let hash = Id::new(row);
            let pos = ui.next_widget_position();
            // Playback availability can change outside of the snapshot. An
            // entering bubble also changes height until the animation ends.
            let stable = row["answerable"] != true
                && array(&row["files"]).is_empty()
                && !(row["user"] == true && animating == Some(turn));
            if stable
                && let Some((id, size)) = *slot
                && id == hash
                && (pos.y + size.y < clip.top() || pos.y > clip.bottom())
            {
                // Match Ui::push_id's final allocation including parent
                // spacing, auto id and the last row's full scroll extent.
                ui.advance_cursor_after_rect(Rect::from_min_size(pos, size));
                continue;
            }
            let response = ui.push_id(
                ("message", i, turn, turn.is_empty().then_some(hash)),
                |ui| {
                    draw(ui, i, row);
                },
            );
            *slot = stable.then_some((hash, response.response.rect.size()));
        }
    }
}

#[cfg(test)]
mod tests;
