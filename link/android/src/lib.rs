#![cfg(target_os = "android")]
use android_activity::AndroidApp;
use codex_link::Link;
use eframe::egui::*;
use jni::{
    JavaVM,
    objects::{JObject, JString, JValue},
};
use serde_json::{Value as V, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU8, Ordering},
};

// Back navigation, system insets and EditText updates run on the platform thread.
// Notify the native event loop even when an idle egui window is asleep.
static EVENTS: AtomicU8 = AtomicU8::new(0);
static REPAINT: Mutex<Option<Context>> = Mutex::new(None);
const BACK: u8 = 1;
const RESUME: u8 = 2;
const EDIT_CLOSED: u8 = 4;
const INSETS: u8 = 8;
const INSTALL_RESULT: u8 = 16;
const INLINE_CHANGED: u8 = 32;
const CAPTURE: u8 = 64;

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_LinkActivity_signal(
    _: jni::JNIEnv,
    _: jni::objects::JClass,
    event: jni::sys::jint,
) {
    EVENTS.fetch_or(event as u8, Ordering::Release);
    let ctx = REPAINT.lock().ok().and_then(|g| g.clone());
    if let Some(ctx) = ctx {
        ctx.request_repaint();
    }
}

impl Drop for Pocket {
    fn drop(&mut self) {
        if let Ok(mut slot) = REPAINT.lock() {
            slot.take();
        }
        EVENTS.store(0, Ordering::Release);
    }
}
struct Pocket {
    app: AndroidApp,
    link: Link,
    editing: bool,
    inline_id: u64,
    inline_rect: Option<[i32; 5]>,
    safe_area: Option<[i32; 5]>,
    en: bool,
}
fn call(app: &AndroidApp, op: &str, value: &str) -> Option<String> {
    // AndroidApp owns the JavaVM and activity for the lifetime of android_main.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()).ok()? };
    let mut env = vm.attach_current_thread().ok()?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    env.with_local_frame(12, |env| -> jni::errors::Result<String> {
        let a = env.new_string(op)?;
        let b = env.new_string(value)?;
        let result = env
            .call_method(
                &activity,
                "bridge",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&a), JValue::Object(&b)],
            )?
            .l()?;
        let js = JString::from(result);
        Ok(env.get_string(&js)?.into())
    })
    .ok()
}
impl Pocket {
    fn sync_inline(&mut self, ctx: &Context) {
        // Geometry and ARGB travel together, so changing reasoning effort
        // never replaces the native input connection or loses composition.
        let rect = self.link.take_inline_bounds(ctx).map(|[x, y, w, h]| {
            let color = self
                .link
                .composer_color(true)
                .map_or(0, |c| i32::from_be_bytes([255, c.r(), c.g(), c.b()]));
            [x, y, w, h, color]
        });
        if rect == self.inline_rect {
            return;
        }
        let response = match (rect, self.inline_rect) {
            (Some(rect), None) => {
                let Some(edit) = &self.link.edit else { return };
                self.inline_id = self.inline_id.wrapping_add(1);
                call(
                    &self.app,
                    "inlineStart",
                    &json!([self.inline_id, rect, edit.value, edit.name]).to_string(),
                )
            }
            (Some(rect), Some(_)) => call(
                &self.app,
                "inlineMove",
                &json!([self.inline_id, rect]).to_string(),
            ),
            (None, _) => call(&self.app, "inlineClose", &self.inline_id.to_string()),
        };
        self.inline_rect = rect;
        if response.as_deref() != Some("ok") && rect.is_some() {
            self.link.commit_edit(None);
            self.link.error(if self.en {
                "Keyboard unavailable"
            } else {
                "无法打开键盘"
            });
            ctx.request_repaint();
        }
    }
}
impl eframe::App for Pocket {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let events = EVENTS.swap(0, Ordering::Acquire);
        // Consume the most recent composed text before a roster / turn event
        // can move the active draft to another conversation.
        if events & INLINE_CHANGED != 0
            && let Some(update) = call(&self.app, "inlinePoll", "")
            && let Ok((id, text, height, closed)) =
                serde_json::from_str::<(u64, String, i32, bool)>(&update)
            && self.inline_rect.is_some()
            && id == self.inline_id
        {
            self.link.inline_changed(ctx, text, height, closed);
        }
        self.link.tick(ctx);
        self.link.updater.poll(ctx);
        if events & CAPTURE != 0 {
            while let Some(event) = call(&self.app, "capturePoll", "").filter(|e| !e.is_empty()) {
                self.link.capture_event(ctx, &event, self.en);
            }
        }
        if events & INSTALL_RESULT != 0 {
            let status = call(&self.app, "installResult", "").unwrap_or_default();
            self.link.updater.install_result(ctx, &status);
        }
        if self.editing && events & EDIT_CLOSED != 0 {
            let result = call(&self.app, "poll", "").unwrap_or_default();
            self.link
                .commit_edit(result.strip_prefix('+').map(str::to_owned));
            self.editing = false;
        }
        if events & RESUME != 0 {
            self.link.refresh(ctx);
        }
        if events & BACK != 0 && !self.editing {
            if self.inline_rect.is_some() {
                self.link.commit_edit(None);
            } else if !self.link.back(ctx) {
                call(&self.app, "background", "");
            }
        }
        if self.link.needs_save()
            && call(&self.app, "save", &self.link.session.to_string()).as_deref() != Some("ok")
        {
            self.link.error("Android Keystore unavailable");
        }
        if events & (RESUME | INSETS) != 0 {
            self.safe_area =
                call(&self.app, "insets", "").and_then(|data| serde_json::from_str(&data).ok());
        }
        let scale = ctx.pixels_per_point();
        let [left, top, right, bottom, ime] = self
            .safe_area
            .map(|s| s.map(|px| (px as f32 / scale).ceil().max(0.)))
            .unwrap_or([0., 32., 0., 40., 0.]);
        CentralPanel::default()
            .frame(Frame::new().fill(Color32::from_rgb(9, 12, 16)))
            .show(ctx, |ui| {
                // Margin stores i8 points, much smaller than a landscape IME.
                let mut r = ui.available_rect_before_wrap();
                r.min += vec2(left, top);
                r.max -= vec2(right, bottom.max(ime));
                r.max.y = r.max.y.max(r.min.y + 64.);
                let mut page = ui.new_child(UiBuilder::new().max_rect(r));
                page.set_clip_rect(r);
                self.link.show(&mut page, self.en);
            });
        self.sync_inline(ctx);
        while let Some(request) = self.link.take_capture_command() {
            if call(&self.app, "capture", &request).as_deref() != Some("ok") {
                self.link.capture_failed(self.en);
                ctx.request_repaint();
                break;
            }
        }
        if let Some(version) = self.link.updater.take_install() {
            let status = call(&self.app, "installUpdate", &version).unwrap_or_default();
            self.link.updater.install_result(ctx, &status);
        }
        for text in self.link.take_text_copies(ctx) {
            if call(&self.app, "copyText", &text).as_deref() != Some("ok") {
                self.link.error(if self.en {
                    "Could not copy text"
                } else {
                    "文本复制失败"
                });
                ctx.request_repaint();
            }
        }
        if let Some(username) = self.link.take_account_copy()
            && call(&self.app, "copyUser", username).as_deref() != Some("ok")
        {
            self.link.error(if self.en {
                "Could not copy username"
            } else {
                "账号复制失败"
            });
        }
        if !self.editing
            && let Some(edit) = self.link.edit.as_ref().filter(|edit| !edit.multiline())
        {
            self.editing = call(
                &self.app,
                "edit",
                &json!([
                    edit.name,
                    edit.value,
                    edit.secret,
                    edit.multiline(),
                    edit.field_id()
                ])
                .to_string(),
            )
            .as_deref()
                == Some("ok");
            if !self.editing {
                self.link.commit_edit(None);
                self.link.error("Keyboard unavailable")
            }
        }
    }
}
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    let options = eframe::NativeOptions {
        android_app: Some(app.clone()),
        renderer: eframe::Renderer::Glow,
        vsync: true,
        ..Default::default()
    };
    let _ = eframe::run_native(
        "codex.rs",
        options,
        Box::new(move |cc| {
            let ctx = &cc.egui_ctx;
            if let Ok(mut slot) = REPAINT.lock() {
                *slot = Some(ctx.clone());
            }
            let mut fonts = FontDefinitions::default();
            for path in [
                "/system/fonts/NotoSansCJK-Regular.ttc",
                "/system/fonts/NotoSansSC-Regular.otf",
                "/system/fonts/DroidSansFallback.ttf",
            ] {
                if let Ok(data) = std::fs::read(path) {
                    let mut f = FontData::from_owned(data);
                    if path.ends_with(".ttc") {
                        f.index = 2;
                    }
                    fonts.font_data.insert("system-cjk".into(), Arc::new(f));
                    for family in [FontFamily::Proportional, FontFamily::Monospace] {
                        fonts
                            .families
                            .entry(family)
                            .or_default()
                            .push("system-cjk".into());
                    }
                    break;
                }
            }
            ctx.set_fonts(fonts);
            let mut v = Visuals::dark();
            v.panel_fill = Color32::from_rgb(9, 12, 16);
            v.faint_bg_color = Color32::from_rgb(17, 23, 29);
            v.extreme_bg_color = Color32::from_rgb(9, 12, 16);
            v.widgets.inactive.bg_fill = Color32::from_rgb(30, 32, 33);
            v.widgets.inactive.bg_stroke = Stroke::new(1_f32, Color32::from_rgb(64, 69, 70));
            v.override_text_color = Some(Color32::from_rgb(237, 245, 244));
            v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, Color32::from_rgb(38, 49, 58));
            v.weak_text_color = Some(Color32::from_rgb(158, 175, 175));
            v.error_fg_color = Color32::from_rgb(255, 125, 147);
            v.warn_fg_color = Color32::from_rgb(255, 202, 97);
            ctx.set_visuals(v);
            let reduced = call(&app, "motion", "").as_deref() == Some("off");
            ctx.style_mut(|s| {
                s.text_styles
                    .insert(TextStyle::Body, FontId::proportional(16.));
                s.text_styles
                    .insert(TextStyle::Monospace, FontId::monospace(14.));
                s.spacing.interact_size.y = 22.;
                s.animation_time = if reduced { 0. } else { 0.16 };
            });
            let session = call(&app, "read", "")
                .and_then(|v| serde_json::from_str::<V>(&v).ok())
                .unwrap_or_default();
            let en = call(&app, "locale", "").as_deref() != Some("zh");
            let mut link = Link::new(session, true);
            let cache = call(&app, "updateCache", "").unwrap_or_default();
            let check = call(&app, "checkNow", "").as_deref() == Some("yes");
            link.updater
                .init(ctx, &cache, check, cfg!(target_arch = "aarch64"));
            Ok(Box::new(Pocket {
                app,
                link,
                editing: false,
                inline_rect: None,
                inline_id: 0,
                safe_area: None,
                en,
            }))
        }),
    );
}
