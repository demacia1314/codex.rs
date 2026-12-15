//! Explicit, local voice notes. WinMM and file I/O live off the UI thread.
//! Dropping a session disconnects its command channel and cancels capture or playback.
use super::*;
use std::{io::Write, path::Path, ptr::null_mut};
use windows_sys::Win32::Media::Audio::*;

const RATE: u32 = 16_000;
const BYTES_PER_SEC: u32 = RATE * 2; // mono, signed 16-bit PCM
const LIMIT: Duration = Duration::from_secs(90);
const CAP: usize = BYTES_PER_SEC as usize * LIMIT.as_secs() as usize;
const HEADER: usize = 44;
const BARS: usize = 48;

enum Action {
    Stop,
    Listen,
    Attach,
}
#[derive(Debug, PartialEq)]
enum Issue {
    Device,
    Short,
    Silent,
    Playback,
    Save,
}
impl Issue {
    fn label(&self) -> &'static str {
        match self {
            Self::Device => tr(
                "无法录音，请检查默认麦克风和 Windows 麦克风权限。",
                "Check your default microphone and Windows microphone permissions.",
            ),
            Self::Short => tr(
                "录音太短，请重试。",
                "The recording was too short. Try again.",
            ),
            Self::Silent => tr(
                "没有检测到声音，请检查麦克风后重录。",
                "No sound detected. Check your microphone and record again.",
            ),
            Self::Playback => tr(
                "无法试听，请检查音频输出。",
                "Playback failed. Check audio output.",
            ),
            Self::Save => tr(
                "无法保存录音，请检查可用空间。",
                "Can't save this clip. Check free space.",
            ),
        }
    }
}
enum Phase {
    Opening,
    Recording(Instant),
    Stopping,
    Review {
        duration: Duration,
        peaks: [u16; BARS],
        playing: Option<Instant>,
        warning: Option<Issue>,
    },
    Saving,
    Saved(tempfile::TempPath),
    Failed(Issue),
}
pub(super) struct Session {
    thread: String,
    cwd: String,
    tx: mpsc::Sender<Action>,
    rx: mpsc::Receiver<Phase>,
    phase: Phase,
}

fn format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: BYTES_PER_SEC,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

// Only build a file after waveInReset gives the buffer back. No temporary
// recording is written to disk during capture, playback, or cancellation.
fn finalize(mut bytes: Vec<u8>, length: usize) -> Result<Vec<u8>, Issue> {
    let n = length & !1;
    if n < (BYTES_PER_SEC / 5) as usize {
        return Err(Issue::Short);
    }
    if n > CAP || n + HEADER > bytes.len() {
        return Err(Issue::Device);
    }
    bytes.truncate(HEADER + n);
    // Use the whole clip to set one fixed gain. No pumping between syllables.
    let samples = bytes[HEADER..].as_chunks_mut::<2>().0;
    // A cable pop or a tap on the microphone must not set the level
    // for the entire recording. Ignore isolated outliers only if there
    // is sustained signal across at least ten 20 ms windows.
    let mut levels: Vec<_> = samples
        .chunks(RATE as usize / 50)
        .filter_map(|frame| {
            frame
                .iter()
                .map(|s| i32::from(i16::from_le_bytes(*s)).abs())
                .max()
        })
        .filter(|&v| v >= 8)
        .collect();
    levels.sort_unstable();
    let peak = levels.last().copied().unwrap_or_default();
    let peak = if levels.len() >= 10 {
        let sustained = levels[levels.len() - 1 - (levels.len() / 20).max(1)];
        if sustained >= 16 && peak > 5 * sustained {
            sustained
        } else {
            peak
        }
    } else {
        peak
    };
    if (8..26000).contains(&peak) {
        let target = (512 * peak).min(26000);
        for sample in samples {
            let value = i32::from(i16::from_le_bytes(*sample)) * target / peak;
            let limited = if value.abs() > 26000 {
                value.signum() * (32000 - 36_000_000 / (value.abs() - 20_000))
            } else {
                value
            };
            *sample = (limited as i16).to_le_bytes();
        }
    }
    let fmt = format();
    bytes[..4].copy_from_slice(b"RIFF");
    bytes[4..8].copy_from_slice(&(36 + n as u32).to_le_bytes());
    bytes[8..16].copy_from_slice(b"WAVEfmt ");
    bytes[16..20].copy_from_slice(&16u32.to_le_bytes());
    bytes[20..22].copy_from_slice(&fmt.wFormatTag.to_le_bytes());
    bytes[22..24].copy_from_slice(&fmt.nChannels.to_le_bytes());
    bytes[24..28].copy_from_slice(&fmt.nSamplesPerSec.to_le_bytes());
    bytes[28..32].copy_from_slice(&fmt.nAvgBytesPerSec.to_le_bytes());
    bytes[32..34].copy_from_slice(&fmt.nBlockAlign.to_le_bytes());
    bytes[34..36].copy_from_slice(&fmt.wBitsPerSample.to_le_bytes());
    bytes[36..40].copy_from_slice(b"data");
    bytes[40..44].copy_from_slice(&(n as u32).to_le_bytes());
    Ok(bytes)
}

