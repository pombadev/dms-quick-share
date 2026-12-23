//! Runs services on private buses, each with its own home folder and notification server.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;
use zbus::object_server::SignalEmitter;
use zbus::{Variant, connection, interface};

const WAIT: Duration = Duration::from_secs(15);
const QSHARE: &str = env!("CARGO_BIN_EXE_qshare");

/// Knows no services to start, so tests can't reach the real desktop.
const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
</busconfig>"#;

/// Notes down what it was asked to open or copy
const FAKE_TOOL: &str = "#!/bin/sh\n{ echo \"$(basename \"$0\") $*\"; [ \"$(basename \"$0\")\" = wl-copy ] && cat; } >> \"$HOME/tools.log\"\n";

#[derive(Debug)]
enum Note {
    Shown { id: u32, summary: String, body: String, actions: Vec<String> },
    Closed(u32),
}

struct FakeNotifications {
    notes: Sender<Note>,
    last_id: u32,
}

#[interface(name = "org.freedesktop.Notifications")]
impl FakeNotifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &mut self,
        _app_name: String,
        _replaces_id: u32,
        _icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        _hints: HashMap<String, Variant<'_>>,
        _timeout: i32,
    ) -> u32 {
        self.last_id += 1;
        let _ = self.notes.send(Note::Shown { id: self.last_id, summary, body, actions });
        self.last_id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.notes.send(Note::Closed(id));
    }

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn notification_closed(emitter: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;
}

struct Desk {
    bus: Child,
    address: String,
    home: TempDir,
    service: Child,
    notes: Receiver<Note>,
    notifications: zbus::Connection,
    runtime: tokio::runtime::Runtime,
}

impl Desk {
    fn new(name: &str) -> Self {
        Self::with_settings(json!({"name": name}))
    }

