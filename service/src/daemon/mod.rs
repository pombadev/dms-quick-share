//! The background service: keeps the state, runs the engine, asks the user and answers on D-Bus.

mod bus;
mod engine_process;
mod history;
pub mod notifications;
mod settings;
mod state;

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use futures_util::StreamExt;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until, timeout};
use zbus::fdo::DBusProxy;

use crate::api::{Request, State, TrustedDevice};
use crate::engine::protocol::{Command, Direction, Event, Phase};
use crate::engine::service::readable_files;
use bus::{Answer, Bus};
use engine_process::Engine;
use history::History;
use notifications::{Notifier, Topic};
use state::Effect;

pub use engine_process::ENGINE_ARGUMENT;

const RECEIVE_TIME: Duration = Duration::from_secs(600);
/// Settings pages often save one keystroke at a time
const SETTLE_TIME: Duration = Duration::from_millis(500);
const MAX_CRASHES: u32 = 5;
/// An engine that ran for this long is considered healthy again
const HEALTHY_TIME: Duration = Duration::from_secs(60);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

pub enum Input {
    Engine(Event),
    EngineExited(String),
    Request { sender: String, request: Request, reply: oneshot::Sender<Answer> },
    ClientGone(String),
    NotificationShown(Option<(u32, Topic)>),
    NotificationAction(u32, String),
    NotificationClosed(u32),
}

#[derive(Default)]
struct Client {
    is_discovering: bool,
    shows_messages: bool,
}

struct Daemon {
    state: State,
    bus: Bus,
    history: History,
    notifier: Notifier,
    inputs: mpsc::UnboundedSender<Input>,
    clients: HashMap<String, Client>,
    engine: Option<Engine>,
    engine_started: Instant,
    /// When to start the engine, or to restart it with other settings
    engine_due: Option<Instant>,
    crashes: u32,
    receive_end: Option<Instant>,
    is_discovering: bool,
    last_id: u64,
}

pub async fn run() -> anyhow::Result<()> {
    let (inputs, mut queue) = mpsc::unbounded_channel();
    let state = State { settings: settings::load(), ..Default::default() };
    let first_state = serde_json::to_string(&state)?;
    let bus = Bus::connect(first_state, inputs.clone()).await.context("Couldn't reach the session bus")?;
    let notifier = Notifier::new(&bus.connection, inputs.clone()).await?;
    watch_clients(&bus, inputs.clone()).await?;
    bus.claim_name().await.context("Couldn't start; is it already running?")?;

    let connection = bus.connection.clone();
    let mut daemon = Daemon {
        state,
        history: History::load(),
        bus,
        notifier,
        inputs,
        clients: HashMap::new(),
        engine: None,
        engine_started: Instant::now(),
        engine_due: Some(Instant::now()),
        crashes: 0,
        receive_end: None,
        is_discovering: false,
        last_id: unix_time(),
    };
    let mut terminate = signal(SignalKind::terminate())?;
    loop {
        daemon.settle().await;
        let next = [daemon.engine_due, daemon.receive_end].into_iter().flatten().min();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = terminate.recv() => break,
            // The desktop session has ended
            () = connection.closed() => break,
            Some(input) = queue.recv() => daemon.handle(input).await,
            _ = sleep_until(next.unwrap_or_else(Instant::now)), if next.is_some() => {}
        }
    }
    daemon.shut_down(&mut queue).await;
    Ok(())
}

async fn watch_clients(bus: &Bus, inputs: mpsc::UnboundedSender<Input>) -> zbus::Result<()> {
    let proxy = DBusProxy::new(&bus.connection).await?;
    let mut changes = proxy.receive_name_owner_changed().await?;
    tokio::spawn(async move {
        while let Some(change) = changes.next().await {
            let Ok(args) = change.args() else { continue };
            if args.new_owner().is_none() && inputs.send(Input::ClientGone(args.name().to_string())).is_err() {
                return;
            }
        }
    });
    Ok(())
}

impl Daemon {
    async fn handle(&mut self, input: Input) {
        match input {
            // Found just before the search was stopped
            Input::Engine(Event::Device { .. }) if !self.is_discovering => {}
            Input::Engine(event) => {
                let is_ready = matches!(event, Event::Ready { .. });
                let effects = self.state.apply(event);
                self.act_on(effects).await;
                if is_ready {
                    // Either may have changed while the engine was starting
                    self.tell_engine(Command::SetVisible { value: self.state.visible }).await;
                    self.tell_engine(Command::Discover { value: self.is_discovering }).await;
                }
            }
            Input::EngineExited(status) => self.engine_exited(status).await,
            Input::Request { sender, request, reply } => {
                let answer = self.answer(sender, request).await.map_err(|e| format!("{e:#}"));
                let _ = reply.send(answer);
            }
            Input::ClientGone(name) => drop(self.clients.remove(&name)),
            Input::NotificationShown(note) => {
                let request = match &note {
                    Some((_, Topic::Request(transfer))) => Some(transfer.clone()),
                    _ => None,
                };
                if let Some((id, action)) = self.notifier.shown(note) {
                    self.press(id, &action).await;
                }
                if let Some(transfer) = request
                    && !self.is_waiting(&transfer)
                {
                    self.notifier.answered(&transfer);
                }
            }
            Input::NotificationAction(id, action) => self.press(id, &action).await,
            Input::NotificationClosed(id) => self.notifier.closed(id),
        }
    }

