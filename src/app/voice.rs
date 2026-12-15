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
type Action = ();
#[derive(Debug, PartialEq)]
enum Issue {
    Device,
    Short,
    Silent,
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
    Saved(tempfile::TempPath),
    Failed(Issue),
}
pub(super) struct Session {
    thread: String,
    cwd: String,
    key: String,
    y: f32,
    released: bool,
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
        if self.chat.busy || !self.chat.ready || self.chat.loading.is_some() {
            self.notice = tr(
                "当前无法发送语音，请稍后重试。",
                "Voice unavailable while this chat is busy.",
            )
            .into();
            return;
        }
        let Some(y) = ctx.input(|i| i.pointer.press_origin().map(|p| p.y)) else {
            return;
        };
        let (tx, actions) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let cwd = self.chat.media_project().to_owned();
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
                    Ok(clip) => {
                        let path = crate::media::workspace::folder(&cwd).ok().and_then(|dir| {
                            crate::media::workspace::prepare(&dir).ok()?;
                            save(&dir, &clip).ok()
                        });
                        show(path.map_or(Phase::Failed(Issue::Save), Phase::Saved));
                    }
                    Err(issue) => show(Phase::Failed(issue)),
                }
            });
        self.voice = Some(Session {
            key: self.chat.active.draft_key.clone(),
            y,
            released: false,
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
            || self.chat.active.draft_key != session.key
            || ctx.input(|i| !i.focused || i.key_pressed(Key::Escape))
        {
            self.voice = None;
            return;
        }
        let (cancel, up, down) = ctx.input(|i| {
            (
                i.pointer
                    .interact_pos()
                    .is_none_or(|p| p.y < session.y - 50.),
                i.pointer.primary_released(),
                i.pointer.primary_down(),
            )
        });
        if !session.released {
            if up && !cancel {
                session.released = true;
                let _ = session.tx.send(());
            } else if !down || up {
                self.voice = None;
                return;
            }
        }
        while let Ok(phase) = session.rx.try_recv() {
            session.phase = phase;
        }
        let label = match &session.phase {
            Phase::Failed(issue) => {
                self.notice = issue.label().into();
                self.voice = None;
                return;
            }
            Phase::Saved(_) if session.released => {
                let Phase::Saved(path) = self.voice.take().unwrap().phase else {
                    unreachable!()
                };
                if !self.chat.send_voice(path) {
                    self.notice = tr(
                        "语音未发送，请检查当前会话和模型。",
                        "Voice not sent. Check this chat and model.",
                    )
                    .into();
                }
                return;
            }
            _ if session.released => tr("正在发送语音", "Sending voice").to_string(),
            _ if cancel => tr("松开取消", "Release to cancel").to_string(),
            Phase::Recording(start) => format!(
                "{}s  ·  {}",
                start.elapsed().as_secs(),
                tr("松开发送，上滑取消", "Release to send, slide up to cancel")
            ),
            Phase::Saved(_) => {
                tr("已达上限，松开发送", "Limit reached, release to send").to_string()
            }
            Phase::Opening => tr("正在开启麦克风", "Opening microphone").to_string(),
        };
        eframe::egui::Area::new(Id::new("voice-hold"))
            .order(Order::Tooltip)
            .interactable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                eframe::egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.strong(label);
                });
            });
        ctx.request_repaint_after(Duration::from_millis(70));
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
    fn unclaimed_file_is_removed() {
        let n = BYTES_PER_SEC as usize;
        let clip = finalize(vec![0; HEADER + n], n).unwrap();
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
