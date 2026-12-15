//! All OS queries run on the monitor thread. No process or interface names
//! outside this service are returned by the Windows collector.
use super::*;
use windows_sys::Win32::{
    Foundation::FILETIME,
    NetworkManagement::IpHelper::*,
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{ProcessStatus::*, SystemInformation::*, Threading::*},
};

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

pub(super) fn collect() -> Frame {
    let mut frame = Frame {
        cores: std::thread::available_parallelism().ok().map(usize::from),
        cpu_model: std::env::var("PROCESSOR_IDENTIFIER").ok(),
        ..Frame::default()
    };
    // SAFETY: each call writes into initialized, correctly sized structures.
    // We only consume successful results. The current process handle is borrowed.
    unsafe {
        frame.uptime = Some(GetTickCount64() / 1000);
        let mut mem = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut mem) != 0 {
            frame.memory = Space {
                total: Some(mem.ullTotalPhys),
                used: mem.ullTotalPhys.checked_sub(mem.ullAvailPhys),
                available: Some(mem.ullAvailPhys),
            };
        }
        let (mut available, mut total, mut free) = (0, 0, 0);
        if GetDiskFreeSpaceExW(std::ptr::null(), &mut available, &mut total, &mut free) != 0 {
            frame.disk = Space {
                total: Some(total),
                used: total.checked_sub(free),
                available: Some(available),
            };
        }
        let [mut idle, mut kernel, mut user, mut start, mut exit] = [FILETIME::default(); 5];
        if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
            frame.cpu = Some((ticks(kernel) + ticks(user), ticks(idle)));
        }
        let process = GetCurrentProcess();
        let mut info = PERFORMANCE_INFORMATION::default();
        if GetPerformanceInfo(&mut info, size_of::<PERFORMANCE_INFORMATION>() as u32) != 0 {
            frame.process_count = Some(info.ProcessCount);
        }
        let mut usage = PROCESS_MEMORY_COUNTERS::default();
        let rss = (K32GetProcessMemoryInfo(
            process,
            &mut usage,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ) != 0)
            .then_some(usage.WorkingSetSize as u64);
        if GetProcessTimes(process, &mut start, &mut exit, &mut kernel, &mut user) != 0 {
            frame.service = Some(Task {
                name: "codex-link-server".into(),
                start: ticks(start),
                ticks: ticks(kernel) + ticks(user),
                rss,
                threads: None,
            });
        }
        let mut handles = 0;
        if GetProcessHandleCount(process, &mut handles) != 0 {
            frame.fds = Some(handles as usize);
        }
        let mut table = std::ptr::null_mut();
        if GetIfTable2(&mut table) == 0 && !table.is_null() {
            // GetIfTable2 returns a variable-length array owned by the OS.
            let entries = std::slice::from_raw_parts(
                std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
                (*table).NumEntries as usize,
            );
            for row in entries
                .iter()
                .filter(|r| r.Type != IF_TYPE_SOFTWARE_LOOPBACK)
            {
                frame.network.insert(
                    row.InterfaceIndex.to_string(),
                    (row.InOctets, row.OutOctets),
                );
            }
            FreeMibTable(table.cast());
        }
    }
    frame
}

#[test]
fn local_windows_probe() {
    let frame = collect();
    assert!(frame.cpu.is_some() && frame.service.is_some());
    assert!(frame.memory.total.is_some_and(|total| total > 0));
    assert!(
        frame
            .disk
            .available
            .zip(frame.disk.total)
            .is_some_and(|(a, t)| a <= t && t > 0)
    );
}