    fn with_settings(settings: Value) -> Self {
        let home = TempDir::new().unwrap();
        let mut all = json!({"visible": false, "bluetooth": false, "port": 0, "download_dir": home.path().join("in")});
        all.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
        for folder in ["in", "bin", ".config/qshare"] {
            fs::create_dir_all(home.path().join(folder)).unwrap();
        }
        fs::write(home.path().join(".config/qshare/settings.json"), all.to_string()).unwrap();
        fs::write(home.path().join("bus.conf"), BUS_CONFIG).unwrap();
        for tool in ["xdg-open", "wl-copy"] {
            let file = home.path().join("bin").join(tool);
            fs::write(&file, FAKE_TOOL).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let mut bus = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", home.path().join("bus.conf").display()))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
        let address = address.trim().to_owned();

        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let (sender, notes) = channel();
        let notifications = runtime
            .block_on(async {
                connection::Builder::address(address.as_str())
                    .serve_at("/org/freedesktop/Notifications", FakeNotifications { notes: sender, last_id: 0 })
                    .name("org.freedesktop.Notifications")
                    .build()
                    .await
            })
            .unwrap();
        let service = command(&address, &home).arg("daemon").spawn().unwrap();
        let desk = Self { bus, address, home, service, notes, notifications, runtime };
        desk.wait_until_running();
        desk
    }

    fn wait_until_running(&self) {
        let deadline = Instant::now() + WAIT;
        while !self.run(&["status"]).status.success() {
            assert!(Instant::now() < deadline, "the service didn't start");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        command(&self.address, &self.home).args(args).output().unwrap()
    }

    fn state(&self) -> Value {
        serde_json::from_slice(&self.run(&["status", "--format", "json"]).stdout).unwrap()
    }

    fn connect(&self) -> Client {
        Client::start(command(&self.address, &self.home).arg("connect"))
    }

    fn next_note(&self) -> Note {
        self.notes.recv_timeout(WAIT).expect("a notification")
    }

    fn press(&self, id: u32, action: &str) {
        self.runtime.block_on(async {
            let emitter = SignalEmitter::new(&self.notifications, "/org/freedesktop/Notifications").unwrap();
            FakeNotifications::action_invoked(&emitter, id, action).await.unwrap();
        });
    }

    /// What most desktops do: the notification goes away with the click
    fn press_and_close(&self, id: u32, action: &str) {
        self.runtime.block_on(async {
            let emitter = SignalEmitter::new(&self.notifications, "/org/freedesktop/Notifications").unwrap();
            FakeNotifications::action_invoked(&emitter, id, action).await.unwrap();
            FakeNotifications::notification_closed(&emitter, id, 2).await.unwrap();
        });
    }

    fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let file = self.home.path().join(name);
        fs::write(&file, content).unwrap();
        file
    }

    fn wait_for_tool(&self, wanted: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            let log = fs::read_to_string(self.home.path().join("tools.log")).unwrap_or_default();
            if log.contains(wanted) {
                return;
            }
            assert!(Instant::now() < deadline, "no {wanted:?} in {log:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn engine_pid(&self) -> Option<String> {
        let output = Command::new("pgrep").args(["-P", &self.service.id().to_string()]).output().unwrap();
        String::from_utf8(output.stdout).unwrap().lines().next().map(str::to_owned)
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(self.service.id().to_string()).status();
        let _ = self.service.wait();
        let _ = self.bus.kill();
        let _ = self.bus.wait();
    }
}

fn command(address: &str, home: &TempDir) -> Command {
    let mut command = Command::new(QSHARE);
    command
        .env("QSHARE_OPEN_WHILE_HIDDEN", "1")
        .env("QSHARE_NEIGHBOURS", home.path().join("neighbours"))
        .env("DBUS_SESSION_BUS_ADDRESS", address)
        .env("HOME", home.path())
        .env("PATH", format!("{}:/usr/bin:/bin", home.path().join("bin").display()))
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME");
    command
}

struct Client {
    child: Child,
    stdin: ChildStdin,
    events: Receiver<Value>,
}

impl Client {
    fn start(command: &mut Command) -> Self {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, events) = channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let _ = sender.send(serde_json::from_str(&line).expect("every line is JSON"));
            }
        });
        Self { stdin: child.stdin.take().unwrap(), child, events }
    }

    fn ask(&mut self, request: Value) {
        writeln!(self.stdin, "{request}").unwrap();
    }

    fn wait(&self, matches: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + WAIT;
        let mut seen = vec![];
        loop {
            match self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(event) if matches(&event) => return event,
                Ok(event) => seen.push(event),
                Err(e) => panic!("{e}; saw {seen:#?}"),
            }
        }
    }

    fn wait_ready(&self) -> Value {
        self.wait(|it| it["event"] == "state" && it["ready"] == true)
    }

    fn wait_phase(&self, phase: &str) -> Value {
        self.wait(|it| it["transfers"][0]["phase"] == phase)["transfers"][0].clone()
    }

    fn wait_message(&self, kind: &str) -> Value {
        self.wait(|it| it["event"] == "message" && it["kind"] == kind)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn address_of(client: &Client) -> String {
    format!("127.0.0.1:{}", client.wait_ready()["port"])
}

#[test]
fn files_can_be_accepted_from_the_notification_without_any_front_end() {
    let (alice, bob) = (Desk::new("Alice"), Desk::new("Bob"));
    let device = address_of(&bob.connect());
    let file = alice.file("photo.jpg", &[7; 100_000]);
    let mut client = alice.connect();
    client.wait_ready();
    client.ask(json!({"cmd": "send_files", "device": device, "files": [file]}));
    let Note::Shown { id, summary, body, actions } = bob.next_note() else { panic!("closed first") };
    assert_eq!(summary, "Alice wants to share");
    let pin = client.wait_phase("waiting")["pin"].as_str().unwrap().to_owned();
    assert_eq!(body, format!("photo.jpg · 100 KB\nPIN {pin}"));
    assert_eq!(actions, ["accept", "Accept", "decline", "Decline"]);
    assert_eq!(bob.state()["waiting"], 1);

    bob.press(id, "accept");
    client.wait_message("sent");
    let mut received = None;
    let mut was_closed = false;
    while received.is_none() || !was_closed {
        match bob.next_note() {
            Note::Closed(closed) => was_closed |= closed == id,
            Note::Shown { id, summary, .. } => {
                assert_eq!(summary, "Received from Alice");
                received = Some(id);
            }
        }
    }
    assert_eq!(fs::read(bob.home.path().join("in/photo.jpg")).unwrap(), [7; 100_000]);
    bob.press(received.unwrap(), "folder");
    bob.wait_for_tool(&format!("xdg-open {}", bob.home.path().join("in").display()));
    assert!(matches!(alice.next_note(), Note::Shown { summary, .. } if summary.starts_with("Sent to")));
}

#[test]
fn text_is_copied_and_requests_are_answered_from_the_command_line() {
    let (alice, bob) = (Desk::new("Alice"), Desk::new("Bob"));
    let device = address_of(&bob.connect());
    let mut client = alice.connect();
    client.wait_ready();
    client.ask(json!({"cmd": "shows_messages", "value": true}));

    client.ask(json!({"cmd": "send_text", "device": device, "text": "<b>hi</b> & bye"}));
    bob.next_note();
    assert!(bob.run(&["accept"]).status.success());
    let id = loop {
        match bob.next_note() {
            Note::Shown { id, body, .. } => {
                assert_eq!(body, "&lt;b&gt;hi&lt;/b&gt; &amp; bye");
                break id;
            }
            Note::Closed(_) => {}
        }
    };
    bob.press(id, "copy");
    bob.wait_for_tool("<b>hi</b> & bye");

    client.ask(json!({"cmd": "send_text", "device": device, "text": "again"}));
    while !matches!(bob.next_note(), Note::Shown { .. }) {}
    assert!(bob.run(&["decline"]).status.success());
    client.wait_message("declined");
    assert!(!bob.run(&["accept"]).status.success(), "there's nothing left to accept");
    assert!(alice.notes.try_recv().is_err(), "the front end shows messages itself");
}

#[test]
fn settings_are_checked_kept_and_put_to_use() {
    let desk = Desk::new("Alice");
    let mut client = desk.connect();
    client.wait_ready();
    client.ask(json!({"cmd": "change_settings", "settings": {"name": "Desk"}}));
    client.wait(|it| it["ready"] == true && it["name"] == "Desk");
    for bad in [json!({"port": -1}), json!({"nope": 1}), json!({"download_dir": "here"})] {
        client.ask(json!({"cmd": "change_settings", "settings": bad}));
        client.wait(|it| it["event"] == "error");
    }
    client.ask(json!({"cmd": "nope"}));
    client.wait(|it| it["event"] == "error");

    assert!(desk.run(&["settings", "notifications", "off"]).status.success());
    assert!(desk.run(&["settings", "name", "1234x"]).status.success());
    let saved = fs::read_to_string(desk.home.path().join(".config/qshare/settings.json")).unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!((&saved["name"], &saved["notifications"], &saved["port"]), (&json!("1234x"), &json!(false), &json!(0)));
}

#[test]
fn receive_mode_makes_a_hidden_computer_visible() {
    let desk = Desk::new("Alice");
    assert_eq!(desk.state()["visible"], false);
    desk.run(&["receive"]);
    let state = desk.state();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let left = state["receive_until"].as_u64().unwrap() - now;
    assert!(state["visible"] == true && (590..=600).contains(&left), "{left}");
    desk.run(&["receive", "toggle"]);
    let state = desk.state();
    assert_eq!((&state["visible"], &state["receive_until"]), (&json!(false), &json!(0)));

    desk.run(&["receive"]);
    desk.run(&["visible", "on"]);
    desk.run(&["visible", "off"]);
    let state = desk.state();
    assert_eq!((&state["visible"], &state["receive_until"]), (&json!(false), &json!(0)), "off means off");
}

#[test]
fn a_crashed_engine_is_replaced_and_its_transfers_fail() {
    let (alice, bob) = (Desk::new("Alice"), Desk::new("Bob"));
    let device = address_of(&bob.connect());
    let mut client = alice.connect();
    client.wait_ready();
    client.ask(json!({"cmd": "send_text", "device": device, "text": "hello"}));
    client.wait_phase("waiting");
    Command::new("kill").args(["-KILL", &alice.engine_pid().unwrap()]).status().unwrap();
    client.wait(|it| it["ready"] == false && it["transfers"][0]["phase"] == "failed");
    client.wait_ready();

    let request = bob.next_note();
    assert!(matches!(request, Note::Shown { .. }));
    client.ask(json!({"cmd": "send_text", "device": device, "text": "hello again"}));
    client.wait_phase("waiting");
}

#[test]
fn settings_wait_for_transfers_to_end() {
    let (alice, bob) = (Desk::new("Alice"), Desk::new("Bob"));
    let device = address_of(&bob.connect());
    let mut client = alice.connect();
    client.wait_ready();
    client.ask(json!({"cmd": "send_text", "device": device, "text": "hello"}));
    client.wait_phase("waiting");
    alice.run(&["settings", "name", "Later"]);
    std::thread::sleep(Duration::from_millis(1200));
    let state = alice.state();
    assert_eq!((&state["name"], &state["active"]), (&json!("Alice"), &json!(1)));
    bob.run(&["decline"]);
    client.wait(|it| it["ready"] == true && it["name"] == "Later");
}

#[test]
fn a_taken_port_is_reported_and_can_be_retried() {
    let blocker = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = blocker.local_addr().unwrap().port();
    let desk = Desk::with_settings(json!({"port": port}));
    let client = desk.connect();
    client.wait(|it| it["problem"].as_str().is_some_and(|it| it.contains("listen on port")));
    drop(blocker);
    assert!(desk.run(&["retry"]).status.success());
    assert_eq!(client.wait_ready()["port"], port);
}

#[test]
fn it_runs_once_and_takes_the_engine_along() {
    let mut desk = Desk::new("Alice");
    let client = desk.connect();
    client.wait_ready();
    let second = desk.run(&["daemon"]);
    assert!(!second.status.success());
    let engine = desk.engine_pid().unwrap();
    Command::new("kill").arg(desk.service.id().to_string()).status().unwrap();
    assert!(desk.service.wait().unwrap().success());
    client.wait(|it| it["event"] == "stopped");
    assert!(!PathBuf::from(format!("/proc/{engine}")).exists());
}

#[test]
fn front_ends_carry_on_after_the_service_restarts() {
    let (mut alice, bob) = (Desk::new("Alice"), Desk::new("Bob"));
    let mut client = alice.connect();
    client.wait_ready();
    client.ask(json!({"cmd": "shows_messages", "value": true}));
    client.ask(json!({"cmd": "set_receiving", "value": false}));
    Command::new("kill").args(["-KILL", &alice.service.id().to_string()]).status().unwrap();
    alice.service.wait().unwrap();
    client.wait(|it| it["event"] == "stopped");
    alice.service = command(&alice.address, &alice.home).arg("daemon").spawn().unwrap();
    alice.wait_until_running();
    client.wait_ready();

    let device = address_of(&bob.connect());
    client.ask(json!({"cmd": "send_text", "device": device, "text": "hello"}));
    client.wait_phase("waiting");
    bob.next_note();
    assert!(bob.run(&["decline"]).status.success());
    client.wait_message("declined");
    std::thread::sleep(Duration::from_millis(300));
    assert!(alice.notes.try_recv().is_err(), "it still shows messages itself");
}

#[test]
fn everything_ends_with_the_session() {
    let mut desk = Desk::new("Alice");
    let mut client = desk.connect();
    client.wait_ready();
    desk.bus.kill().unwrap();
    desk.bus.wait().unwrap();
    let deadline = Instant::now() + WAIT;
    while desk.service.try_wait().unwrap().is_none() || client.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "still running");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_press_counts_even_though_it_closes_the_notification() {
    let (alice, bob) = (Desk::new("Alice"), Desk::new("Bob"));
    let device = address_of(&bob.connect());
    let mut client = alice.connect();
    client.wait_ready();
    for _ in 0..12 {
        client.ask(json!({"cmd": "send_text", "device": device, "text": "hello"}));
        let id = loop {
            if let Note::Shown { id, .. } = bob.next_note() {
                break id;
            }
        };
        std::thread::sleep(Duration::from_millis(100));
        bob.press_and_close(id, "decline");
        client.wait_message("declined");
    }
}

impl Desk {
    /// Loopback has no network cards, so tests say which one 127.0.0.1 belongs to.
    fn sees_card(&self, card: &str) {
        let table = format!("IP HW Flags HW-address Mask Device\n127.0.0.1 0x1 0x2 {card} * wlan0\n");
        fs::write(self.home.path().join("neighbours"), table).unwrap();
    }

    fn request_id(&self) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            let state = self.state();
            if let Some(it) = state["transfers"].as_array().unwrap().iter().find(|it| it["phase"] == "waiting") {
                return it["id"].as_str().unwrap().into();
            }
            assert!(Instant::now() < deadline, "no request in {state}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

#[test]
fn only_the_very_same_device_is_accepted_without_asking() {
    let (alice, bob) = (Desk::new("Alice"), Desk::new("Bob"));
    let device = address_of(&bob.connect());
    let mut client = alice.connect();
    client.wait_ready();
    let mut send = |text: &str| client.ask(json!({"cmd": "send_text", "device": device, "text": text}));

    send("one");
    let id = bob.request_id();
    assert!(!bob.run(&["accept", "--always", &id]).status.success(), "nothing to recognise it by");
    assert_eq!(bob.state()["settings"]["trusted"], json!([]));
    assert!(bob.run(&["decline", &id]).status.success());

    bob.sees_card("aa:aa:aa:aa:aa:01");
    send("two");
    let id = bob.request_id();
    assert!(bob.run(&["accept", "--always", &id]).status.success());
    let received = |text: &str| {
        let deadline = Instant::now() + WAIT;
        while !bob.state()["transfers"].as_array().unwrap().iter().any(|it| it["phase"] == "finished" && it["text"] == text) {
            assert!(Instant::now() < deadline, "{text} didn't arrive");
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    received("two");
    send("three");
    received("three");

    bob.sees_card("aa:aa:aa:aa:aa:02");
    send("from someone with the same name");
    let id = bob.request_id();
    assert!(bob.run(&["decline", &id]).status.success());

    bob.sees_card("aa:aa:aa:aa:aa:01");
    alice.run(&["settings", "name", "Mallory"]);
    client.wait(|it| it["ready"] == true && it["name"] == "Mallory");
    client.ask(json!({"cmd": "send_text", "device": device, "text": "under another name"}));
    bob.request_id();
}

#[test]
fn history_is_private_and_can_be_forgotten() {
    let (alice, bob) = (Desk::new("Alice"), Desk::new("Bob"));
    let device = address_of(&bob.connect());
    let mut client = alice.connect();
    client.wait_ready();
    for (text, answer, end) in [("yes", "accept", "sent"), ("no", "decline", "declined")] {
        client.ask(json!({"cmd": "send_text", "device": device, "text": text}));
        assert!(bob.run(&[answer, &bob.request_id()]).status.success());
        client.wait_message(end);
    }
    let history = |desk: &Desk| -> Value { serde_json::from_slice(&desk.run(&["history", "--json"]).stdout).unwrap() };
    let sent = history(&alice);
    let phases: Vec<_> = sent.as_array().unwrap().iter().map(|it| (&it["text"], &it["phase"])).collect();
    assert_eq!(phases, [(&json!("no"), &json!("rejected")), (&json!("yes"), &json!("finished"))]);

    let file = alice.home.path().join(".local/share/qshare/history.json");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

    client.ask(json!({"cmd": "remove_from_history", "id": sent[0]["id"]}));
    client.ask(json!({"cmd": "history"}));
    let left = client.wait(|it| it["event"] == "history");
    assert_eq!(left["entries"].as_array().unwrap().len(), 1);

    alice.run(&["settings", "history", "off"]);
    assert_eq!(history(&alice), json!([]));
    assert!(!file.exists());
    client.ask(json!({"cmd": "send_text", "device": device, "text": "off the record"}));
    assert!(bob.run(&["accept", &bob.request_id()]).status.success());
    client.wait_message("sent");
    assert_eq!(history(&alice), json!([]));
}
