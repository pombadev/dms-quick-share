use crate::api::{BorrowedWifi, Device, Message, MessageKind, State};
use crate::engine::protocol::{Direction, Event, Phase, Transfer, WifiState};

const MAX_FINISHED: usize = 8;

/// What a change calls for besides showing the new state
#[derive(Debug, PartialEq)]
pub enum Effect {
    Ask(Transfer),
    /// The request no longer needs an answer
    Answered(String),
    Received(Transfer),
    Ended(Transfer),
    Say(Message),
}

fn say(kind: MessageKind, device: &str, text: String) -> Effect {
    Effect::Say(Message { kind, device: device.into(), text })
}

impl State {
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Ready { name, port } => {
                self.ready = true;
                self.problem.clear();
                self.name = name;
                self.port = port;
            }
            Event::Device { id, name, kind, via } => {
                self.devices.retain(|it| it.id != id);
                self.devices.push(Device { id, name, kind, via });
            }
            Event::DeviceGone { id } => self.devices.retain(|it| it.id != id),
            Event::Transfer(transfer) => return self.apply_transfer(transfer),
            Event::Wifi { state, device } => return self.apply_wifi(state, device),
            Event::Error { message } => return vec![say(MessageKind::Error, "", message)],
            Event::Fatal { message } => self.problem = message,
        }
        vec![]
    }

    fn apply_transfer(&mut self, transfer: Transfer) -> Vec<Effect> {
        let previous = match self.transfers.iter_mut().find(|it| it.id == transfer.id) {
            Some(known) => Some(std::mem::replace(known, transfer.clone()).phase),
            None => {
                self.transfers.insert(0, transfer.clone());
                None
            }
        };
        let mut effects = if previous == Some(transfer.phase) { vec![] } else { effects_of(&transfer) };
        if transfer.phase.is_final() {
            effects.push(Effect::Ended(transfer.clone()));
        }
        if transfer.direction == Direction::In && transfer.phase == Phase::Rejected {
            self.transfers.retain(|it| it.id != transfer.id);
        }
        self.trim_finished();
        self.summarize();
        effects
    }

    fn trim_finished(&mut self) {
        let mut finished = 0;
        self.transfers.retain(|it| {
            finished += usize::from(it.phase.is_final());
            !it.phase.is_final() || finished <= MAX_FINISHED
        });
    }

    fn summarize(&mut self) {
        let is_request = |it: &&Transfer| it.direction == Direction::In && it.phase == Phase::Waiting;
        let open: Vec<_> = self.transfers.iter().filter(|it| !it.phase.is_final()).collect();
        self.waiting = open.iter().copied().filter(is_request).count();
        self.active = open.len() - self.waiting;
        let (done, total) = open
            .iter()
            .filter(|it| !is_request(it))
            .fold((0, 0), |(done, total), it| (done + it.done, total + it.total));
        self.progress = if total > 0 { done as f64 / total as f64 } else { 0.0 };
    }

    fn apply_wifi(&mut self, state: WifiState, device: String) -> Vec<Effect> {
        let effect = match state {
            WifiState::Away => Some(say(
                MessageKind::WifiAway,
                &device,
                format!("Your Wi-Fi is paused while files go to {device}"),
            )),
            WifiState::Returning => None,
            WifiState::Back => {
                Some(say(MessageKind::WifiBack, &device, "Back on your usual Wi-Fi".into()))
            }
            WifiState::Stuck => Some(say(
                MessageKind::WifiStuck,
                &device,
                "Couldn't get back on your Wi-Fi. Pick it again in the network settings.".into(),
            )),
        };
        let is_borrowed = matches!(state, WifiState::Away | WifiState::Returning);
        self.wifi = is_borrowed.then_some(BorrowedWifi { state, device });
        effect.into_iter().collect()
    }

    pub fn is_busy(&self) -> bool {
        self.waiting + self.active > 0
    }

    pub fn remove_finished(&mut self, id: Option<&str>) {
        self.transfers
            .retain(|it| !it.phase.is_final() || id.is_some_and(|wanted| it.id != wanted));
    }

    /// Nothing survives the engine, so open transfers have failed.
    pub fn engine_stopped(&mut self) -> Vec<Effect> {
        self.ready = false;
        self.wifi = None;
        self.devices.clear();
        let mut effects = vec![];
        for transfer in self.transfers.iter_mut().filter(|it| !it.phase.is_final()) {
            transfer.phase = Phase::Failed;
            effects.push(Effect::Answered(transfer.id.clone()));
            effects.push(Effect::Ended(transfer.clone()));
        }
        self.trim_finished();
        self.summarize();
        effects
    }
}

