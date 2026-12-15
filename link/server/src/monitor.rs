//! Read-only host telemetry. The API only takes a snapshot of the published
//! frame, so polling cannot trigger filesystem work or block database access.
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    sync::{Arc, Once, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const INTERVAL: u64 = 5;
const HISTORY: usize = 60;
const TOP: usize = 10;
static LATEST: RwLock<Option<Arc<Value>>> = RwLock::new(None);

pub(super) fn start() {
    static START: Once = Once::new();
    START.call_once(|| {
        if let Err(error) = std::thread::Builder::new()
            .name("link-metrics".into())
            .spawn(run)
        {
            eprintln!("Host metrics unavailable ({error})");
        }
    });
}

pub(super) fn snapshot() -> Value {
    let frame = LATEST.read().unwrap_or_else(|err| err.into_inner()).clone();
    frame
        .as_deref()
        .cloned()
        .unwrap_or_else(|| Sampler::default().render(Frame::default(), 0, 0.0))
}

fn run() {
    let mut sampler = Sampler::default();
    let started = Instant::now();
    let mut last = started;
    loop {
        let now = Instant::now();
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        #[cfg(target_os = "linux")]
        let mut frame = linux::collect();
        #[cfg(windows)]
        let mut frame = windows::collect();
        #[cfg(not(any(target_os = "linux", windows)))]
        let mut frame = Frame::default();
        frame
            .service_uptime
            .get_or_insert(started.elapsed().as_secs());
        frame.database = database("link.sqlite3");
        frame.executable = std::env::current_exe()
            .ok()
            .and_then(|p| fs::metadata(p).ok())
            .map(|m| m.len());
        let value = Arc::new(sampler.render(frame, ts, (now - last).as_secs_f64()));
        let old = LATEST
            .write()
            .unwrap_or_else(|err| err.into_inner())
            .replace(value);
        drop(old);
        last = now;
        std::thread::sleep(Duration::from_secs(INTERVAL));
    }
}

fn database(path: &str) -> [Option<u64>; 3] {
    let main = fs::metadata(path).ok().map(|m| m.len());
    let sidecar = |suffix: &str| match fs::metadata(format!("{path}-{suffix}")) {
        Ok(meta) => Some(meta.len()),
        Err(err) if main.is_some() && err.kind() == std::io::ErrorKind::NotFound => Some(0),
        _ => None,
    };
    [main, sidecar("wal"), sidecar("shm")]
}

#[derive(Default)]
struct Space {
    total: Option<u64>,
    used: Option<u64>,
    available: Option<u64>,
}

impl Space {
    fn json(&self) -> Value {
        json!({"total": self.total, "used": self.used, "available": self.available})
    }
}

#[derive(Default)]
struct Task {
    name: String,
    start: u64,
    ticks: u64,
    rss: Option<u64>,
    threads: Option<u64>,
}

#[derive(Default)]
struct Frame {
    cpu: Option<(u64, u64)>, // aggregate ticks, idle ticks
    cpu_model: Option<String>,
    process_count: Option<u32>,
    kernel: Option<String>,
    inodes: Space,
    executable: Option<u64>,
    cores: Option<usize>,
    uptime: Option<u64>,
    load: Option<[f64; 3]>,
    memory: Space,
    swap: Space,
    network: HashMap<String, (u64, u64)>,
    disk: Space,
    disk_io: Option<(u64, u64)>,
    service: Option<Task>,
    service_uptime: Option<u64>,
    service_io: Option<(u64, u64)>,
    fds: Option<usize>,
    database: [Option<u64>; 3],
    processes: HashMap<u32, Task>,
}

#[derive(Default)]
struct Sampler {
    prev: Frame,
    history: VecDeque<Value>,
}

fn percent(numerator: u64, total: u64) -> Option<f64> {
    (total > 0).then(|| ((numerator.min(total) as f64 / total as f64) * 10000.0).round() / 100.0)
}

fn task_cpu(task: &Task, previous: Option<&Task>, ticks: Option<u64>) -> Option<f64> {
    let old = previous.filter(|old| old.start == task.start)?;
    percent(task.ticks.checked_sub(old.ticks)?, ticks?)
}

fn rates(
    current: Option<(u64, u64)>,
    previous: Option<(u64, u64)>,
    elapsed: f64,
) -> (Option<u64>, Option<u64>) {
    let Some(((a, b), (old_a, old_b))) = current.zip(previous) else {
        return (None, None);
    };
    let rate = |now: u64, old| {
        let delta = now.checked_sub(old)?;
        (elapsed > 0.0 && elapsed.is_finite()).then(|| (delta as f64 / elapsed).round() as u64)
    };
    (rate(a, old_a), rate(b, old_b))
}

fn top_tasks(current: &Frame, prev: &Frame, ticks: Option<u64>) -> Vec<Value> {
    let mut rows = current
        .processes
        .iter()
        .map(|(&pid, task)| (pid, task, task_cpu(task, prev.processes.get(&pid), ticks)))
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|&(pid, task, _)| (std::cmp::Reverse(task.rss), pid));
    let heavy = rows
        .iter()
        .filter(|(_, t, _)| t.rss.is_some())
        .take(TOP)
        .map(|r| r.0)
        .collect::<Vec<_>>();
    rows.sort_unstable_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.rss.cmp(&a.1.rss))
            .then_with(|| a.0.cmp(&b.0))
    });
    rows.into_iter()
        .enumerate()
        .filter(|(i, (pid, _, cpu))| (*i < TOP && cpu.is_some()) || heavy.contains(pid))
        .map(
            |(_, (pid, task, cpu))| json!({"pid":pid, "name":task.name, "cpu":cpu, "rss":task.rss}),
        )
        .collect()
}

