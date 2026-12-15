use anyhow::{Context, Result, ensure};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::{
    cell::Cell,
    io::{Read, Write},
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
}

impl Size {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            rows: rows.clamp(2, 300),
            cols: cols.clamp(12, 600),
        }
    }

    fn dimensions(self) -> (NonZeroU16, NonZeroU16) {
        (self.rows.try_into().unwrap(), self.cols.try_into().unwrap())
    }
}

impl From<Size> for PtySize {
    fn from(size: Size) -> Self {
        Self {
            rows: size.rows,
            cols: size.cols,
            ..Default::default()
        }
    }
}

pub enum Input {
    Bytes(Vec<u8>),
    Resize(Size),
}

pub trait TerminalBackend: Send + 'static {
    fn name(&self) -> &'static str;
    fn run(
        self,
        cwd: &Path,
        size: Size,
        input: mpsc::Receiver<Input>,
        output: Output,
    ) -> Result<u32>;
}

pub struct PowerShell;

impl TerminalBackend for PowerShell {
    fn name(&self) -> &'static str {
        "PowerShell"
    }

    fn run(
        self,
        cwd: &Path,
        size: Size,
        input: mpsc::Receiver<Input>,
        output: Output,
    ) -> Result<u32> {
        if crate::i18n::english() {
            ensure!(
                cwd.is_absolute() && cwd.is_dir(),
                "Project directory does not exist · {}",
                cwd.display()
            )
        } else {
            ensure!(
                cwd.is_absolute() && cwd.is_dir(),
                "项目目录不存在：{}",
                cwd.display()
            )
        };
        let program = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .map(|base| base.join(r"PowerShell\7\pwsh.exe"))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| {
                PathBuf::from(
                    std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()),
                )
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
            });
        if crate::i18n::english() {
            ensure!(
                program.is_absolute() && program.is_file(),
                "PowerShell not found"
            )
        } else {
            ensure!(
                program.is_absolute() && program.is_file(),
                "未找到 PowerShell"
            )
        };
        let mut command = CommandBuilder::new(program);
        command.args(["-NoLogo", "-NoProfile"]);
        run_pty(command, cwd, size, input, output)
    }
}

fn run_pty(
    mut command: CommandBuilder,
    cwd: &Path,
    size: Size,
    input: mpsc::Receiver<Input>,
    output: Output,
) -> Result<u32> {
    command.cwd(cwd);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    #[cfg(test)]
    command.env("APPDATA", cwd);
    let pair = native_pty_system()
        .openpty(size.into())
        .context("无法启动 ConPTY")?;
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let mut child = pair
        .slave
        .spawn_command(command)
        .context("ConPTY process startup failed")?;
    drop(pair.slave);
    let sink = output.clone();
    let pump = thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(count) = reader.read(&mut buf) {
            if count == 0 {
                break;
            }
            sink.write(&buf[..count]);
        }
    });
    let result = (|| -> Result<u32> {
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status.exit_code());
            }
            match input.recv_timeout(Duration::from_millis(250)) {
                Ok(Input::Bytes(data)) => {
                    writer.write_all(&data)?;
                    writer.flush()?;
                }
                Ok(Input::Resize(next)) => {
                    pair.master.resize(next.into())?;
                    output.resized(next);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(0),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    })();
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
    }
    drop(writer);
    drop(pair.master);
    let _ = child.wait();
    let _ = pump.join();
    result
}

struct Replies(Weak<mpsc::SyncSender<Input>>);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        first: Option<u8>,
        second: Option<u8>,
        params: &[&[u16]],
        code: char,
    ) {
        if first.is_some() || second.is_some() {
            return;
        }
        let reply = match (code, params) {
            ('n', [[6]]) => {
                let (row, col) = screen.cursor_position();
                format!("\x1b[{};{}R", row + 1, col + 1)
            }
            ('n', [[5]]) => "\x1b[0n".into(),
            ('c', [] | [[0]]) => "\x1b[?1;2c".into(),
            _ => return,
        };
        if let Some(sender) = self.0.upgrade() {
            let _ = sender.try_send(Input::Bytes(reply.into_bytes()));
        }
    }
}

struct Shared {
    parser: Mutex<vt100::Parser<Replies>>,
    ctx: eframe::egui::Context,
    visible: AtomicBool,
    repaint_pending: AtomicBool,
    revision: AtomicU64,
}

#[derive(Clone)]
pub struct Output(Arc<Shared>);

impl Output {
    fn changed(&self) {
        self.0.revision.fetch_add(1, Ordering::Release);
        // A burst of writes needs only one wakeup before the next UI frame.
        if self.0.visible.load(Ordering::Relaxed)
            && !self.0.repaint_pending.swap(true, Ordering::AcqRel)
        {
            self.0.ctx.request_repaint();
        }
    }

    pub fn write(&self, bytes: &[u8]) {
        self.0.parser.lock().unwrap().process(bytes);
        self.changed();
    }