fn effects_of(transfer: &Transfer) -> Vec<Effect> {
    let device = &transfer.device;
    if transfer.direction == Direction::In {
        let answered = Effect::Answered(transfer.id.clone());
        return match transfer.phase {
            Phase::Waiting => vec![Effect::Ask(transfer.clone())],
            Phase::Finished => vec![answered, Effect::Received(transfer.clone())],
            Phase::Failed => {
                let text = format!("Transfer from {device} didn't finish");
                vec![answered, say(MessageKind::ReceiveFailed, device, text)]
            }
            _ => vec![answered],
        };
    }
    match transfer.phase {
        Phase::Finished => vec![say(MessageKind::Sent, device, format!("Sent to {device}"))],
        Phase::Rejected => vec![say(MessageKind::Declined, device, format!("{device} declined"))],
        Phase::Failed => {
            vec![say(MessageKind::SendFailed, device, format!("Couldn't send to {device}"))]
        }
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::protocol::{Content, DeviceKind, Route};

    fn transfer(id: &str, direction: Direction, phase: Phase, done: u64) -> Transfer {
        Transfer {
            id: id.into(),
            direction,
            phase,
            route: Route::Network,
            device: "Tablet".into(),
            device_kind: DeviceKind::Tablet,
            pin: "1234".into(),
            content: Content::Files,
            files: vec!["a.jpg".into()],
            text: String::new(),
            ssid: String::new(),
            total: 100,
            done,
            speed: 0,
            hardware: String::new(),
        }
    }

    fn step(state: &mut State, id: &str, direction: Direction, phase: Phase, done: u64) -> Vec<Effect> {
        state.apply(Event::Transfer(transfer(id, direction, phase, done)))
    }

    #[test]
    fn a_request_is_asked_once_and_settled_once() {
        let mut state = State::default();
        let ask = step(&mut state, "1", Direction::In, Phase::Waiting, 0);
        assert!(matches!(ask[..], [Effect::Ask(_)]));
        assert_eq!((state.waiting, state.active), (1, 0));
        assert!(step(&mut state, "1", Direction::In, Phase::Waiting, 0).is_empty());

        assert_eq!(step(&mut state, "1", Direction::In, Phase::Active, 50), [Effect::Answered("1".into())]);
        assert_eq!((state.waiting, state.active, state.progress), (0, 1, 0.5));
        assert!(step(&mut state, "1", Direction::In, Phase::Active, 60).is_empty());

        let end = step(&mut state, "1", Direction::In, Phase::Finished, 100);
        assert!(matches!(end[..], [Effect::Answered(_), Effect::Received(_), Effect::Ended(_)]));
        assert!(!state.is_busy());
        assert_eq!(state.transfers.len(), 1);
    }

    #[test]
    fn declined_requests_leave_the_list() {
        let mut state = State::default();
        step(&mut state, "1", Direction::In, Phase::Waiting, 0);
        step(&mut state, "1", Direction::In, Phase::Rejected, 0);
        assert!(state.transfers.is_empty());
        step(&mut state, "2", Direction::Out, Phase::Rejected, 0);
        assert_eq!(state.transfers.len(), 1);
    }

    #[test]
    fn old_finished_transfers_are_dropped_but_open_ones_stay() {
        let mut state = State::default();
        step(&mut state, "open", Direction::Out, Phase::Active, 1);
        for i in 0..12 {
            step(&mut state, &i.to_string(), Direction::Out, Phase::Finished, 100);
        }
        assert_eq!(state.transfers.len(), MAX_FINISHED + 1);
        assert_eq!(state.transfers[0].id, "11");
        assert_eq!(state.transfers.last().unwrap().id, "open");

        state.remove_finished(Some("11"));
        assert_eq!(state.transfers[0].id, "10");
        state.remove_finished(None);
        assert_eq!(state.transfers.len(), 1);
    }

    #[test]
    fn an_engine_crash_fails_open_transfers() {
        let mut state = State { ready: true, ..Default::default() };
        step(&mut state, "1", Direction::In, Phase::Waiting, 0);
        assert!(matches!(&state.engine_stopped()[..], [Effect::Answered(_), Effect::Ended(it)] if it.phase == Phase::Failed));
        assert!(!state.ready && !state.is_busy());
        assert_eq!(state.transfers[0].phase, Phase::Failed);
    }
}