fn capture(rx: &mpsc::Receiver<Action>, show: &impl Fn(Phase)) -> Result<Vec<u8>, Issue> {
    let mut bytes = vec![0u8; HEADER + CAP];
    let mut hdr = Box::new(WAVEHDR {
        lpData: bytes[HEADER..].as_mut_ptr(),
        dwBufferLength: CAP as u32,
        ..Default::default()
    });
    let ptr = std::ptr::from_mut(&mut *hdr);
    let size = size_of::<WAVEHDR>() as u32;
    let mut dev = null_mut();
    // SAFETY: both allocations are stable until the driver releases the queued
    // header. No Rust code reads the captured bytes or header while in use.
    unsafe {
        if waveInOpen(&mut dev, WAVE_MAPPER, &format(), 0, 0, CALLBACK_NULL) != 0 {
            return Err(Issue::Device);
        }
        if waveInPrepareHeader(dev, ptr, size) != 0 {
            waveInClose(dev);
            return Err(Issue::Device);
        }
        let started = matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty))
            && waveInAddBuffer(dev, ptr, size) == 0
            && waveInStart(dev) == 0;
        if started {
            show(Phase::Recording(Instant::now()));
            let _ = rx.recv_timeout(LIMIT);
            waveInStop(dev);
        }
        let reset = waveInReset(dev);
        let unprepare = waveInUnprepareHeader(dev, ptr, size);
        waveInClose(dev);
        if unprepare != 0 {
            // A faulty driver may still hold these pointers.
            std::mem::forget((bytes, hdr));
            return Err(Issue::Device);
        }
        if !started || reset != 0 {
            return Err(Issue::Device);
        }
    }
    let clip = finalize(bytes, hdr.dwBytesRecorded as usize)?;
    audible(&clip).then_some(clip).ok_or(Issue::Silent)
}

fn audible(clip: &[u8]) -> bool {
    clip.get(HEADER..).is_some_and(|raw| {
        raw.as_chunks::<2>()
            .0
            .iter()
            .any(|sample| i16::from_le_bytes(*sample).unsigned_abs() >= 8)
    })
}

fn save(dir: &Path, clip: &[u8]) -> std::io::Result<tempfile::TempPath> {
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::Builder::new()
        .prefix(&format!(
            "Voice-{}s-",
            clip.len()
                .saturating_sub(HEADER)
                .div_ceil(BYTES_PER_SEC as usize)
        ))
        .suffix(".wav")
        .tempfile_in(dir)?;
    file.write_all(clip)?;
    Ok(file.into_temp_path())
}

