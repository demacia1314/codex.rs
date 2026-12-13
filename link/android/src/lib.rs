#![cfg(target_os = "android")]
use android_activity::AndroidApp;
use codex_link::Link;
use eframe::egui::*;
use jni::{
    JavaVM,
    objects::{JObject, JString, JValue},
};
use serde_json::{Value as V, json};
use std::{sync::Arc, time::Duration};
struct Pocket {
    app: AndroidApp,
    link: Link,
    editing: bool,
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
        if self.editing {
            if let Some(v) = call(&self.app, "poll", "")
                && !v.is_empty()
            {
                self.link
                    .commit_edit(v.strip_prefix('+').map(str::to_owned));
                self.editing = false;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        self.link.tick(ctx);
        if self.link.needs_save()
            && call(&self.app, "save", &self.link.session.to_string()).as_deref() != Some("ok")
        {
            self.link.error("Android Keystore unavailable");
        }
        let scale = ctx.pixels_per_point();
        let inset = self.app.content_rect();
        let safe_top = (inset.top as f32 / scale).clamp(32., 80.);
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::from_rgb(10, 14, 22))
                    .inner_margin(Margin {
                        left: 18,
                        right: 18,
                        top: 12,
                        bottom: 48,
                    }),
            )
            .show(ctx, |ui| {
                ui.add_space(safe_top);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.link.show(ui, self.en);
                        ui.add_space(12.);
                    });
            });
        if !self.editing
            && let Some(edit) = self.link.edit.as_ref()
        {
            self.editing = call(
                &self.app,
                "edit",
                &json!([edit.name, edit.value, edit.secret]).to_string(),
            )
            .as_deref()
                == Some("ok");
            if !self.editing {
                self.link.commit_edit(None);
                self.link.error("Keyboard unavailable")
            }
            ctx.request_repaint_after(Duration::from_millis(100));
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
                    fonts
                        .families
                        .entry(FontFamily::Proportional)
                        .or_default()
                        .push("system-cjk".into());
                    break;
                }
            }
            ctx.set_fonts(fonts);
            let mut v = Visuals::dark();
            v.panel_fill = Color32::from_rgb(10, 14, 22);
            v.faint_bg_color = Color32::from_rgb(19, 26, 38);
            v.extreme_bg_color = Color32::from_rgb(10, 15, 25);
            v.widgets.inactive.bg_fill = Color32::from_rgb(29, 39, 56);
            v.widgets.inactive.bg_stroke = Stroke::new(1_f32, Color32::from_rgb(52, 70, 90));
            v.override_text_color = Some(Color32::from_rgb(228, 238, 246));
            ctx.set_visuals(v);
            ctx.style_mut(|s| {
                s.text_styles
                    .insert(TextStyle::Body, FontId::proportional(16.));
                s.spacing.interact_size.y = 44.;
            });
            let session = call(&app, "read", "")
                .and_then(|v| serde_json::from_str::<V>(&v).ok())
                .unwrap_or_default();
            let en = call(&app, "locale", "").as_deref() != Some("zh");
            Ok(Box::new(Pocket {
                app,
                link: Link::new(session, true),
                editing: false,
                en,
            }))
        }),
    );
}