    pub fn resized(&self, size: Size) {
        let (rows, cols) = size.dimensions();
        self.0.parser.lock().unwrap().set_size(rows, cols);
        self.changed();
    }
}

#[derive(Default)]
pub struct Screen {
    pub cells: Vec<vt100::Cell>,
    wrapped: Vec<bool>,
    pub cursor: Option<(u16, u16)>,
    pub cols: u16,
    pub scroll: usize,
    pub history: usize,
    pub application_cursor: bool,
    revision: u64,
}

pub struct Session {
    pub name: &'static str,
    pub cwd: PathBuf,
    pub screen: Screen,
    pub size: Size,
    pub exit: Option<String>,
    sender: Arc<mpsc::SyncSender<Input>>,
    result: mpsc::Receiver<Result<u32>>,
    output: Output,
    pending_scroll: Cell<Option<usize>>,
}

impl Session {
    pub fn start(
        backend: impl TerminalBackend,
        cwd: PathBuf,
        size: Size,
        ctx: eframe::egui::Context,
    ) -> Self {
        let name = backend.name();
        let (tx, rx) = mpsc::sync_channel(128);
        let sender = Arc::new(tx);
        let (done, result) = mpsc::channel();
        let (rows, cols) = size.dimensions();
        let parser =
            vt100::Parser::new_with_callbacks(rows, cols, 3000, Replies(Arc::downgrade(&sender)));
        let output = Output(Arc::new(Shared {
            parser: Mutex::new(parser),
            ctx,
            visible: AtomicBool::new(true),
            repaint_pending: AtomicBool::new(false),
            revision: AtomicU64::new(1),
        }));
        let sink = output.clone();
        let root = cwd.clone();
        thread::spawn(move || {
            let _ = done.send(backend.run(&root, size, rx, sink.clone()));
            sink.changed();
        });
        Self {
            name,
            cwd,
            size,
            screen: Screen::default(),
            exit: None,
            sender,
            result,
            output,
            pending_scroll: Cell::new(None),
        }
    }

    pub fn visible(&self, visible: bool) {
        self.output.0.visible.store(visible, Ordering::Relaxed);
    }

    pub fn update(&mut self) {
        let shared = &self.output.0;
        // Acknowledge before polling so racing writes and exits can wake us.
        shared.repaint_pending.swap(false, Ordering::AcqRel);
        if self.exit.is_none() {
            self.exit = match self.result.try_recv() {
                Ok(Ok(code)) => Some(format!("已退出 · {code}")),
                Ok(Err(error)) => Some(format!("{error:#}")),
                Err(mpsc::TryRecvError::Disconnected) => Some("终端连接已断开".into()),
                Err(mpsc::TryRecvError::Empty) => None,
            };
        }
        let revision = shared.revision.load(Ordering::Acquire);
        let view = &mut self.screen;
        if view.revision == revision && self.pending_scroll.get().is_none() {
            return;
        }
        let Ok(mut parser) = shared.parser.try_lock() else {
            shared.ctx.request_repaint_after(Duration::from_millis(8));
            return;
        };
        if let Some(offset) = self.pending_scroll.take() {
            parser.screen_mut().set_scrollback(offset);
        }
        let screen = parser.screen();
        let (rows, cols) = screen.size();
        view.revision = revision;
        view.scroll = screen.scrollback();
        view.history = screen.scrollback_len();
        view.cursor = (!screen.hide_cursor() && view.scroll == 0).then(|| screen.cursor_position());
        view.application_cursor = screen.application_cursor();
        view.cols = cols.get();
        view.cells.clear();
        view.cells
            .reserve(usize::from(rows.get()) * usize::from(cols.get()));
        view.wrapped.clear();
        for row in 0..rows.get() {
            view.wrapped.push(screen.row_wrapped(row));
            for col in 0..cols.get() {
                view.cells
                    .push(screen.cell(row, col).expect("valid screen cell").clone());
            }
        }
    }

    pub fn input(&self, bytes: Vec<u8>) -> bool {
        self.sender.try_send(Input::Bytes(bytes)).is_ok()
    }

    pub fn resize(&mut self, size: Size) {
        if self.size != size && self.sender.try_send(Input::Resize(size)).is_ok() {
            self.size = size;
        }
    }

    pub fn scroll(&self, offset: usize) {
        self.pending_scroll.set(Some(offset));
        self.output.0.ctx.request_repaint();
    }