fn review(cwd: &str, clip: &[u8], rx: &mpsc::Receiver<Action>, show: &impl Fn(Phase)) {
    let samples = &clip[HEADER..];
    let duration = Duration::from_secs_f64(samples.len() as f64 / f64::from(BYTES_PER_SEC));
    let mut peaks = [0u16; BARS];
    for (i, pair) in samples.as_chunks::<2>().0.iter().enumerate() {
        let index = i * BARS / (samples.len() / 2);
        peaks[index] = peaks[index].max(i16::from_le_bytes(*pair).unsigned_abs());
    }
    let update = |playing, warning| {
        show(Phase::Review {
            duration,
            peaks,
            playing,
            warning,
        })
    };
    update(None, None);
    let mut listening = false;
    loop {
        let action = if listening {
            let result = rx.recv_timeout(duration);
            // SAFETY: the immutable WAV buffer remains live until playback
            // is stopped, including when the modal was closed mid-preview.
            unsafe {
                PlaySoundW(std::ptr::null(), null_mut(), 0);
            }
            listening = false;
            match result {
                Ok(action) => action,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => Action::Stop,
            }
        } else if let Ok(action) = rx.recv() {
            action
        } else {
            break;
        };
        match action {
            Action::Stop => update(None, None),
            Action::Listen => {
                // SAFETY: SND_MEMORY selects the buffer overload. Only our
                // own bounded, validated PCM stream reaches this path.
                listening = unsafe {
                    PlaySoundW(
                        clip.as_ptr().cast(),
                        null_mut(),
                        SND_MEMORY | SND_ASYNC | SND_NODEFAULT | SND_NOSTOP,
                    ) != 0
                };
                if listening {
                    update(Some(Instant::now()), None);
                } else {
                    update(None, Some(Issue::Playback));
                }
            }
            Action::Attach => {
                let result = crate::media::workspace::folder(cwd).ok().and_then(|dir| {
                    crate::media::workspace::prepare(&dir).ok()?;
                    save(&dir, clip).ok()
                });
                if let Some(path) = result {
                    show(Phase::Saved(path));
                    break;
                }
                update(None, Some(Issue::Save));
            }
        }
    }
}

