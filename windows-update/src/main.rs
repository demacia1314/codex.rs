#![cfg_attr(not(test), windows_subsystem = "windows")]

mod package;
use anyhow::{Context, Result, ensure};
use package::{Outcome, Package};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::{env, fs::File, path::PathBuf, process::ExitCode};

const INDEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/upgrade.json"));
const DELTA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/upgrade.delta"));

fn tr<'a>(zh: &'a str, en: &'a str) -> &'a str {
    // SAFETY: GetUserDefaultUILanguage has no arguments or pointer preconditions.
    if unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff == 4 {
        zh
    } else {
        en
    }
}

fn dialog() -> MessageDialog {
    MessageDialog::new().set_title(tr("codex.rs · 离线升级", "codex.rs · Offline upgrade"))
}

fn update() -> Result<()> {
    let bundle = Package::load(INDEX, DELTA).context("Invalid package")?;
    let Some(exe) = FileDialog::new()
        .set_title(tr(
            "请选择旧版 codex.rs 程序",
            "Select the older codex.rs application",
        ))
        .add_filter("codex.rs", &["exe"])
        .pick_file()
    else {
        return Ok(());
    };
    let root = PathBuf::from(env::var_os("LOCALAPPDATA").context("No local data directory")?);
    ensure!(root.is_absolute());
    let outcome=bundle.install(DELTA,&exe,&root.join("codex.rs"),|from|{
        let summary=tr("已核验旧版。确认离线升级这个程序？\n首次成功启动后会清理旧版备份。","Verified the old version. Upgrade this application offline?\nThe previous version is cleaned up after a successful start.");
        dialog().set_description(format!("codex.rs  {from}  →  {}\n\n{}\n\n{summary}",bundle.target.version,exe.display()))
            .set_buttons(MessageButtons::YesNo).show()==MessageDialogResult::Yes
    })?;
    if let Outcome::Installed { recorded } = outcome {
        let done = tr(
            "升级完成。请从原来的位置打开 codex.rs。",
            "Upgrade complete. Open codex.rs from its original location.",
        );
        let note = if recorded {
            ""
        } else {
            tr(
                "\n无法保存清理凭据。旧版备份已保留。",
                "\nCould not save the cleanup receipt. The backup has been kept.",
            )
        };
        dialog()
            .set_description(format!(
                "codex.rs  {}\n\n{done}{note}",
                bundle.target.version
            ))
            .show();
    }
    Ok(())
}

fn explain(error: &anyhow::Error) -> String {
    if let Some(e) = error.downcast_ref::<std::io::Error>() {
        if matches!(e.raw_os_error(), Some(32 | 33)) {
            return tr(
                "程序仍被占用。请完成任务，退出 codex.rs 后再试。",
                "The application is in use. Finish your tasks, close codex.rs and try again.",
            )
            .into();
        }
        return format!("{error:#}");
    }
    match error.to_string().as_str() {
        "Unknown source" => tr(
            "未识别这个版本。请选择未修改的旧版，或使用完整安装包。",
            "Unrecognized build. Choose an unmodified prior release or use the full download.",
        ),
        "Existing backup" => tr(
            "同名备份已存在。请先检查备份，原文件没有改动。",
            "A previous backup already exists. Review it first. No files were changed.",
        ),
        "Invalid package" => tr(
            "升级包不完整，请重新下载。",
            "The upgrade package is incomplete. Download it again.",
        ),
        _ => tr(
            "无法验证程序或补丁。请选择完整的旧版程序。",
            "Could not verify the application or patch. Select an intact earlier release.",
        ),
    }
    .to_owned()
}

fn main() -> ExitCode {
    // Automated packaging can run the identical decoder read-only. Neither
    // paths on the command line nor environment variables authorize a swap.
    let args: Vec<_> = env::args_os().skip(1).collect();
    if !args.is_empty() {
        if args.len() != 2 || args[0] != "--verify" {
            return ExitCode::from(2);
        }
        return if Package::load(INDEX, DELTA)
            .and_then(|p| p.check(DELTA, &File::open(&args[1])?))
            .is_ok()
        {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    match update() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            dialog()
                .set_level(MessageLevel::Error)
                .set_description(explain(&error))
                .show();
            ExitCode::FAILURE
        }
    }
}
