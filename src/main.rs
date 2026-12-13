#![windows_subsystem = "windows"]

mod app;
mod chat;
mod compat;
mod config;
mod engine;
mod gateway;
mod i18n;
mod pixel;
mod runtime;
mod terminal;
mod theme;
mod update;
mod widgets;

#[cfg(test)]
mod tests;

use eframe::egui;

const APP_NAME: &str = "codex.rs";

fn main() {
    if let Err(error) = run() {
        let message = format!("{error:#}\0").encode_utf16().collect::<Vec<_>>();
        let title = APP_NAME.encode_utf16().chain([0]).collect::<Vec<_>>();
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                16,
            );
        }
    }
}

fn run() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()?;
    let _guard = runtime.enter();
    i18n::activate(i18n::Language::System);
    let settings = config::Settings::load()?;
    #[cfg(feature = "ui-smoke")]
    let settings = config::Settings {
        language: match std::env::var("PREVIEW_LANGUAGE").as_deref() {
            Ok("en") => i18n::Language::English,
            Ok("zh") => i18n::Language::Chinese,
            _ => settings.language,
        },
        ..settings
    };
    i18n::activate(settings.language);
    let gateway = gateway::Gateway::new(settings.clone())?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([1190.0, 780.0])
            .with_min_inner_size([790.0, 550.0])
            .with_icon(theme::logo()),
        centered: true,
        renderer: eframe::Renderer::Wgpu,
        vsync: true,
        ..Default::default()
    };
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |creation| {
            Ok(Box::new(app::App::new(
                &creation.egui_ctx,
                settings,
                gateway,
            )))
        }),
    )
    .map_err(|error| anyhow::anyhow!(error.to_string()))
}
