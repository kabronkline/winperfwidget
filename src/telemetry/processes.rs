//! Per-process CPU, memory and I/O from one `NtQuerySystemInformation(SystemProcessInformation)` call.
//!
//! The snapshot already carries every value the UI shows, so no process handle is opened, and
//! services the user may not open (Defender, dwm, ...) report real numbers instead of zeros.

use crate::model::ProcessSample;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::System::Memory::{
    VirtualAlloc, VirtualFree, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};

const SYSTEM_PROCESS_INFORMATION: u32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
const TOP_N: usize = 20;

/// How long a list is reused while a window is attached (just under two 1 s ticks).
const LIVE_INTERVAL: Duration = Duration::from_millis(1_900);
/// Time between the two snapshots when there is no recent one to compare with.
const BASELINE_GAP: Duration = Duration::from_millis(100);

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(class: u32, buf: *mut u8, len: u32, needed: *mut u32) -> i32;
}

/// Leading fields of the 64-bit `SYSTEM_PROCESS_INFORMATION`; thread records follow each entry.
#[repr(C)]
struct RawProcess {
    next_entry_offset: u32,
    number_of_threads: u32,
    _private_ws: i64,
    _hard_faults: u32,
    _threads_high_water: u32,
    _cycle_time: u64,
    create_time: i64,
    user_time: u64,
    kernel_time: u64,
    name_len: u16,
    _name_max: u16,
    name_ptr: *const u16,
    _base_priority: i32,
    pid: usize,
    _parent_pid: usize,
    handle_count: u32,
    _session: u32,
    _key: usize,
    _peak_virtual: usize,
    _virtual: usize,
    _page_faults: u32,
    _peak_ws: usize,
    working_set: usize,
    _quota_and_pagefile: [usize; 7],
    _io_ops: [i64; 3],
    read_bytes: u64,
    write_bytes: u64,
}

#[derive(Clone, Copy)]
struct PrevProc {
    pid: u32,
    create_time: i64,
    cpu_100ns: u64,
    io_read: u64,
    io_write: u64,
}

struct Ranked {
    entry: *const RawProcess,
    cpu_pct: f32,
    io_read_bps: f64,
    io_write_bps: f64,
}

/// Scratch pages for one snapshot (~1 MB). They go back to Windows as soon as the scan is done,
/// whereas the process heap can keep a freed block of this size committed for minutes.
struct Pages {
    ptr: *mut u8,
    len: usize,
}