#[derive(Clone)]
struct Playing {
    path: String,
    stop: mpsc::Sender<()>,
    started: Instant,
}
fn play_note(path: &str, stop: mpsc::Receiver<()>) -> Option<()> {
    use std::io::Read;
    let path = Path::new(path);
    if !crate::media::workspace::existing(path) {
        // Old messages contain absolute paths to voice notes in the private home.
        let dir = crate::runtime::home().ok()?.join("media");
        if !(path.parent() == Some(&dir) || path.parent() == Some(&dir.join("link"))) {
            return None;
        }
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take((CAP + HEADER + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let header = bytes.get(..HEADER)?.to_vec();
    let n = bytes.len() - HEADER;
    if n > CAP || !n.is_multiple_of(2) {
        return None;
    }
    let clip = finalize(bytes, n).ok()?;
    if header != clip[..HEADER] || !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        return None;
    }
    // SAFETY: verified mono PCM remains alive until WinMM stops using it.
    unsafe {
        if PlaySoundW(
            clip.as_ptr().cast(),
            null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT | SND_NOSTOP,
        ) == 0
        {
            return None;
        }
        let _ = stop.recv_timeout(Duration::from_secs_f64(n as f64 / BYTES_PER_SEC as f64));
        PlaySoundW(std::ptr::null(), null_mut(), 0);
    }
    Some(())
}

pub(super) fn note(ui: &mut Ui, path: &str, seconds: u32, removable: bool) -> bool {
    let key = Id::new("playing-note");
    let active = ui.ctx().data(|d| d.get_temp::<Playing>(key));
    let playing = active.as_ref().filter(|a| a.path == path);
    let width = (158. + (seconds.min(20) * 3) as f32 + if removable { 28. } else { 0. })
        .min(ui.max_rect().width().max(94.));
    let (r, response) = ui.allocate_exact_size(
        vec2(width, if removable { 64. } else { 46. }),
        Sense::hover(),
    );
    if !ui.is_rect_visible(r) {
        return false;
    }
    let play = ui.interact(
        r.with_max_x(r.right() - if removable { 34. } else { 0. }),
        response.id.with("play"),
        Sense::click(),
    );
    let color = accent(ui);
    let p = ui.painter_at(r);
    let fill = ui.visuals().panel_fill.lerp_to_gamma(
        color,
        if playing.is_some() || play.hovered() {
            0.23
        } else {
            0.14
        },
    );
    crate::widgets::panel(
        &p,
        r,
        fill,
        Stroke::new(1_f32, fill.lerp_to_gamma(color, 0.44)),
    );
    let c = r.left_center() + vec2(19., 0.);
    if playing.is_some() {
        p.rect_filled(Rect::from_center_size(c, Vec2::splat(11.)), 1., color);
    } else {
        p.add(Shape::convex_polygon(
            vec![c + vec2(-4., -7.), c + vec2(7., 0.), c + vec2(-4., 7.)],
            color,
            Stroke::NONE,
        ));
    }
    let name = if seconds > 0 {
        format!("{seconds}″")
    } else {
        tr("语音", "Voice").into()
    };
    let text = p.text(
        play.rect.right_center() - vec2(12., 0.),
        Align2::RIGHT_CENTER,
        name,
        FontId::proportional(15.),
        ink(ui),
    );
    let bars = ((text.left() - c.x - 25.) / 5.).max(0.) as usize;
    let motion = playing.is_some() && ui.style().animation_time > 0.;
    if motion {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
    for i in 0..bars {
        let t = playing.map_or(0., |a| a.started.elapsed().as_secs_f32());
        let h = 3.
            + 8. * (i as f32 * 1.36 + if motion { t * 6. } else { 0. })
                .sin()
                .abs();
        p.vline(
            c.x + 17. + 5. * i as f32,
            c.y - h..=c.y + h,
            Stroke::new(2.5_f32, color),
        );
    }
    let mut remove = false;
    if removable {
        let button = Rect::from_center_size(r.right_center() - vec2(17., 0.), Vec2::splat(30.));
        p.text(
            button.center(),
            Align2::CENTER_CENTER,
            "×",
            FontId::proportional(22.),
            color,
        );
        remove = ui
            .interact(button, response.id.with("remove"), Sense::click())
            .on_hover_text(tr("移除语音", "Remove voice note"))
            .clicked();
    }
    let hint = if playing.is_some() {
        tr("停止播放", "Stop")
    } else {
        tr("播放语音", "Play voice note")
    };
    if play
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint)
        .clicked()
        || (remove && playing.is_some())
    {
        if let Some(prev) = active.as_ref() {
            let _ = prev.stop.send(());
        }
        let ctx = ui.ctx().clone();
        ctx.data_mut(|d| d.remove::<Playing>(key));
        if playing.is_none() && !remove {
            let (stop, rx) = mpsc::channel();
            let started = Instant::now();
            let path = path.to_owned();
            ctx.data_mut(|d| {
                d.insert_temp(
                    key,
                    Playing {
                        path: path.clone(),
                        stop,
                        started,
                    },
                )
            });
            tokio::task::spawn_blocking(move || {
                let ok = play_note(&path, rx).is_some();
                ctx.data_mut(|d| {
                    if d.get_temp::<Playing>(key)
                        .is_some_and(|a| a.started == started)
                    {
                        d.remove::<Playing>(key);
                        d.insert_temp(key.with(&path), !ok);
                    }
                });
                ctx.request_repaint();
            });
        }
    }
    if playing.is_none() && ui.data(|d| d.get_temp::<bool>(key.with(path)) == Some(true)) {
        response.on_hover_text(tr(
            "无法播放，请检查本地录音文件。",
            "Could not play the local recording.",
        ));
    }
    remove
}

impl App {
    pub(super) fn start_voice(&mut self, ctx: &Context) {
        if self.voice.is_some() {
            return;
        }
        if self.chat.images.len() >= 16 {
            self.notice = tr(
                "每条消息最多添加 16 个附件。",
                "Up to 16 attachments per message.",
            )
            .into();
            return;
        }
        let (tx, actions) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let cwd = self.chat.active.cwd.clone();
        let ctx = ctx.clone();
        let job = std::thread::Builder::new()
            .name("voice-note".into())
            .spawn(move || {
                let show = |phase| {
                    if events.send(phase).is_ok() {
                        ctx.request_repaint();
                    }
                };
                match capture(&actions, &show) {
                    Ok(clip) => review(&cwd, &clip, &actions, &show),
                    Err(issue) => show(Phase::Failed(issue)),
                }
            });
        self.voice = Some(Session {
            thread: self.chat.active.id.clone(),
            cwd: self.chat.active.cwd.clone(),
            tx,
            rx,
            phase: if job.is_ok() {
                Phase::Opening
            } else {
                Phase::Failed(Issue::Device)
            },
        });
    }

    pub(super) fn voice_dialog(&mut self, ctx: &Context) {
        let Some(session) = self.voice.as_mut() else {
            return;
        };
        // Never route a recording to another chat if a remote device switches sessions.
        if self.page != Page::Chat
            || self.chat.loading.is_some()
            || self.chat.active.id != session.thread
            || self.chat.active.cwd != session.cwd
        {
            self.voice = None;
            return;
        }
        while let Ok(phase) = session.rx.try_recv() {
            if let Phase::Saved(path) = phase {
                self.voice = None;
                if self.chat.images.len() >= 16 {
                    self.notice = tr(
                        "每条消息最多添加 16 个附件。",
                        "Up to 16 attachments per message.",
                    )
                    .into();
                } else if let Ok(path) = path.keep() {
                    self.add_files(vec![path]);
                } else {
                    self.notice = Issue::Save.label().into();
                }
                ctx.request_repaint();
                return;
            }
            session.phase = phase;
        }
        if !self.chat.approvals.is_empty() || ctx.input(|i| i.viewport().minimized == Some(true)) {
            if matches!(
                session.phase,
                Phase::Recording(_)
                    | Phase::Review {
                        playing: Some(_),
                        ..
                    }
            ) {
                session.act(Action::Stop);
            }
            return;
        }
        let response = overlay(ctx, Id::new("voice-note")).show(ctx, |ui| session.panel(ui));
        if response.should_close() || response.inner {
            self.voice = None;
            self.focus_draft = true;
            ctx.request_repaint();
        }
    }
}

impl Session {
    fn act(&mut self, action: Action) {
        // Keep the waveform stable across playback commands. The worker
        // acknowledges the actual playback start or reports a device error.
        if matches!(action, Action::Attach) {
            self.phase = Phase::Saving;
        } else if let Phase::Review { playing, .. } = &mut self.phase {
            *playing = matches!(action, Action::Listen).then(Instant::now);
        } else {
            self.phase = Phase::Stopping;
        }
        if self.tx.send(action).is_err() {
            self.phase = Phase::Failed(Issue::Device);
        }
    }

    fn panel(&mut self, ui: &mut Ui) -> bool {
        ui.set_width((ui.ctx().content_rect().width() - 54.).clamp(160., 344.));
        let label = match &self.phase {
            Phase::Opening => tr("正在开启麦克风", "Opening microphone"),
            Phase::Recording(_) => tr("正在录音", "Recording"),
            Phase::Stopping => tr("正在处理", "Processing"),
            Phase::Saving | Phase::Saved(_) => tr("正在保存语音", "Saving voice note"),
            Phase::Review {
                playing: Some(_), ..
            } => tr("正在试听", "Playing"),
            Phase::Review { .. } => tr("语音预览", "Voice preview"),
            Phase::Failed(_) => tr("录音失败", "Recording failed"),
        };
        let tint = if matches!(self.phase, Phase::Recording(_) | Phase::Failed(_)) {
            ui.visuals().error_fg_color
        } else {
            accent(ui)
        };
        ui.horizontal(|ui| {
            ui.label(icon(Icon::Mic, 19.).color(tint));
            ui.add(Label::new(RichText::new(label).strong().size(17.)).truncate());
        });
        ui.add_space(6.);
        let mut next = None;
        let (elapsed, total, peaks) = match &self.phase {
            Phase::Recording(start) => (Some(start.elapsed().min(LIMIT)), LIMIT, None),
            Phase::Review {
                duration,
                peaks,
                playing,
                ..
            } => (
                playing.map(|start| start.elapsed().min(*duration)),
                *duration,
                Some(peaks),
            ),
            Phase::Failed(issue) => {
                ui.label(issue.label());
                return ui.pixel_button(tr("关闭", "Close")).clicked();
            }
            _ => (None, LIMIT, None),
        };
        if elapsed.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(
                if ui.style().animation_time > 0. {
                    50
                } else {
                    250
                },
            ));
        }
        let time = |duration: Duration| {
            let secs = duration.as_secs();
            format!(
                "{:02}:{:02}.{}",
                secs / 60,
                secs % 60,
                duration.subsec_millis() / 100
            )
        };
        let clock = if let Some(value) = elapsed {
            format!("{} / {}", time(value), time(total))
        } else if peaks.is_some() {
            time(total)
        } else {
            String::from("—:—")
        };
        ui.label(RichText::new(clock).monospace().size(17.).color(tint));
        let progress = elapsed.map_or(if peaks.is_some() { 1. } else { 0. }, |d| {
            d.as_secs_f32() / total.as_secs_f32()
        });
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::hover());
        let step = rect.width() / BARS as f32;
        let peak = peaks
            .and_then(|p| p.iter().max())
            .copied()
            .unwrap_or_default()
            .max(2000);
        for i in 0..BARS {
            let height = peaks.map_or(9., |p| {
                3. + (35. * f32::from(p[i]) / f32::from(peak)).round()
            });
            let center = pos2(rect.left() + (i as f32 + 0.5) * step, rect.center().y);
            let fill = if (i as f32) < progress * BARS as f32 {
                tint
            } else {
                ink(ui).gamma_multiply(0.19)
            };
            ui.painter().rect_filled(
                Rect::from_center_size(center, vec2((step - 2.).max(1.), height)),
                0,
                fill,
            );
        }
        if let Phase::Review {
            warning: Some(issue),
            ..
        } = &self.phase
        {
            ui.colored_label(ui.visuals().error_fg_color, issue.label());
        }
        ui.label(
            RichText::new(tr(
                "按 Esc 随时取消。确认后再发送语音。",
                "Esc to cancel. Review before sending.",
            ))
            .size(13.)
            .color(muted(ui)),
        );
        ui.add_space(8.);
        let mut cancel = false;
        ui.horizontal_wrapped(|ui| {
            cancel = ui.pixel_button(tr("取消", "Cancel")).clicked();
            match self.phase {
                Phase::Recording(_) if primary(ui, tr("停止录音", "Stop recording")).clicked() => {
                    next = Some(Action::Stop)
                }
                Phase::Review { playing, .. } => {
                    if playing.is_some() {
                        if ui.pixel_button(tr("停止试听", "Stop")).clicked() {
                            next = Some(Action::Stop);
                        }
                    } else if ui.pixel_button(tr("试听", "Play")).clicked() {
                        next = Some(Action::Listen);
                    }
                    if primary(ui, tr("加入草稿", "Add to draft")).clicked() {
                        next = Some(Action::Attach);
                    }
                }
                _ => {}
            }
        });
        if let Some(action) = next {
            self.act(action);
        }
        cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_rejects_silence_but_accepts_quiet_notes() {
        let mut bytes = vec![0; HEADER + 4096];
        assert!(!audible(&bytes));
        bytes[HEADER..HEADER + 2].copy_from_slice(&(-22_i16).to_le_bytes());
        assert!(audible(&bytes));
    }
    #[test]
    fn voice_gain_preserves_silence_and_hot_samples() {
        for (sample, expected) in [
            (0i16, 0i16),
            (4, 4),
            (57, 26000),
            (-57, -26000),
            (8, 4096),
            (31000, 31000),
            (i16::MIN, i16::MIN),
        ] {
            let n = BYTES_PER_SEC as usize;
            let mut bytes = vec![0; HEADER + n];
            bytes[HEADER..HEADER + 2].copy_from_slice(&sample.to_le_bytes());
            let result = finalize(bytes, n).unwrap();
            assert_eq!(&result[HEADER..HEADER + 2], &expected.to_le_bytes());
            assert!(result[HEADER + 2..].iter().all(|v| *v == 0));
        }
    }

    #[test]
    fn one_loud_click_does_not_mute_a_quiet_note_or_wrap_signed_samples() {
        let n = BYTES_PER_SEC as usize;
        let mut bytes = vec![0; HEADER + n];
        for (i, sample) in bytes[HEADER..]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            let x = match i {
                0 => i16::MAX,
                1 => i16::MIN,
                i if i % 2 == 0 => 57,
                _ => -57,
            };
            *sample = x.to_le_bytes();
        }
        let wav = finalize(bytes, n).unwrap();
        let samples = wav[HEADER..].as_chunks::<2>().0;
        assert_eq!(i16::from_le_bytes(samples[2]), 26000);
        assert_eq!(i16::from_le_bytes(samples[3]), -26000);
        assert!((26000..=32000).contains(&i16::from_le_bytes(samples[0])));
        assert!((-32000..=-26000).contains(&i16::from_le_bytes(samples[1])));
    }

    #[test]
    fn pcm_header_matches_input_rate_and_limits() {
        let n = BYTES_PER_SEC as usize;
        let wav = finalize(vec![0; HEADER + n + 1], n + 1).unwrap();
        assert_eq!(wav.len(), HEADER + n);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[4..8], &(BYTES_PER_SEC + 36).to_le_bytes());
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(&wav[16..24], &[16, 0, 0, 0, 1, 0, 1, 0]);
        assert_eq!(&wav[24..28], &RATE.to_le_bytes());
        assert_eq!(&wav[28..32], &BYTES_PER_SEC.to_le_bytes());
        assert_eq!(&wav[32..40], b"\x02\0\x10\0data");
        assert_eq!(&wav[40..44], &BYTES_PER_SEC.to_le_bytes());
        assert_eq!(finalize(vec![], 0), Err(Issue::Short));
        assert_eq!(finalize(vec![], CAP + 2), Err(Issue::Device));
        assert_eq!(finalize(vec![], n), Err(Issue::Device));
    }

    #[test]
    fn voice_preview_buttons_are_separate_and_never_send_implicitly() {
        let ctx = Context::default();
        fonts(&ctx);
        let (tx, actions) = mpsc::channel();
        let mut session = Session {
            tx,
            rx: mpsc::channel().1,
            thread: String::new(),
            cwd: String::new(),
            phase: Phase::Review {
                duration: Duration::from_secs(3),
                peaks: [200; BARS],
                playing: None,
                warning: None,
            },
        };
        let mut frame = |events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(304., 300.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        assert!(ui.fonts_mut(|font| font.has_glyph(
                            &FontId::new(16., FontFamily::Name("icons".into())),
                            char::from(Icon::Mic)
                        )));
                        let rect = ui.scope(|ui| assert!(!session.panel(ui))).response.rect;
                        assert!(rect.right() <= 304. && rect.bottom() <= 300., "{rect:?}");
                    });
                },
            )
        };
        let mut click = |label: &str| {
            let out = frame(vec![]);
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == label => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"));
            for pressed in [true, false] {
                frame(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ]);
            }
        };
        click(tr("试听", "Play"));
        assert!(matches!(actions.try_recv(), Ok(Action::Listen)));
        click(tr("停止试听", "Stop"));
        assert!(matches!(actions.try_recv(), Ok(Action::Stop)));
        assert!(actions.try_recv().is_err());
        click(tr("加入草稿", "Add to draft"));
        assert!(matches!(actions.try_recv(), Ok(Action::Attach)));
        assert!(actions.try_recv().is_err());
    }

    #[test]
    fn drop_cancels_review_and_unclaimed_file_is_removed() {
        let n = BYTES_PER_SEC as usize;
        let mut clip = finalize(vec![0; HEADER + n], n).unwrap();
        clip[HEADER..HEADER + 2].copy_from_slice(&i16::MIN.to_le_bytes());
        let (tx, rx) = mpsc::channel();
        drop(tx);
        let (send, events) = mpsc::channel();
        review("", &clip, &rx, &|e| send.send(e).unwrap());
        let Phase::Review {
            peaks,
            duration,
            playing,
            ..
        } = events.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(duration, Duration::from_secs(1));
        assert_eq!(peaks[0], 32768);
        assert_eq!(peaks[1], 0);
        assert!(playing.is_none());
        assert!(events.try_recv().is_err());

        let dir = tempfile::tempdir().unwrap();
        let unclaimed = save(dir.path(), &clip).unwrap();
        let path = unclaimed.to_path_buf();
        assert_eq!(std::fs::read(&path).unwrap(), clip);
        drop(unclaimed);
        assert!(!path.exists());
        let claimed = save(dir.path(), &clip).unwrap().keep().unwrap();
        assert!(crate::media::audio(claimed.to_str().unwrap()));
        assert_eq!(std::fs::read(claimed).unwrap(), clip);
    }
}
