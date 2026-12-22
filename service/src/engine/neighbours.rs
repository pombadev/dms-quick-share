//! Which network card is behind an address, from the kernel's list of devices on the same network.

use std::net::{IpAddr, SocketAddr};

/// `None` for anything that isn't directly on this computer's own network.
pub fn hardware_of(address: &str) -> Option<String> {
    let IpAddr::V4(ip) = address.parse::<SocketAddr>().ok()?.ip() else { return None };
    find(&std::fs::read_to_string(table_file()).ok()?, &ip.to_string())
}

fn table_file() -> String {
    // Tests run over loopback, which has no neighbours
    let for_tests = cfg!(debug_assertions).then(|| std::env::var("QSHARE_NEIGHBOURS").ok()).flatten();
    for_tests.unwrap_or_else(|| "/proc/net/arp".into())
}

fn find(table: &str, ip: &str) -> Option<String> {
    const COMPLETE: u32 = 0x2;
    let mut found = table.lines().skip(1).filter_map(|line| {
        let fields: Vec<_> = line.split_whitespace().collect();
        let [address, _, flags, hardware, ..] = fields[..] else { return None };
        let flags = u32::from_str_radix(flags.trim_start_matches("0x"), 16).ok()?;
        let is_known = flags & COMPLETE != 0 && hardware != "00:00:00:00:00:00";
        (address == ip && is_known).then(|| hardware.to_lowercase())
    });
    let first = found.next()?;
    // The same address on two networks doesn't say which device this is
    found.all(|it| it == first).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "\
IP address       HW type     Flags       HW address            Mask     Device
192.168.1.7      0x1         0x2         AA:bb:cc:dd:ee:01     *        wlan0
192.168.1.8      0x1         0x0         00:00:00:00:00:00     *        wlan0
192.168.1.9      0x1         0x2         aa:bb:cc:dd:ee:03     *        wlan0
192.168.1.9      0x1         0x2         aa:bb:cc:dd:ee:04     *        eth0
";

    #[test]
    fn only_certain_answers_count() {
        assert_eq!(find(TABLE, "192.168.1.7").as_deref(), Some("aa:bb:cc:dd:ee:01"));
        assert_eq!(find(TABLE, "192.168.1.8"), None, "it didn't answer");
        assert_eq!(find(TABLE, "192.168.1.9"), None, "two devices have this address");
        assert_eq!(find(TABLE, "192.168.1.70"), None);
    }
}
