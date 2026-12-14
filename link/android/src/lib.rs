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

// Android's back dispatcher and keyboard dialog run on the platform thread.
// Notify the native event loop even when an idle egui window is asleep.
static EVENTS: AtomicU8 = AtomicU8::new(0);
static REPAINT: Mutex<Option<Context>> = Mutex::new(None);
const BACK: u8 = 1;
const RESUME: u8 = 2;
const EDIT_CLOSED: u8 = 4;
const INSETS: u8 = 8;
const INSTALL_RESULT: u8 = 16;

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
    safe_area: Option<[i32; 4]>,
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
impl eframe::App for Pocket {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let events = EVENTS.swap(0, Ordering::Acquire);
        self.link.tick(ctx);
        self.link.updater.poll(ctx);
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
        if events & BACK != 0 && !self.editing && !self.link.back(ctx) {
            call(&self.app, "background", "");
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
        let [left, top, right, bottom] = self
            .safe_area
            .map(|s| s.map(|px| (px as f32 / scale).ceil().clamp(0., 100.) as i8))
            .unwrap_or([0, 32, 0, 40]);
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::from_rgb(9, 12, 16))
                    .inner_margin(Margin {
                        left,
                        right,
                        top,
                        bottom,
                    }),
            )
            .show(ctx, |ui| {
                self.link.show(ui, self.en);
            });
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
            && let Some(edit) = self.link.edit.as_ref()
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
                safe_area: None,
                en,
            }))
        }),
    );
}
