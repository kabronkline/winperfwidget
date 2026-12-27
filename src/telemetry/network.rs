use crate::model::{NetworkInventory, NetworkSample};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};

struct PrevNet {
    sent: u64,
    recv: u64,
    pkts: u64,
    baseline_sent: u64,
    baseline_recv: u64,
}

pub struct NetworkTracker {
    prev: HashMap<u64, PrevNet>,
    last_ts: Option<Instant>,
    desc_to_id: HashMap<String, String>,
}

impl NetworkTracker {
    pub fn new(inventory: &[NetworkInventory]) -> Self {
        let mut desc_to_id = HashMap::new();
        for n in inventory {
            desc_to_id.insert(n.description.to_lowercase(), n.id.clone());
        }
        Self {
            prev: HashMap::new(),
            last_ts: None,
            desc_to_id,
        }
    }

    pub fn sample(&mut self, inventory: &[NetworkInventory]) -> Vec<NetworkSample> {
        let now = Instant::now();
        let dt = self
            .last_ts
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(1.0)
            .max(0.05);
        self.last_ts = Some(now);

        let mut samples = Vec::with_capacity(inventory.len());
        let mut by_id: HashMap<String, NetworkSample> = HashMap::new();

        unsafe {
            let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table_ptr).is_ok() && !table_ptr.is_null() {
                let table = &*table_ptr;
                let count = table.NumEntries as usize;
                let rows = std::slice::from_raw_parts(table.Table.as_ptr(), count);
                for row in rows {
                    if row.Type == 24 || row.Type == 131 {
                        continue;
                    }
                    let end = row.Description.iter().position(|&c| c == 0).unwrap_or(row.Description.len());
                    let desc = String::from_utf16_lossy(&row.Description[..end]).trim().to_string();
                    let Some(id) = self.desc_to_id.get(&desc.to_lowercase()).cloned() else {
                        continue;
                    };
                    let luid = row.InterfaceLuid.Value;
                    let sent = row.OutOctets;
                    let recv = row.InOctets;
                    let pkts = row.InUcastPkts + row.OutUcastPkts + row.InNUcastPkts + row.OutNUcastPkts;
                    let errs = row.InErrors + row.OutErrors;
                    let is_up = row.OperStatus.0 == 1;
                    let raw_link = row.ReceiveLinkSpeed.max(row.TransmitLinkSpeed);
                    let link = if raw_link == u64::MAX || !is_up { 0 } else { raw_link };

                    let (send_bps, recv_bps, pps, total_sent, total_recv) =
                        if let Some(p) = self.prev.get_mut(&luid) {
                            let ds = sent.saturating_sub(p.sent) as f64 / dt;
                            let dr = recv.saturating_sub(p.recv) as f64 / dt;
                            let dp = pkts.saturating_sub(p.pkts) as f64 / dt;
                            p.sent = sent;
                            p.recv = recv;
                            p.pkts = pkts;
                            (
                                ds,
                                dr,
                                dp,
                                sent.saturating_sub(p.baseline_sent),
                                recv.saturating_sub(p.baseline_recv),
                            )
                        } else {
                            self.prev.insert(
                                luid,
                                PrevNet {
                                    sent,
                                    recv,
                                    pkts,
                                    baseline_sent: sent,
                                    baseline_recv: recv,
                                },
                            );
                            (0.0, 0.0, 0.0, 0, 0)
                        };

                    by_id.insert(
                        id.clone(),
                        NetworkSample {
                            id,
                            send_bps,
                            recv_bps,
                            total_sent_bytes: total_sent,
                            total_recv_bytes: total_recv,
                            packets_per_sec: pps,
                            errors: errs,
                            is_up,
                            link_speed_bps: link,
                        },
                    );
                }
                FreeMibTable(table_ptr as *const _);
            }
        }

        for n in inventory {
            if let Some(s) = by_id.remove(&n.id) {
                samples.push(s);
            } else {
                samples.push(NetworkSample {
                    id: n.id.clone(),
                    is_up: n.is_up,
                    link_speed_bps: n.link_speed_bps,
                    ..Default::default()
                });
            }
        }
        samples
    }
}