    pub fn copy(&self, start: (u16, u16), end: (u16, u16)) -> String {
        // The PTY may be parsing more bytes. Select only what was rendered,
        // respecting wide glyphs, unwritten trailing cells, and soft wraps.
        let view = &self.screen;
        if start > end
            || start.1 >= view.cols
            || end.1 >= view.cols
            || usize::from(end.0) >= view.wrapped.len()
        {
            return String::new();
        }
        let mut text = String::new();
        for row in start.0..=end.0 {
            let offset = usize::from(row) * usize::from(view.cols);
            let first = if row == start.0 { start.1 } else { 0 };
            let limit = if row == end.0 { end.1 + 1 } else { view.cols };
            let mut next = first;
            for col in first..limit {
                let cell = &view.cells[offset + usize::from(col)];
                if cell.has_contents() && !cell.is_wide_continuation() {
                    text.extend(std::iter::repeat_n(
                        ' ',
                        usize::from(col.saturating_sub(next)),
                    ));
                    text.push_str(cell.contents());
                    next = col + 1 + u16::from(cell.is_wide());
                }
            }
            if row != end.0 && !view.wrapped[usize::from(row)] {
                text.push('\n');
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    struct Idle;

    impl TerminalBackend for Idle {
        fn name(&self) -> &'static str {
            "test"
        }

        fn run(self, _: &Path, _: Size, input: mpsc::Receiver<Input>, _: Output) -> Result<u32> {
            while input.recv().is_ok() {}
            Ok(0)
        }
    }

    #[test]
    fn repaint_is_coalesced_and_hidden_output_is_kept() {
        let mut session =
            Session::start(Idle, PathBuf::new(), Size::new(4, 24), Default::default());
        let sink = session.output.clone();
        session.visible(false);
        for _ in 0..128 {
            sink.write(b"data\r\n");
        }
        assert!(!sink.0.repaint_pending.load(Ordering::Acquire));
        session.visible(true);
        sink.write(b"before");
        sink.write(b" update");
        assert!(sink.0.repaint_pending.load(Ordering::Acquire));
        session.update();
        assert!(!sink.0.repaint_pending.load(Ordering::Acquire));
        assert_eq!(session.copy((3, 0), (3, 23)), "before update");
        assert!(session.screen.history > 100);
        sink.write(b"!");
        assert!(sink.0.repaint_pending.load(Ordering::Acquire));
    }

    #[test]
    fn scrolling_and_copying_use_the_snapshot_during_parser_contention() {
        let mut session =
            Session::start(Idle, PathBuf::new(), Size::new(4, 12), Default::default());
        let sink = session.output.clone();
        sink.write("first\r\nsecond\r\n1234567890123\r\n中文  x\r\nend".as_bytes());
        session.update();
        let parser = sink.0.parser.lock().unwrap();
        let expected = parser.screen().contents_between(0, 0, 3, 12);
        assert_eq!(session.copy((0, 0), (3, 11)), expected);
        assert_eq!(expected, "1234567890123\n中文  x\nend");
        assert_eq!(session.copy((0, 0), (4, 11)), "");
        session.scroll(1);
        session.scroll(2);
        session.update();
        assert_eq!(session.screen.scroll, 0);
        drop(parser);
        session.update();
        assert_eq!(session.screen.scroll, 2);
        assert_eq!(session.copy((0, 0), (0, 11)), "first");
    }

    fn wait_for(session: &mut Session, text: &str) {
        let start = Instant::now();
        loop {
            session.update();
            // Wait for the same rendered snapshot the caller asserts on.
            // The PTY can receive another frame between update and a parser read.
            let last = session.screen.wrapped.len().saturating_sub(1) as u16;
            let contents = session.copy((0, 0), (last, session.screen.cols.saturating_sub(1)));
            if contents.contains(text) {
                return;
            }
            assert!(
                session.exit.is_none() && start.elapsed() < Duration::from_secs(10),
                "expected {text:?}, exit {:?}, screen {contents:?}",
                session.exit
            );
            thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn powershell_persistent_session() {
        let project = tempfile::tempdir().unwrap();
        let mut session = Session::start(
            PowerShell,
            project.path().to_owned(),
            Size::new(13, 110),
            Default::default(),
        );
        wait_for(&mut session, "PS ");
        assert!(
            session.input(
                "$native = 37; Write-Host ('就绪' + $native)\r"
                    .as_bytes()
                    .to_vec()
            )
        );
        wait_for(&mut session, "就绪37");
        session.resize(Size::new(10, 94));
        assert!(session.input(
            b"Write-Host ('width' + [Console]::WindowWidth + '-' + ($native + 5))\r".to_vec()
        ));
        wait_for(&mut session, "width94-42");
        assert_eq!(session.screen.cols, 94);
        assert!(session.input(b"Write-Host ('wait' + 10); Start-Sleep 20\r".to_vec()));
        wait_for(&mut session, "wait10");
        assert!(session.input(vec![3]));
        // PowerShell discards input while processing Ctrl+C. Wait for the
        // prompt printed *after* the marker, including on a busy build host.
        wait_for(&mut session, "wait10\nPS ");
        assert!(session.input(b"Write-Host ('ready' + 2)\r".to_vec()));
        wait_for(&mut session, "ready2");
        assert!(session.input(b"exit 12\r".to_vec()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while session.exit.is_none() && Instant::now() < deadline {
            session.update();
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(session.exit.as_deref(), Some("已退出 · 12"));
    }
}