impl Sampler {
    fn render(&mut self, frame: Frame, ts: u64, elapsed: f64) -> Value {
        let prev = &self.prev;
        let ticks = frame
            .cpu
            .zip(prev.cpu)
            .and_then(|(new, old)| new.0.checked_sub(old.0));
        let cpu = ticks.and_then(|total| {
            let idle = frame.cpu?.1.checked_sub(prev.cpu?.1)?;
            percent(total.checked_sub(idle)?, total)
        });
        let service = frame.service.as_ref();
        let service_cpu = service.and_then(|t| task_cpu(t, prev.service.as_ref(), ticks));
        let rss = service.and_then(|t| t.rss);
        let mem = frame
            .memory
            .used
            .zip(frame.memory.total)
            .and_then(|(used, total)| percent(used, total));
        // Measure each interface independently. A newly attached interface can
        // have a large pre-existing counter which is not traffic in this interval.
        let mut rx = None;
        let mut tx = None;
        for (name, counters) in &frame.network {
            let (a, b) = rates(Some(*counters), prev.network.get(name).copied(), elapsed);
            if let Some(n) = a {
                rx = Some(rx.unwrap_or(0_u64).saturating_add(n));
            }
            if let Some(n) = b {
                tx = Some(tx.unwrap_or(0_u64).saturating_add(n));
            }
        }
        let (read, write) = rates(frame.disk_io, prev.disk_io, elapsed);
        let (service_read, service_write) = rates(frame.service_io, prev.service_io, elapsed);
        let available = frame.cpu.is_some() || frame.memory.total.is_some();
        if available {
            if self.history.len() == HISTORY {
                self.history.pop_front();
            }
            self.history
                .push_back(json!({"ts":ts,"cpu":cpu,"mem":mem,"rx":rx,"tx":tx,
                "read":read,"write":write,"serviceCpu":service_cpu,"serviceRss":rss}));
        }
        let mut disk = frame.disk.json();
        disk["read"] = json!(read);
        disk["write"] = json!(write);
        let [size, wal, shm] = frame.database;
        let totals = (!frame.network.is_empty()).then(|| {
            frame
                .network
                .values()
                .fold((0u64, 0u64), |(rx, tx), &(a, b)| {
                    (rx.saturating_add(a), tx.saturating_add(b))
                })
        });
        let host = json!({"arch":std::env::consts::ARCH,"system":std::env::consts::OS,"kernel":frame.kernel,
            "cpuModel":frame.cpu_model,"inodes":frame.inodes.json(),"binary":frame.executable,
            "processCount":frame.process_count.or_else(||(!frame.processes.is_empty()).then_some(frame.processes.len() as u32)),
            "received":totals.map(|p|p.0),"sent":totals.map(|p|p.1)});
        let result = json!({
            "host":host,"available":available, "ts":ts,"interval":INTERVAL, "uptime":frame.uptime,
            "cores":frame.cores, "cpu":cpu, "load":frame.load,
            "memory":frame.memory.json(), "swap":frame.swap.json(),
            "network":{"rx":rx,"tx":tx}, "disk":disk,
            "service":{"pid":std::process::id(),"cpu":service_cpu,"rss":rss,
                "threads":service.and_then(|t| t.threads),"fds":frame.fds,
                "read":service_read,"write":service_write,"uptime":frame.service_uptime},
            "database":{"size":size,"wal":wal,"shm":shm},
            "processes":top_tasks(&frame, prev, ticks), "history":self.history
        });
        self.prev = frame;
        result
    }
}

