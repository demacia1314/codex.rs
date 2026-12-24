#![windows_subsystem = "windows"]

mod app;
mod chat;
mod compat;
mod config;
mod control;
mod engine;
mod gateway;
mod i18n;
mod media;
use codex_link::pixel;
mod runtime;
mod terminal;
mod theme;
mod update;
mod widgets;

#[cfg(test)]
mod tests;

use eframe::egui;

const APP_NAME: &str = "codex.rs";

#[cfg(feature = "ui-smoke")]
fn trace_close(stage: &str) {
    use std::io::Write;
    if let Some(path) = std::env::var_os("CODEX_RS_CLOSE_TRACE")
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(
            file,
            "{} {stage}",
            chrono::Local::now().format("%H:%M:%S%.3f")
        );
    }
}
fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--pdf-page")) {
        if app::pdf_worker().is_err() {
            std::process::exit(1);
        }
        return;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--control-mcp")) {
        if control::serve().is_err() {
            std::process::exit(1)
        }
        return;
    }
    if let Err(error) = run() {
        if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--session-worker")) {
            std::process::exit(1)
        }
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
    codex_link::network::set_route(settings.network_route());
    let gateway = gateway::Gateway::new(settings.clone())?;
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--session-worker")) {
        let result = runtime.block_on(engine::worker::serve(gateway));
        crate::runtime::stop();
        app::shutdown_pdf_worker();
        return result;
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([1190.0, 780.0])
            .with_min_inner_size([790.0, 550.0])
            .with_icon(pixel::logo()),
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::windows::EventLoopBuilderExtWindows;
            builder.with_msg_hook(app::Desktop::message);
        })),
        centered: true,
        renderer: eframe::Renderer::Wgpu,
        vsync: true,
        // Keep the compositor from presenting a queue of old-size frames during WM_SIZE.
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            desired_maximum_frame_latency: Some(1),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut after = None;
    let handoff = &mut after;
    let result = eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |creation| {
            let app = app::App::new(&creation.egui_ctx, settings, gateway);
            Ok(Box::new(app::Desktop::new(app, handoff)))
        }),
    )
    .map_err(|error| anyhow::anyhow!(error.to_string()));
    #[cfg(feature = "ui-smoke")]
    trace_close("renderer exited");
    let writing = match after {
        Some(job) => runtime.block_on(job)??,
        None => false,
    };
    #[cfg(feature = "ui-smoke")]
    trace_close("handoff complete");
    crate::runtime::stop();
    app::shutdown_pdf_worker();
    drop(_guard);
    // A slow thumbnail decoder, remote filesystem or DNS lookup must not
    // indefinitely retain the frontend process. Already-started saves can finish.
    if !writing {
        runtime.shutdown_timeout(std::time::Duration::from_millis(180));
    }
    #[cfg(feature = "ui-smoke")]
    trace_close("frontend shutdown");
    result
}