    async fn press(&mut self, id: u32, action: &str) {
        if let Some(request) = self.notifier.act(id, action)
            && let Err(e) = self.answer(String::new(), request).await
        {
            log::warn!("{e:#}");
        }
    }

    fn is_waiting(&self, id: &str) -> bool {
        self.state.transfers.iter().any(|it| it.id == id && it.phase == Phase::Waiting)
    }

    async fn answer(&mut self, sender: String, request: Request) -> anyhow::Result<String> {
        match request {
            Request::SendFiles { device, files } => {
                let files = readable_files(files)?;
                return self.send(device, |id, device, name| Command::SendFiles { id, device, name, files }).await;
            }
            Request::SendText { device, text } => {
                anyhow::ensure!(!text.trim().is_empty(), "There is no text to send");
                return self.send(device, |id, device, name| Command::SendText { id, device, name, text }).await;
            }
            Request::Accept { id } => {
                self.expect_open(&id)?;
                self.tell_engine(Command::Accept { id }).await;
            }
            Request::AlwaysAccept { id } => {
                self.expect_open(&id)?;
                self.trust_sender_of(&id)?;
                self.tell_engine(Command::Accept { id }).await;
            }
            Request::Reject { id } => {
                self.expect_open(&id)?;
                self.tell_engine(Command::Reject { id }).await;
            }
            Request::Cancel { id } => {
                self.expect_open(&id)?;
                self.tell_engine(Command::Cancel { id }).await;
            }
            Request::Remove { id } => self.state.remove_finished(Some(&id)),
            Request::ClearFinished => self.state.remove_finished(None),
            Request::SetReceiving { value } => self.set_receiving(value),
            Request::SetDiscovering { value } => {
                self.clients.entry(sender).or_default().is_discovering = value;
            }
            Request::ShowsMessages { value } => {
                self.clients.entry(sender).or_default().shows_messages = value;
            }
            Request::ChangeSettings { settings } => {
                let settings = self.state.settings.changed_by(settings)?;
                settings::save(&settings)?;
                if settings.visible != self.state.settings.visible {
                    self.set_receiving(false);
                }
                self.state.settings = settings;
                if !self.state.settings.history && !self.history.entries.is_empty() {
                    self.forget_history(None);
                }
                if self.engine.is_none() {
                    self.start_afresh(Instant::now() + SETTLE_TIME);
                }
            }
            Request::History => return Ok(serde_json::to_string(&self.history.entries)?),
            Request::RemoveFromHistory { id } => self.forget_history(Some(id)),
            Request::ClearHistory => self.forget_history(None),
            Request::Retry => self.start_afresh(Instant::now()),
        }
        Ok(String::new())
    }

    fn forget_history(&mut self, id: Option<u64>) {
        self.history.forget(id);
        self.state.history_revision += 1;
    }

    fn trust_sender_of(&mut self, id: &str) -> anyhow::Result<()> {
        let transfer = self.state.transfers.iter().find(|it| it.id == id).context("There's no such request")?;
        anyhow::ensure!(
            transfer.direction == Direction::In && !transfer.hardware.is_empty(),
            "This device can't be recognised for certain, so it can only be accepted once"
        );
        if self.state.settings.trusts(transfer) {
            return Ok(());
        }
        let mut settings = self.state.settings.clone();
        settings.trusted.push(TrustedDevice { name: transfer.device.clone(), hardware: transfer.hardware.clone() });
        settings::save(&settings)?;
        self.state.settings = settings;
        Ok(())
    }

    fn start_afresh(&mut self, when: Instant) {
        self.crashes = 0;
        self.state.problem.clear();
        self.engine_due = Some(when);
    }

    fn expect_open(&self, id: &str) -> anyhow::Result<()> {
        let is_open = self.state.transfers.iter().any(|it| it.id == id && !it.phase.is_final());
        anyhow::ensure!(is_open, "That transfer is already over");
        Ok(())
    }

    async fn send(
        &mut self,
        device: String,
        command: impl FnOnce(Option<String>, String, String) -> Command,
    ) -> anyhow::Result<String> {
        anyhow::ensure!(self.state.ready, "Sharing isn't running");
        let known = self.state.devices.iter().find(|it| it.id == device);
        let name = known.map_or_else(|| device.clone(), |it| it.name.clone());
        self.last_id += 1;
        let id = format!("out-{}", self.last_id);
        self.tell_engine(command(Some(id.clone()), device, name)).await;
        Ok(id)
    }