#[cfg(windows)]
mod windows;

#[cfg(any(target_os = "linux", test))]
mod linux {
    #[cfg(target_os = "linux")]
    use super::Frame;
    use super::{HashMap, Space, Task};
    #[cfg(target_os = "linux")]
    use std::{fs, os::unix::fs::MetadataExt, path::Path};

    fn number(s: &str) -> Option<u64> {
        s.parse().ok()
    }

    fn cpu(text: &str) -> Option<(u64, u64)> {
        let mut fields = text.lines().next()?.split_ascii_whitespace();
        if fields.next()? != "cpu" {
            return None;
        }
        // Guest time is already included in user/nice.
        let mut total = 0_u64;
        let mut idle = 0_u64;
        for i in 0..8 {
            let n = number(fields.next()?)?;
            total = total.checked_add(n)?;
            if matches!(i, 3 | 4) {
                idle = idle.checked_add(n)?;
            }
        }
        Some((total, idle))
    }

    fn memory(text: &str, total: &str, available: &str) -> Space {
        let field = |key: &str| {
            let mut fields = text
                .lines()
                .find_map(|line| line.strip_prefix(key))?
                .split_ascii_whitespace();
            let kib = number(fields.next()?)?;
            if fields.next()? != "kB" {
                return None;
            }
            kib.checked_mul(1024)
        };
        let total = field(total);
        let available = field(available);
        let used = total.zip(available).and_then(|(t, a)| t.checked_sub(a));
        Space {
            total,
            used,
            available,
        }
    }

    fn network(text: &str) -> HashMap<String, (u64, u64)> {
        text.lines()
            .filter_map(|line| {
                let (name, data) = line.rsplit_once(':')?;
                let name = name.trim();
                if name == "lo" || name.is_empty() {
                    return None;
                }
                let mut fields = data.split_ascii_whitespace();
                Some((
                    name.to_string(),
                    (number(fields.next()?)?, number(fields.nth(7)?)?),
                ))
            })
            .collect()
    }

    #[cfg(target_os = "linux")]
    fn filesystem() -> Option<(Space, Space)> {
        let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: NUL-terminated path, valid out-pointer, read only after success.
        let info = unsafe {
            if libc::statvfs(c".".as_ptr(), stat.as_mut_ptr()) != 0 {
                return None;
            }
            stat.assume_init()
        };
        let bytes = |n| u64::try_from(u128::from(info.f_frsize) * u128::from(n)).ok();
        Some((
            Space {
                total: bytes(info.f_blocks),
                used: info.f_blocks.checked_sub(info.f_bfree).and_then(bytes),
                available: bytes(info.f_bavail),
            },
            Space {
                total: Some(info.f_files),
                used: info.f_files.checked_sub(info.f_ffree),
                available: Some(info.f_favail),
            },
        ))
    }

