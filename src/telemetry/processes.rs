use crate::model::ProcessSample;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::Threading::{
    GetProcessHandleCount, GetProcessIoCounters, GetProcessTimes, OpenProcess, IO_COUNTERS,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

struct PrevProc {
    cpu_100ns: u64,
    io_read: u64,
    io_write: u64,
}

pub struct ProcessTracker {
    prev: HashMap<u32, PrevProc>,
    last_sample: Option<Instant>,
    cached: Vec<ProcessSample>,
    logical_cpus: u32,
}

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

impl ProcessTracker {
    pub fn new(logical_cpus: u32) -> Self {
        Self {
            prev: HashMap::new(),
            last_sample: None,
            cached: Vec::new(),
            logical_cpus: logical_cpus.max(1),
        }
    }

    pub fn sample_if_due(&mut self) -> Vec<ProcessSample> {
        if let Some(last) = self.last_sample {
            if last.elapsed() < Duration::from_secs(2) && !self.cached.is_empty() {
                return self.cached.clone();
            }
        }
        let dt = self
            .last_sample
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(2.0)
            .max(0.2);
        self.last_sample = Some(Instant::now());

        let mut next_prev: HashMap<u32, PrevProc> = HashMap::new();
        let mut procs: Vec<ProcessSample> = Vec::new();
        let total_cpu_100ns = dt * 10_000_000.0 * (self.logical_cpus as f64);

        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return self.cached.clone();
            };
            let mut pe = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut pe).is_ok() {
                loop {
                    let pid = pe.th32ProcessID;
                    if pid != 0 {
                        let end = pe
                            .szExeFile
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(pe.szExeFile.len());
                        let name = String::from_utf16_lossy(&pe.szExeFile[..end]);
                        let mut mem_bytes = 0u64;
                        let mut handles = 0u32;
                        let mut cpu_pct = 0.0f32;
                        let mut io_read_bps = 0.0f64;
                        let mut io_write_bps = 0.0f64;

                        if let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                            let mut pmc = PROCESS_MEMORY_COUNTERS {
                                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                                ..Default::default()
                            };
                            if GetProcessMemoryInfo(hp, &mut pmc, pmc.cb).is_ok() {
                                mem_bytes = pmc.WorkingSetSize as u64;
                            }
                            let _ = GetProcessHandleCount(hp, &mut handles);

                            let (mut c_ft, mut e_ft, mut k_ft, mut u_ft) = (
                                FILETIME::default(),
                                FILETIME::default(),
                                FILETIME::default(),
                                FILETIME::default(),
                            );
                            let mut cpu_total = 0u64;
                            if GetProcessTimes(hp, &mut c_ft, &mut e_ft, &mut k_ft, &mut u_ft).is_ok() {
                                cpu_total = ft_to_u64(k_ft) + ft_to_u64(u_ft);
                            }

                            let mut ioc = IO_COUNTERS::default();
                            let (io_r, io_w) = if GetProcessIoCounters(hp, &mut ioc).is_ok() {
                                (ioc.ReadTransferCount, ioc.WriteTransferCount)
                            } else {
                                (0, 0)
                            };

                            if let Some(prev) = self.prev.get(&pid) {
                                let dcpu = cpu_total.saturating_sub(prev.cpu_100ns) as f64;
                                cpu_pct = ((dcpu / total_cpu_100ns) * 100.0).clamp(0.0, 100.0) as f32;
                                io_read_bps = io_r.saturating_sub(prev.io_read) as f64 / dt;
                                io_write_bps = io_w.saturating_sub(prev.io_write) as f64 / dt;
                            }
                            next_prev.insert(
                                pid,
                                PrevProc {
                                    cpu_100ns: cpu_total,
                                    io_read: io_r,
                                    io_write: io_w,
                                },
                            );
                            let _ = CloseHandle(hp);
                        }

                        procs.push(ProcessSample {
                            pid,
                            name,
                            cpu_pct,
                            mem_bytes,
                            io_read_bps,
                            io_write_bps,
                            threads: pe.cntThreads,
                            handles,
                        });
                    }
                    if Process32NextW(snap, &mut pe).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }

        self.prev = next_prev;
        procs.sort_by(|a, b| {
            b.cpu_pct
                .partial_cmp(&a.cpu_pct)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.mem_bytes.cmp(&a.mem_bytes))
        });
        procs.truncate(20);
        self.cached = procs.clone();
        procs
    }
}