    fn set_receiving(&mut self, value: bool) {
        self.receive_end = value.then(|| Instant::now() + RECEIVE_TIME);
        self.state.receive_until = if value { unix_time() + RECEIVE_TIME.as_secs() } else { 0 };
    }

    async fn tell_engine(&mut self, command: Command) {
        if let Some(engine) = &mut self.engine {
            engine.send(&command).await;
        }
    }

    async fn act_on(&mut self, effects: Vec<Effect>) {
        let may_notify = self.state.settings.notifications;
        for effect in effects {
            match effect {
                Effect::Ask(transfer) if self.state.settings.trusts(&transfer) => {
                    self.tell_engine(Command::Accept { id: transfer.id }).await;
                }
                Effect::Ask(transfer) if may_notify => self.notifier.ask(&transfer),
                Effect::Received(transfer) if may_notify => self.notifier.received(&transfer),
                Effect::Ask(_) | Effect::Received(_) => {}
                Effect::Ended(transfer) => {
                    if self.state.settings.history {
                        self.history.add(&transfer, unix_time());
                        self.state.history_revision += 1;
                    }
                }
                Effect::Answered(id) => self.notifier.answered(&id),
                Effect::Say(message) => {
                    self.bus.say(&message).await;
                    if may_notify && !self.clients.values().any(|it| it.shows_messages) {
                        self.notifier.say(&message);
                    }
                }
            }
        }
    }

    async fn engine_exited(&mut self, status: String) {
        let was_stopping = self.engine.take().is_some_and(|it| it.is_stopping());
        let effects = self.state.engine_stopped();
        self.act_on(effects).await;
        if was_stopping {
            self.engine_due = Some(Instant::now());
            return;
        }
        // The engine said itself what's wrong, and that won't go away by trying again
        if !self.state.problem.is_empty() {
            return;
        }
        log::error!("the engine stopped: {status}");
        self.crashes = if self.engine_started.elapsed() > HEALTHY_TIME { 1 } else { self.crashes + 1 };
        if self.crashes > MAX_CRASHES {
            self.state.problem = format!("Sharing keeps stopping unexpectedly ({status})");
        } else {
            self.engine_due = Some(Instant::now() + Duration::from_secs(u64::from(self.crashes)));
        }
    }

    /// Brings everything in line after a change.
    async fn settle(&mut self) {
        if self.receive_end.is_some_and(|it| it <= Instant::now()) {
            self.set_receiving(false);
        }
        let visible = self.state.settings.visible || self.receive_end.is_some();
        if visible != self.state.visible {
            self.state.visible = visible;
            self.tell_engine(Command::SetVisible { value: visible }).await;
        }
        let discovering = self.clients.values().any(|it| it.is_discovering);
        if discovering != self.is_discovering {
            self.is_discovering = discovering;
            self.state.devices.clear();
            self.tell_engine(Command::Discover { value: discovering }).await;
        }
        self.settle_engine();
        let state = serde_json::to_string(&self.state).expect("the state is plain data");
        self.bus.publish(state).await;
    }

    fn settle_engine(&mut self) {
        let args = match self.state.settings.engine_args() {
            Ok(args) => args,
            Err(e) => {
                self.state.problem = format!("{e:#}");
                self.engine_due = None;
                return;
            }
        };
        let is_due = self.engine_due.is_some_and(|it| it <= Instant::now());
        match &mut self.engine {
            None if is_due => {
                self.engine_due = None;
                self.engine_started = Instant::now();
                match Engine::start(args, self.state.visible, self.inputs.clone()) {
                    Ok(engine) => self.engine = Some(engine),
                    Err(e) => self.state.problem = format!("{e:#}"),
                }
            }
            None => {}
            Some(engine) if engine.is_stopping() || engine.args == args => self.engine_due = None,
            // Restarting would cut off transfers, so it waits for them
            Some(_) if self.state.is_busy() => self.engine_due = None,
            Some(engine) if is_due => {
                self.engine_due = None;
                engine.stop();
            }
            Some(_) => {
                self.engine_due.get_or_insert(Instant::now() + SETTLE_TIME);
            }
        }
    }

    async fn shut_down(mut self, queue: &mut mpsc::UnboundedReceiver<Input>) {
        let effects = self.state.engine_stopped();
        self.act_on(effects).await;
        let Some(engine) = &mut self.engine else { return };
        engine.stop();
        let exited = async {
            while let Some(input) = queue.recv().await {
                if matches!(input, Input::EngineExited(_)) {
                    return;
                }
            }
        };
        let _ = timeout(STOP_TIMEOUT, exited).await;
    }
}

fn unix_time() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |it| it.as_secs())
}