    fn disk_io(text: &str, major: u32, minor: u32) -> Option<(u64, u64)> {
        // Match only the backing volume. Adding partition and parent would double count.
        text.lines().find_map(|line| {
            let mut f = line.split_ascii_whitespace();
            if f.next()?.parse::<u32>().ok()? != major || f.next()?.parse::<u32>().ok()? != minor {
                return None;
            }
            let read = number(f.nth(3)?)?.checked_mul(512)?;
            let write = number(f.nth(3)?)?.checked_mul(512)?;
            Some((read, write))
        })
    }

    fn service_io(text: &str) -> Option<(u64, u64)> {
        let bytes = |key: &str| number(text.lines().find_map(|l| l.strip_prefix(key))?.trim());
        Some((bytes("read_bytes:")?, bytes("write_bytes:")?))
    }

    fn task(text: &str, pagesize: Option<u64>) -> Option<Task> {
        // comm can contain whitespace, control characters, and parentheses.
        let (head, data) = text.rsplit_once(')')?;
        let name = head
            .split_once('(')?
            .1
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            .take(16)
            .collect();
        let mut fields = data.split_ascii_whitespace();
        let ticks = number(fields.nth(11)?)?.checked_add(number(fields.next()?)?)?;
        let threads = number(fields.nth(4)?);
        let start = number(fields.nth(1)?)?;
        let rss = number(fields.nth(1)?).and_then(|pages| pages.checked_mul(pagesize?));
        Some(Task {
            name,
            start,
            ticks,
            rss,
            threads,
        })
    }

    #[cfg(target_os = "linux")]
    fn read_task(path: &Path, pagesize: Option<u64>) -> Option<Task> {
        let bytes = fs::read(path).ok()?;
        task(&String::from_utf8_lossy(&bytes), pagesize)
    }

    fn decimals(s: &str) -> Option<f64> {
        s.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
    }

    fn load(text: &str) -> Option<[f64; 3]> {
        let mut values = text.split_ascii_whitespace().map_while(decimals);
        Some([values.next()?, values.next()?, values.next()?])
    }

