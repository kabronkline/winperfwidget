use crate::model::{NetworkInventory, NetworkSample};
use std::time::Instant;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfEntry2, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;

/// How often an adapter that is missing (USB or VPN unplugged) is looked up again, in samples.
const RESOLVE_EVERY: u32 = 15;
/// How often a disconnected adapter is asked whether its link came up, in samples.
const DOWN_EVERY: u32 = 4;

#[derive(Default)]
struct Adapter {
    luid: Option<NET_LUID_LH>,
    /// When the counters below were read; `None` before the first reading.
    read_at: Option<Instant>,
    sent: u64,
    recv: u64,
    pkts: u64,
    baseline_sent: u64,
    baseline_recv: u64,
    /// Samples to skip while the link is down, and what to report meanwhile.
    skip: u32,
    down: NetworkSample,
}

pub struct NetworkTracker {
    /// Same order as the inventory.
    adapters: Vec<Adapter>,
    since_resolve: u32,
}

impl NetworkTracker {
    pub fn new(inventory: &[NetworkInventory]) -> Self {
        let mut t = Self {
            adapters: inventory.iter().map(|_| Adapter::default()).collect(),
            since_resolve: 0,
        };
        t.resolve(inventory);
        t
    }

    /// Maps inventory descriptions to interface LUIDs. The full table (every NDIS filter and
    /// miniport) is only walked here, not on each sample.
    fn resolve(&mut self, inventory: &[NetworkInventory]) {
        self.since_resolve = 0;
        unsafe {
            let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table_ptr).is_err() || table_ptr.is_null() {
                return;
            }
            let table = &*table_ptr;
            let rows = std::slice::from_raw_parts(table.Table.as_ptr(), table.NumEntries as usize);
            for row in rows.iter().filter(|r| r.Type != 24 && r.Type != 131) {
                let end = row.Description.iter().position(|&c| c == 0).unwrap_or(row.Description.len());
                let desc = String::from_utf16_lossy(&row.Description[..end]).trim().to_lowercase();
                for (a, n) in self.adapters.iter_mut().zip(inventory) {
                    if n.description.to_lowercase() == desc {
                        a.luid = Some(row.InterfaceLuid);
                    }
                }
            }
            FreeMibTable(table_ptr as *const _);
        }
    }

    pub fn sample(&mut self, inventory: &[NetworkInventory]) -> Vec<NetworkSample> {
        self.since_resolve += 1;
        if self.since_resolve >= RESOLVE_EVERY && self.adapters.iter().any(|a| a.luid.is_none()) {
            self.resolve(inventory);
        }
        inventory.iter().zip(&mut self.adapters).map(|(n, a)| a.sample(n)).collect()
    }
}

impl Adapter {
    fn sample(&mut self, n: &NetworkInventory) -> NetworkSample {
        if let Some(luid) = self.luid {
            if self.skip > 0 {
                self.skip -= 1;
                return self.down.clone();
            }
            let mut row = MIB_IF_ROW2 { InterfaceLuid: luid, ..Default::default() };
            if unsafe { GetIfEntry2(&mut row) }.is_ok() {
                return self.update(&row, Instant::now(), &n.id);
            }
            // Unplugged. Its counters start over if it comes back.
            *self = Self::default();
        }
        NetworkSample {
            id: n.id.clone(),
            is_up: n.is_up,
            link_speed_bps: n.link_speed_bps,
            ..Default::default()
        }
    }

    fn update(&mut self, row: &MIB_IF_ROW2, now: Instant, id: &str) -> NetworkSample {
        let (sent, recv) = (row.OutOctets, row.InOctets);
        let pkts = row.InUcastPkts + row.OutUcastPkts + row.InNUcastPkts + row.OutNUcastPkts;
        let dt = match self.read_at.replace(now) {
            Some(last) => now.duration_since(last).as_secs_f64().max(0.05),
            None => {
                (self.sent, self.recv, self.pkts) = (sent, recv, pkts);
                (self.baseline_sent, self.baseline_recv) = (sent, recv);
                1.0
            }
        };
        let is_up = row.OperStatus.0 == 1;
        let raw_link = row.ReceiveLinkSpeed.max(row.TransmitLinkSpeed);
        let out = NetworkSample {
            id: id.to_string(),
            send_bps: sent.saturating_sub(self.sent) as f64 / dt,
            recv_bps: recv.saturating_sub(self.recv) as f64 / dt,
            total_sent_bytes: sent.saturating_sub(self.baseline_sent),
            total_recv_bytes: recv.saturating_sub(self.baseline_recv),
            packets_per_sec: pkts.saturating_sub(self.pkts) as f64 / dt,
            errors: row.InErrors + row.OutErrors,
            is_up,
            link_speed_bps: if raw_link == u64::MAX || !is_up { 0 } else { raw_link },
        };
        (self.sent, self.recv, self.pkts) = (sent, recv, pkts);
        if !is_up {
            self.skip = DOWN_EVERY - 1;
            self.down = NetworkSample { send_bps: 0.0, recv_bps: 0.0, packets_per_sec: 0.0, ..out.clone() };
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use windows::Win32::NetworkManagement::Ndis::IF_OPER_STATUS;

    #[test]
    fn rates_cover_the_time_since_the_last_reading() {
        let row = |recv: u64, up: bool| MIB_IF_ROW2 {
            InOctets: recv,
            OperStatus: IF_OPER_STATUS(if up { 1 } else { 2 }),
            ..Default::default()
        };
        let at = |secs: u64| Duration::from_secs(secs);
        let (t0, mut a) = (Instant::now(), Adapter::default());
        assert_eq!(a.update(&row(5_000, true), t0, "eth").recv_bps, 0.0);
        assert_eq!(a.update(&row(6_000, true), t0 + at(1), "eth").recv_bps, 1_000.0);

        // The link drops during a transfer. That sample counts it, the repeated ones do not.
        assert_eq!(a.update(&row(6_500, false), t0 + at(2), "eth").recv_bps, 500.0);
        assert_eq!((a.skip, a.down.recv_bps, a.down.is_up), (DOWN_EVERY - 1, 0.0, false));

        // Back four seconds later: the average over all of them, not a spike.
        let s = a.update(&row(14_500, true), t0 + at(6), "eth");
        assert_eq!((s.recv_bps, s.total_recv_bytes, s.is_up), (2_000.0, 9_500, true));
    }
}
