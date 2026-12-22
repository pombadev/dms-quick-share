use std::collections::HashMap;
use std::time::{Duration, Instant};

use rqs_lib::hdl::bluetooth::ADDRESS_PREFIX;
use rqs_lib::{DeviceType, EndpointInfo};

use super::protocol::{DeviceKind, Event, Via};
use super::service::device_kind;

/// Bluetooth is often quicker to find a device that's also on the network.
const NETWORK_HEAD_START: Duration = Duration::from_secs(2);

struct Device {
    /// The same on the network and over Bluetooth
    endpoint_id: Option<String>,
    name: String,
    kind: DeviceKind,
    via: Via,
    found: Instant,
    is_shown: bool,
}

/// Lists each device once, preferring the network over Bluetooth.
#[derive(Default)]
pub struct Devices(HashMap<String, Device>);

impl Devices {
    pub fn apply(&mut self, info: EndpointInfo, now: Instant) -> Vec<Event> {
        if info.present != Some(true) {
            let was_shown = self.0.remove(&info.id).is_some_and(|it| it.is_shown);
            return if was_shown { vec![Event::DeviceGone { id: info.id }] } else { vec![] };
        }

        let via = if info.id.starts_with(ADDRESS_PREFIX) { Via::Bluetooth } else { Via::Network };
        let previous = self.0.get(&info.id);
        let mut device = Device {
            endpoint_id: info.endpoint_id,
            name: info.name.unwrap_or_else(|| info.id.clone()),
            kind: device_kind(&info.rtype.unwrap_or(DeviceType::Unknown)),
            via,
            found: previous.map_or(now, |it| it.found),
            is_shown: previous.is_some_and(|it| it.is_shown),
        };
        let mut events = vec![];
        if via == Via::Network {
            for (id, other) in &mut self.0 {
                if other.is_shown && other.via == Via::Bluetooth && is_same(&device, other) {
                    other.is_shown = false;
                    events.push(Event::DeviceGone { id: id.clone() });
                }
            }
            device.is_shown = true;
        }
        if device.is_shown {
            events.push(device_event(&info.id, &device));
        }
        self.0.insert(info.id, device);
        events
    }

    pub fn show_bluetooth_only(&mut self, now: Instant) -> Vec<Event> {
        let ready: Vec<String> = self
            .0
            .iter()
            .filter(|(_, it)| !it.is_shown && now.duration_since(it.found) >= NETWORK_HEAD_START)
            .filter(|(_, it)| {
                !self.0.values().any(|other| other.via == Via::Network && is_same(it, other))
            })
            .map(|(id, _)| id.clone())
            .collect();
        ready
            .into_iter()
            .filter_map(|id| {
                let device = self.0.get_mut(&id)?;
                device.is_shown = true;
                Some(device_event(&id, device))
            })
            .collect()
    }
}

fn is_same(a: &Device, b: &Device) -> bool {
    a.endpoint_id.is_some() && a.endpoint_id == b.endpoint_id
}

fn device_event(id: &str, device: &Device) -> Event {
    Event::Device {
        id: id.into(),
        name: device.name.clone(),
        kind: device.kind,
        via: device.via,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(id: &str, endpoint_id: &str) -> EndpointInfo {
        EndpointInfo {
            id: id.into(),
            endpoint_id: Some(endpoint_id.into()),
            name: Some("Tablet".into()),
            present: Some(true),
            ..Default::default()
        }
    }

    fn gone(id: &str) -> EndpointInfo {
        EndpointInfo { id: id.into(), ..Default::default() }
    }

    fn summary(events: Vec<Event>) -> Vec<String> {
        events
            .into_iter()
            .map(|event| match event {
                Event::Device { id, .. } => format!("+{id}"),
                Event::DeviceGone { id } => format!("-{id}"),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_device_on_both_is_listed_once_through_the_network() {
        let (mut devices, start) = (Devices::default(), Instant::now());
        assert!(devices.apply(found("bt:1", "AAAA"), start).is_empty());
        assert_eq!(summary(devices.apply(found("10.0.0.2:1", "AAAA"), start)), ["+10.0.0.2:1"]);
        let later = start + NETWORK_HEAD_START;
        assert!(devices.show_bluetooth_only(later).is_empty());

        assert_eq!(summary(devices.apply(gone("10.0.0.2:1"), later)), ["-10.0.0.2:1"]);
        assert_eq!(summary(devices.show_bluetooth_only(later)), ["+bt:1"]);
        let back = devices.apply(found("10.0.0.2:1", "AAAA"), later);
        assert_eq!(summary(back), ["-bt:1", "+10.0.0.2:1"]);
    }

    #[test]
    fn a_device_without_the_network_shows_up_after_a_moment() {
        let (mut devices, start) = (Devices::default(), Instant::now());
        devices.apply(found("bt:1", "AAAA"), start);
        devices.apply(found("10.0.0.2:1", "BBBB"), start);
        assert!(devices.show_bluetooth_only(start).is_empty());
        let later = start + NETWORK_HEAD_START;
        assert_eq!(summary(devices.show_bluetooth_only(later)), ["+bt:1"]);
        assert!(devices.show_bluetooth_only(later).is_empty());
        assert_eq!(summary(devices.apply(gone("bt:1"), later)), ["-bt:1"]);
    }
}