    #[cfg(target_os = "linux")]
    pub(super) fn collect() -> Frame {
        let mut frame = Frame::default();
        // SAFETY: sysconf takes a supported integer selector and no pointers.
        let sys = |key| {
            u64::try_from(unsafe { libc::sysconf(key) })
                .ok()
                .filter(|v| *v > 0)
        };
        let pagesize = sys(libc::_SC_PAGESIZE);
        let hz = sys(libc::_SC_CLK_TCK);
        if let Ok(text) = fs::read_to_string("/proc/stat") {
            frame.cpu = cpu(&text);
            frame.cores = Some(
                text.lines()
                    .filter(|l| {
                        l.strip_prefix("cpu")
                            .and_then(|s| s.as_bytes().first())
                            .is_some_and(u8::is_ascii_digit)
                    })
                    .count(),
            )
            .filter(|&n| n > 0);
        }
        if let Ok(text) = fs::read_to_string("/proc/meminfo") {
            frame.memory = memory(&text, "MemTotal:", "MemAvailable:");
            frame.swap = memory(&text, "SwapTotal:", "SwapFree:");
        }
        if let Ok(text) = fs::read_to_string("/proc/loadavg") {
            frame.load = load(&text);
        }
        if let Ok(text) = fs::read_to_string("/proc/net/dev") {
            frame.network = network(&text);
        }
        (frame.disk, frame.inodes) = filesystem().unwrap_or_default();
        // Read immutable hardware descriptors once, outside the request path.
        static HOST: std::sync::OnceLock<(Option<String>, Option<String>)> =
            std::sync::OnceLock::new();
        (frame.cpu_model, frame.kernel) = HOST
            .get_or_init(|| {
                let model = fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| {
                    s.lines().find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        matches!(key.trim(), "model name" | "Hardware" | "cpu model")
                            .then(|| value.trim().chars().take(96).collect())
                    })
                });
                let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
                    .ok()
                    .map(|s| s.trim().chars().take(80).collect());
                (model, kernel)
            })
            .clone();
        if let Ok(meta) = fs::metadata(".")
            && let Ok(text) = fs::read_to_string("/proc/diskstats")
        {
            frame.disk_io = disk_io(&text, libc::major(meta.dev()), libc::minor(meta.dev()));
        }
        frame.service = read_task(Path::new("/proc/self/stat"), pagesize);
        if let Ok(text) = fs::read_to_string("/proc/uptime")
            && let Some(seconds) = text.split_ascii_whitespace().next().and_then(decimals)
        {
            frame.uptime = Some(seconds as u64);
            frame.service_uptime = frame
                .service
                .as_ref()
                .and_then(|t| Some((seconds - t.start as f64 / hz? as f64) as u64));
        }
        if let Ok(text) = fs::read_to_string("/proc/self/io") {
            frame.service_io = service_io(&text);
        }
        // Exclude read_dir's own descriptor.
        frame.fds = fs::read_dir("/proc/self/fd")
            .ok()
            .map(|d| d.count().saturating_sub(1));
        if let Ok(entries) = fs::read_dir("/proc") {
            let pids = entries
                .flatten()
                .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
            for pid in pids.take(4096) {
                if let Some(task) = read_task(Path::new(&format!("/proc/{pid}/stat")), pagesize) {
                    frame.processes.insert(pid, task);
                }
            }
        }
        frame
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn procfs_units_and_accounting() {
            assert_eq!(cpu("cpu 4 2 3 80 5 1 2 3 1 1\ncpu0 20"), Some((100, 85)));
            assert_eq!(cpu("cpu 1 2 3"), None);
            assert_eq!(load("1.25 0.2 2 2/40 5555"), Some([1.25, 0.2, 2.0]));
            assert!(load("NaN 0 1").is_none());
            let text = "MemTotal: 16000 kB\nMemFree: 10 kB\nMemAvailable: 4000 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB";
            let ram = memory(text, "MemTotal:", "MemAvailable:");
            assert_eq!(ram.used, Some(12000 * 1024));
            assert_eq!(memory(text, "SwapTotal:", "SwapFree:").used, Some(0));
            assert_eq!(memory(text, "MemTotal:", "missing").used, None);
        }

        #[test]
        fn io_counters_are_disjoint() {
            let devices =
                network("lo: 100 0 0 0 0 0 0 0 100\neth0: 32 2 3 4 5 6 7 8 64 10\ntun0: bad");
            assert_eq!(devices.len(), 1);
            assert_eq!(devices["eth0"], (32, 64));
            let disks = "8 0 sda 101 102 103 104 105 106 107\n 8 1 sda1 1 2 3 4 5 6 7 8";
            assert_eq!(disk_io(disks, 8, 1), Some((3 * 512, 7 * 512)));
            assert_eq!(disk_io(disks, 8, 2), None);
            let stats = "rchar: 222\nwchar: 444\nread_bytes: 50\nwrite_bytes: 75\ncancelled_write_bytes: 10";
            assert_eq!(service_io(stats), Some((50, 75)));
        }

        #[test]
        fn comm_is_short_and_can_contain_parentheses() {
            let line = "12 (a (b) c\n\u{202e} 0123456789) S 4 5 6 7 8 9 10 11 12 13 14 15 16 17 -18 19 20 21 22 23 24 25";
            let result = task(line, Some(4096)).unwrap();
            assert_eq!(result.name, "a (b) c 01234567");
            assert_eq!(result.ticks, 29);
            assert_eq!(result.threads, Some(20));
            assert_eq!(result.start, 22);
            assert_eq!(result.rss, Some(24 * 4096));
            assert!(task("12 (empty) S", Some(4096)).is_none());
        }

        #[test]
        #[cfg(target_os = "linux")]
        fn local_read_only_probe() {
            if !Path::new("/proc/self/stat").exists() {
                return;
            }
            let frame = collect();
            assert!(frame.cpu.is_some());
            assert!(frame.cores.is_some());
            assert!(frame.memory.total.is_some_and(|t| t > 0));
            assert!(frame.disk.total.is_some_and(|t| t > 0));
            assert!(
                frame
                    .service
                    .as_ref()
                    .is_some_and(|t| t.threads.is_some_and(|n| n > 0))
            );
            assert!(frame.uptime >= frame.service_uptime);
            assert!(frame.processes.len() <= 4096);
            let mut sampler = super::super::Sampler::default();
            sampler.render(frame, 1, 0.0);
            let second = sampler.render(collect(), 2, 1.0);
            assert!(second["available"].as_bool().unwrap());
            assert_eq!(second["history"].as_array().unwrap().len(), 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(step: u64) -> Frame {
        Frame {
            cpu: Some((step * 400, step * 300)),
            memory: Space {
                total: Some(1000),
                used: Some(400),
                available: Some(600),
            },
            network: HashMap::from([("eth0".into(), (step * 500, step * 100))]),
            service: Some(Task {
                ticks: step * 5,
                rss: Some(512),
                ..Default::default()
            }),
            disk_io: Some((step * 2000, step * 800)),
            service_io: Some((step * 200, step * 80)),
            ..Default::default()
        }
    }

    #[test]
    fn first_sample_missing_metrics_and_counter_resets() {
        let mut sampler = Sampler::default();
        let absent = sampler.render(Frame::default(), 1, 5.0);
        assert_eq!(absent["available"], false);
        assert!(absent["disk"]["total"].is_null());
        assert!(absent["database"]["size"].is_null());
        assert!(absent["history"].as_array().unwrap().is_empty());
        let first = sampler.render(sample(1), 5, 5.0);
        assert!(first["cpu"].is_null());
        assert!(first["network"]["rx"].is_null());
        assert!(first["service"]["read"].is_null());
        let mut frame = sample(2);
        frame.network.insert("new".into(), (100000, 200000));
        let second = sampler.render(frame, 12, 2.5);
        assert_eq!(second["cpu"], 25.0);
        assert_eq!(second["service"]["cpu"], 1.25);
        assert_eq!(second["network"], json!({"rx":200,"tx":40}));
        assert_eq!(second["host"]["received"], 101000);
        assert_eq!(second["host"]["sent"], 200200);
        assert!(second["host"]["cpuModel"].is_null());
        assert_eq!(second["service"]["read"], 80);
        assert_eq!(second["disk"]["write"], 320);
        assert_eq!(second["history"][1]["mem"], 40.0);
        assert_eq!(second["history"][1]["serviceRss"], 512);
        let third = sampler.render(sample(0), 13, 5.0);
        assert!(third["cpu"].is_null());
        assert!(third["disk"]["read"].is_null());
        assert_eq!(rates(Some((8, 10)), Some((2, 4)), 0.0), (None, None));
    }

    #[test]
    fn cpu_and_rss_leaders_are_deduplicated_and_pid_reuse_is_ignored() {
        let mut a = sample(1);
        let mut b = sample(2);
        for pid in 1..=30 {
            a.processes.insert(pid, Task::default());
            b.processes.insert(
                pid,
                Task {
                    name: "worker".into(),
                    start: u64::from(pid == 30),
                    ticks: u64::from(pid),
                    rss: Some(u64::from(31 - pid)),
                    ..Default::default()
                },
            );
        }
        let rows = top_tasks(&b, &a, Some(400));
        assert_eq!(rows.len(), TOP * 2);
        assert_eq!(rows[0]["pid"], 29);
        assert!(rows.iter().any(|row| row["pid"] == 1));
        assert!(!rows.iter().any(|row| row["pid"] == 30));
        assert!(rows.iter().all(|row| row.as_object().unwrap().len() == 4));
        for task in b.processes.values_mut() {
            task.rss = Some(task.ticks);
        }
        assert_eq!(top_tasks(&b, &a, Some(400)).len(), TOP + 1);
    }

    #[test]
    fn history_is_bounded_and_oldest_first() {
        let mut sampler = Sampler::default();
        for i in 0..(HISTORY as u64 + 5) {
            sampler.render(sample(i), i, 5.0);
        }
        assert_eq!(sampler.history.len(), HISTORY);
        assert_eq!(sampler.history.front().unwrap()["ts"], 5);
        assert_eq!(sampler.history.back().unwrap()["ts"], HISTORY + 4);
    }
}
