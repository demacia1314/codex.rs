//! Android owns cursor positions, composing spans and selection while typing.
//! Link owns the actual draft. Geometry is published for this frame only.
use super::*;

fn bounds_id() -> Id {
    Id::new("link-inline-bounds")
}

fn height_id() -> Id {
    Id::new("link-inline-height")
}

impl Link {
    pub(super) fn composing(&self) -> bool {
        self.edit.as_ref().is_some_and(Editor::multiline)
    }

    pub(super) fn composer_height(&self, ui: &Ui, width: f32, max: f32) -> f32 {
        let height = if self.composing() {
            ui.ctx()
                .data(|d| d.get_temp::<i32>(height_id()))
                .unwrap_or_default() as f32
                / ui.ctx().pixels_per_point()
        } else {
            draft_height(ui, &self.inputs[5], width)
        };
        height.clamp(50., max.clamp(50., 150.))
    }

    pub(super) fn composer(&mut self, ui: &mut Ui, rect: Rect, hint: &str) {
        if self.composing() {
            // The platform field covers the exact same bounds as this surface.
            panel(
                ui.painter(),
                rect,
                FACE,
                Stroke::new(1_f32, self.composer_color(true).unwrap_or(MINT)),
            );
        } else {
            self.field(&mut area(ui, rect, "compose"), 5, hint);
        }
        if self.composing() {
            let scale = ui.ctx().pixels_per_point();
            let px = [rect.left(), rect.top(), rect.width(), rect.height()]
                .map(|v| (v * scale).round() as i32);
            ui.ctx().data_mut(|d| d.insert_temp(bounds_id(), px));
        }
    }

    /// Consume the current anchor after all popups and confirmations are known.
    /// If a route disappears the previous native surface must disappear with it.
    pub fn take_inline_bounds(&mut self, ctx: &Context) -> Option<[i32; 4]> {
        let rect = ctx.data_mut(|d| d.remove_temp::<[i32; 4]>(bounds_id()));
        let valid = self.edit.as_ref().is_some_and(|edit| {
            edit.multiline()
                && edit.destination.is_some()
                && edit.destination == self.destination
                && edit.value == self.inputs[5]
        });
        if valid
            && rect.is_some()
            && self.confirm.is_none()
            && !Popup::is_any_open(ctx)
            && ctx.data(|d| d.get_temp::<String>(picker_id()).is_none())
        {
            return rect;
        }
        if self.composing() {
            self.edit = None;
            ctx.request_repaint();
        }
        ctx.data_mut(|d| d.remove::<i32>(height_id()));
        None
    }

    /// An update is only accepted for the draft that opened this editor. The
    /// Android layer also rejects events from a different native view generation.
    pub fn inline_changed(&mut self, ctx: &Context, value: String, height: i32, closed: bool) {
        let Some(edit) = self.edit.as_mut().filter(|e| e.multiline()) else {
            return;
        };
        if edit.destination.is_some()
            && edit.destination == self.destination
            && self.inputs[5] == edit.value
        {
            if value != edit.value {
                self.inputs[5].clone_from(&value);
                edit.value = value;
                self.queued = false;
                self.error.clear();
            }
            ctx.data_mut(|d| d.insert_temp(height_id(), height));
            if !closed {
                return;
            }
        }
        self.edit = None;
        ctx.data_mut(|d| d.remove::<i32>(height_id()));
    }
}
