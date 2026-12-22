//! Limits sharing to the network connections the user chose. Empty means all of them.

use std::net::IpAddr;
use std::sync::RwLock;

use get_if_addrs::get_if_addrs;
use mdns_sd::{IfKind, ServiceDaemon};

static CHOSEN: RwLock<Vec<String>> = RwLock::new(vec![]);

pub fn choose(names: Vec<String>) {
    *CHOSEN.write().unwrap() = names;
}

/// Whether a connection that arrived at this address of ours may be used. Looked up every time, since
/// addresses change.
pub(crate) fn may_use(own_address: IpAddr) -> bool {
    let chosen = CHOSEN.read().unwrap();
    chosen.is_empty()
        || get_if_addrs().is_ok_and(|all| {
            all.iter()
                .any(|it| it.ip() == own_address && chosen.contains(&it.name))
        })
}

pub(crate) fn limit(daemon: &ServiceDaemon) -> Result<(), anyhow::Error> {
    let chosen = CHOSEN.read().unwrap();
    if chosen.is_empty() {
        return Ok(());
    }
    daemon.disable_interface(IfKind::All)?;
    for name in chosen.iter() {
        daemon.enable_interface(IfKind::Name(name.clone()))?;
    }
    Ok(())
}