impl Pages {
    fn new(len: usize) -> Option<Self> {
        let ptr = unsafe { VirtualAlloc(None, len, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as *mut u8;
        (!ptr.is_null()).then_some(Self { ptr, len })
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        unsafe {
            let _ = VirtualFree(self.ptr as *mut _, 0, MEM_RELEASE);
        }
    }
}

pub struct ProcessTracker {
    prev: Vec<PrevProc>,
    last_scan: Option<Instant>,
    cached: Vec<ProcessSample>,
    logical_cpus: u32,
    buf_hint: usize,
}

impl ProcessTracker {
    pub fn new(logical_cpus: u32) -> Self {
        Self {
            prev: Vec::new(),
            last_scan: None,
            cached: Vec::new(),
            logical_cpus: logical_cpus.max(1),
            buf_hint: 512 * 1024,
        }
    }

    /// The busiest processes. `fresh` skips the cached list, to name the cause of a spike.
    pub fn sample(&mut self, fresh: bool) -> Vec<ProcessSample> {
        let age = self.last_scan.map(|t| t.elapsed());
        if !fresh && !self.cached.is_empty() && age.is_some_and(|a| a < LIVE_INTERVAL) {
            return self.cached.clone();
        }
        // CPU use is the difference between two snapshots, so without a recent one take two.
        if age.map_or(true, |a| a > LIVE_INTERVAL * 2) {
            self.scan_now();
            thread::sleep(BASELINE_GAP);
        }
        self.scan_now();
        self.cached.clone()
    }

    fn scan_now(&mut self) {
        let dt = self.last_scan.map_or(2.0, |t| t.elapsed().as_secs_f64()).max(0.1);
        self.last_scan = Some(Instant::now());
        if let Some(list) = self.scan(dt) {
            self.cached = list;
        }
    }

    fn scan(&mut self, dt: f64) -> Option<Vec<ProcessSample>> {
        let mut snapshot = None;
        for _ in 0..4 {
            let buf = Pages::new(self.buf_hint)?;
            let mut needed = 0u32;
            let st = unsafe {
                NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buf.ptr, buf.len as u32, &mut needed)
            };
            if st == 0 {
                snapshot = Some(buf);
                break;
            }
            if st != STATUS_INFO_LENGTH_MISMATCH {
                break;
            }
            // Processes and threads keep starting, so leave headroom for the retry and the next scan.
            self.buf_hint = needed as usize + 64 * 1024;
        }
        let buf = snapshot?;

        let total_cpu_100ns = dt * 10_000_000.0 * self.logical_cpus as f64;
        let base = buf.ptr as *const u8;
        let mut top: Vec<Ranked> = Vec::with_capacity(TOP_N + 1);
        let mut next: Vec<PrevProc> = Vec::with_capacity(self.prev.len() + 16);
        let (mut off, mut from) = (0usize, 0usize);
        let newest = self.prev.iter().map(|p| p.create_time).max();
        loop {
            // SAFETY: the kernel filled the buffer with a chain of entries linked by next_entry_offset.
            let entry = unsafe { base.add(off) as *const RawProcess };
            let e = unsafe { &*entry };
            if e.pid != 0 {
                let cur = PrevProc {
                    pid: e.pid as u32,
                    create_time: e.create_time,
                    cpu_100ns: e.user_time + e.kernel_time,
                    io_read: e.read_bytes,
                    io_write: e.write_bytes,
                };
                // Both snapshots list processes in creation order, so a forward merge finds the match.
                let hit = self.prev[from..]
                    .iter()
                    .position(|p| p.pid == cur.pid && p.create_time == cur.create_time);
                let before = match hit {
                    Some(i) => {
                        from += i + 1;
                        Some(self.prev[from - 1])
                    }
                    // Started since the last snapshot, so everything it used belongs to this interval.
                    None if newest.is_some_and(|t| cur.create_time > t) => {
                        Some(PrevProc { cpu_100ns: 0, io_read: 0, io_write: 0, ..cur })
                    }
                    None => None,
                };
                let mut r = Ranked { entry, cpu_pct: 0.0, io_read_bps: 0.0, io_write_bps: 0.0 };
                if let Some(p) = before {
                    let dcpu = cur.cpu_100ns.saturating_sub(p.cpu_100ns) as f64;
                    r.cpu_pct = ((dcpu / total_cpu_100ns) * 100.0).clamp(0.0, 100.0) as f32;
                    r.io_read_bps = cur.io_read.saturating_sub(p.io_read) as f64 / dt;
                    r.io_write_bps = cur.io_write.saturating_sub(p.io_write) as f64 / dt;
                }
                next.push(cur);

                let ahead = |o: &Ranked| {
                    r.cpu_pct > o.cpu_pct
                        || (r.cpu_pct == o.cpu_pct
                            && e.working_set > unsafe { (*o.entry).working_set })
                };
                if top.len() < TOP_N || top.last().is_some_and(ahead) {
                    let at = top.iter().position(ahead).unwrap_or(top.len());
                    top.insert(at, r);
                    top.truncate(TOP_N);
                }
            }
            if e.next_entry_offset == 0 {
                break;
            }
            off += e.next_entry_offset as usize;
        }
        self.prev = next;

        // Only the rows that survive get a String.
        Some(
            top.iter()
                .map(|r| {
                    let e = unsafe { &*r.entry };
                    let name = if e.name_ptr.is_null() {
                        String::new()
                    } else {
                        let len = e.name_len as usize / 2;
                        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(e.name_ptr, len) })
                    };
                    ProcessSample {
                        pid: e.pid as u32,
                        name,
                        cpu_pct: r.cpu_pct,
                        mem_bytes: e.working_set as u64,
                        io_read_bps: r.io_read_bps,
                        io_write_bps: r.io_write_bps,
                        threads: e.number_of_threads,
                        handles: e.handle_count,
                    }
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_process_layout_matches_the_kernel() {
        assert_eq!(std::mem::offset_of!(RawProcess, user_time), 40);
        assert_eq!(std::mem::offset_of!(RawProcess, name_ptr), 64);
        assert_eq!(std::mem::offset_of!(RawProcess, pid), 80);
        assert_eq!(std::mem::offset_of!(RawProcess, handle_count), 96);
        assert_eq!(std::mem::offset_of!(RawProcess, working_set), 144);
        assert_eq!(std::mem::offset_of!(RawProcess, read_bytes), 232);
        assert_eq!(std::mem::offset_of!(RawProcess, write_bytes), 240);
    }

    #[test]
    fn a_process_started_between_snapshots_is_counted() {
        let mut t = ProcessTracker::new(1);
        t.scan(1.0).expect("snapshot");
        let mut child = std::process::Command::new("cmd")
            .args(["/d", "/c", "for /L %i in (1,1,100000000) do @rem"])
            .spawn()
            .expect("cmd");
        thread::sleep(Duration::from_millis(400));
        let list = t.scan(0.4).expect("snapshot");
        let _ = child.kill();
        let _ = child.wait();
        let me = list.iter().find(|p| p.pid == child.id()).expect("listed");
        assert!(me.cpu_pct > 10.0, "{}", me.cpu_pct);
    }

    #[test]
    fn scan_attributes_cpu_to_this_process() {
        let mut t = ProcessTracker::new(1);
        t.scan(1.0).expect("snapshot");
        let start = Instant::now();
        let mut x = 0u64;
        while start.elapsed() < Duration::from_millis(300) {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        let list = t.scan(start.elapsed().as_secs_f64()).expect("snapshot");
        let me = list.iter().find(|p| p.pid == std::process::id()).expect("this process is busy");
        assert!(me.cpu_pct > 40.0, "got {}", me.cpu_pct);
        assert!(me.name.to_lowercase().ends_with(".exe") && me.mem_bytes > 0 && me.handles > 0);
    }
}
