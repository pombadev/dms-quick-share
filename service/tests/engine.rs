//! Runs two engines against each other over loopback.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(15);

struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    events: Receiver<Value>,
    port: u64,
    dir: TempDir,
}

impl Helper {
    fn start(name: &str) -> Self {
        Self::start_with(name, &[])
    }

    fn start_with(name: &str, more: &[&str]) -> Self {
        Self::launch(name, more, true)
    }

    fn launch(name: &str, more: &[&str], open_while_hidden: bool) -> Self {
        let dir = TempDir::new().unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_qshare"));
        if open_while_hidden {
            command.env("QSHARE_OPEN_WHILE_HIDDEN", "1");
        }
        let mut child = command
            .args(["engine", "--name", name, "--hidden", "--no-bluetooth", "--dir"])
            .arg(dir.path())
            .args(more)
            .env("XDG_CACHE_HOME", dir.path().join("cache"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, events) = channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let _ = tx.send(serde_json::from_str(&line).expect("every line is JSON"));
            }
        });
        let mut helper = Self { stdin: child.stdin.take(), child, events, port: 0, dir };
        helper.port = helper.wait(|e| e["event"] == "ready")["port"].as_u64().unwrap();
        helper
    }

    fn command(&mut self, command: Value) {
        writeln!(self.stdin.as_mut().unwrap(), "{command}").unwrap();
    }

    fn wait(&self, matches: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + WAIT;
        let mut seen = vec![];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(event) if matches(&event) => return event,
                Ok(event) => seen.push(event),
                Err(e) => panic!("{e}; saw {seen:#?}"),
            }
        }
    }

    fn wait_phase(&self, phase: &str) -> Value {
        self.wait(|e| e["event"] == "transfer" && e["phase"] == phase)
    }

    fn send_files(&mut self, to: &Helper, files: &[&Path]) {
        let device = format!("127.0.0.1:{}", to.port);
        self.command(json!({"cmd": "send_files", "device": device, "name": "peer", "files": files}));
    }

    fn answer(&mut self, answer: &str) -> Value {
        let request = self.wait_phase("waiting");
        self.command(json!({"cmd": answer, "id": request["id"]}));
        request
    }

    fn saved_files(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.dir.path())
            .unwrap()
            .map(|it| it.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn sparse_file(path: &Path, size: u64) {
    fs::File::create(path).unwrap().set_len(size).unwrap();
}

#[test]
fn files_arrive_intact_and_never_overwrite() {
    let (mut alice, mut bob) = (Helper::start("Alice"), Helper::start("Bob"));
    let source = TempDir::new().unwrap();
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let first = source.path().join("a.bin");
    fs::create_dir(source.path().join("other")).unwrap();
    let second = source.path().join("other/a.bin");
    let empty = source.path().join("empty.txt");
    fs::write(&first, &big).unwrap();
    fs::write(&second, b"small").unwrap();
    fs::write(&empty, b"").unwrap();
    fs::write(bob.dir.path().join("a.bin"), b"already here").unwrap();

    alice.send_files(&bob, &[&first, &second]);
    let request = bob.answer("accept");
    let waiting = alice.wait_phase("waiting");
    assert_eq!(request["device"], "Alice");
    assert_eq!(request["total"], 3_000_005);
    assert_eq!(request["pin"].as_str().unwrap().len(), 4);
    assert_eq!(request["pin"], waiting["pin"]);

    let done = bob.wait_phase("finished");
    alice.wait_phase("finished");
    assert_eq!(done["done"], done["total"]);
    assert_eq!(bob.saved_files(), ["a (1).bin", "a (2).bin", "a.bin"]);
    assert_eq!(fs::read(bob.dir.path().join("a.bin")).unwrap(), b"already here");
    let mut received: Vec<_> = done["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| fs::read(it.as_str().unwrap()).unwrap())
        .collect();
    received.sort_by_key(Vec::len);
    assert!(received[0] == b"small" && received[1] == big);
}

#[test]
fn text_and_links_are_delivered_in_full() {
    let (mut alice, mut bob) = (Helper::start("Alice"), Helper::start("Bob"));
    let device = format!("127.0.0.1:{}", bob.port);
    for (text, content) in [("héllo\nworld", "text"), ("https://example.com/a?b=c", "url")] {
        alice.command(json!({"cmd": "send_text", "device": device, "name": "Bob", "text": text}));
        assert_eq!(bob.answer("accept")["content"], content);
        assert_eq!(bob.wait_phase("finished")["text"], text);
        alice.wait_phase("finished");
    }
}

#[test]
fn declining_saves_nothing_and_tells_the_sender() {
    let (mut alice, mut bob) = (Helper::start("Alice"), Helper::start("Bob"));
    let file = alice.dir.path().join("x.txt");
    fs::write(&file, b"x").unwrap();
    alice.send_files(&bob, &[&file]);
    bob.answer("reject");
    alice.wait_phase("rejected");
    bob.wait_phase("rejected");
    assert!(bob.saved_files().is_empty());
}

#[test]
fn cancelling_midway_removes_the_partial_file() {
    for receiver_cancels in [true, false] {
        let (mut alice, mut bob) = (Helper::start("Alice"), Helper::start("Bob"));
        let file = alice.dir.path().join("huge.bin");
        sparse_file(&file, 2 << 30);
        alice.send_files(&bob, &[&file]);
        bob.answer("accept");
        let active = |e: &Value| e["phase"] == "active" && e["done"].as_u64() > Some(0);
        let canceller = if receiver_cancels { &mut bob } else { &mut alice };
        let id = canceller.wait(active)["id"].clone();
        canceller.command(json!({"cmd": "cancel", "id": id}));
        canceller.wait_phase("cancelled");

        let is_over = |e: &Value| matches!(e["phase"].as_str(), Some("cancelled" | "failed"));
        let other = if receiver_cancels { &alice } else { &bob };
        let end = other.wait(is_over);
        assert!(receiver_cancels || end["phase"] == "cancelled", "{end}");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !bob.saved_files().is_empty() {
            assert!(Instant::now() < deadline, "partial file left: {:?}", bob.saved_files());
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn receiving_works_while_a_send_waits_for_an_answer() {
    let (mut alice, mut bob) = (Helper::start("Alice"), Helper::start("Bob"));
    let mut carol = Helper::start("Carol");
    let file = alice.dir.path().join("x.txt");
    fs::write(&file, b"x").unwrap();
    alice.send_files(&bob, &[&file]);
    bob.wait_phase("waiting");
    carol.send_files(&alice, &[&file]);
    assert_eq!(alice.wait(|e| e["direction"] == "in")["device"], "Carol");
    bob.command(json!({"cmd": "set_visible", "value": false}));
}

#[test]
fn only_chosen_network_connections_are_used() {
    let mut sender = Helper::start("sender");
    let file = sender.dir.path().join("a.txt");
    fs::write(&file, "a").unwrap();

    let elsewhere = Helper::start_with("elsewhere", &["--interface", "wlan99"]);
    sender.send_files(&elsewhere, &[&file]);
    sender.wait_phase("failed");
    assert!(elsewhere.events.try_iter().next().is_none(), "nobody should be asked");

    let mut here = Helper::start_with("here", &["--interface", "wlan99", "--interface", "lo"]);
    sender.send_files(&here, &[&file]);
    here.answer("accept");
    here.wait_phase("finished");
}

#[test]
fn nobody_can_ask_while_hidden() {
    let mut sender = Helper::start("sender");
    let file = sender.dir.path().join("a.txt");
    fs::write(&file, "a").unwrap();
    // Being visible only on loopback keeps this off the real network
    let mut receiver = Helper::launch("receiver", &["--interface", "lo"], false);

    sender.send_files(&receiver, &[&file]);
    sender.wait_phase("failed");
    assert!(receiver.events.try_iter().next().is_none(), "nobody should be asked");

    receiver.command(json!({"cmd": "set_visible", "value": true}));
    std::thread::sleep(Duration::from_millis(200));
    sender.send_files(&receiver, &[&file]);
    receiver.wait_phase("waiting");

    receiver.command(json!({"cmd": "set_visible", "value": false}));
    std::thread::sleep(Duration::from_millis(200));
    sender.send_files(&receiver, &[&file]);
    sender.wait_phase("failed");
}

impl Helper {
    /// The zip files kept for transfers. They go right after the final event.
    fn wait_until_parcels_are_gone(&self) {
        let parcels = self.dir.path().join("cache/qshare/outgoing");
        let deadline = Instant::now() + Duration::from_secs(5);
        while fs::read_dir(&parcels).unwrap().next().is_some() {
            assert!(Instant::now() < deadline, "a zip file was left behind");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn folders_arrive_as_zip_files() {
    let (mut alice, mut bob) = (Helper::start("Alice"), Helper::start("Bob"));
    let source = TempDir::new().unwrap();
    let trip = source.path().join("Trip");
    fs::create_dir_all(trip.join("day 1")).unwrap();
    fs::write(trip.join("day 1/a.txt"), "hello").unwrap();
    let note = source.path().join("note.txt");
    fs::write(&note, "n").unwrap();

    alice.send_files(&bob, &[&note, &trip]);
    let shown = json!([note, format!("{}/", trip.display())]);
    assert_eq!(alice.wait_phase("packing")["files"], shown);
    assert_eq!(bob.answer("accept")["files"], json!(["note.txt", "Trip.zip"]));
    bob.wait_phase("finished");
    assert_eq!(alice.wait_phase("finished")["files"], shown, "it should be possible to send it again");
    assert_eq!(bob.saved_files(), ["Trip.zip", "note.txt"]);
    let mut zip = zip::ZipArchive::new(fs::File::open(bob.dir.path().join("Trip.zip")).unwrap()).unwrap();
    assert_eq!(std::io::read_to_string(zip.by_name("Trip/day 1/a.txt").unwrap()).unwrap(), "hello");
    alice.wait_until_parcels_are_gone();

    alice.send_files(&bob, &[&trip]);
    bob.answer("reject");
    alice.wait_phase("rejected");
    alice.wait_until_parcels_are_gone();
}

#[test]
fn zipping_can_be_cancelled_and_leaves_nothing() {
    let mut alice = Helper::start("Alice");
    let source = TempDir::new().unwrap();
    let huge = source.path().join("Huge");
    fs::create_dir(&huge).unwrap();
    sparse_file(&huge.join("zeros"), 200 << 30);

    let send = json!({"cmd": "send_files", "device": "127.0.0.1:1", "name": "x", "files": [huge]});
    alice.command(send.clone());
    let packing = alice.wait(|e| e["phase"] == "packing" && e["done"].as_u64() > Some(0));
    assert_eq!(packing["total"], 200u64 << 30);
    alice.command(json!({"cmd": "cancel", "id": packing["id"]}));
    alice.wait_phase("cancelled");
    alice.wait_until_parcels_are_gone();

    alice.command(send);
    alice.wait(|e| e["phase"] == "packing" && e["done"].as_u64() > Some(0));
    alice.stdin = None;
    alice.child.wait().unwrap();
    alice.wait_until_parcels_are_gone();
}

#[test]
fn an_unreadable_file_stops_the_folder() {
    let mut alice = Helper::start("Alice");
    let source = TempDir::new().unwrap();
    let secret = source.path().join("Mixed/secret");
    fs::create_dir(source.path().join("Mixed")).unwrap();
    fs::write(&secret, "x").unwrap();
    fs::set_permissions(&secret, std::os::unix::fs::PermissionsExt::from_mode(0)).unwrap();
    alice.command(json!({"cmd": "send_files", "device": "127.0.0.1:1", "name": "x", "files": [source.path().join("Mixed")]}));
    let error = alice.wait(|e| e["event"] == "error");
    assert!(error["message"].as_str().unwrap().contains("secret"), "{error}");
    alice.wait_phase("failed");
    alice.wait_until_parcels_are_gone();
}

#[test]
fn problems_are_reported() {
    let mut alice = Helper::start("Alice");
    let file = alice.dir.path().join("x.txt");
    fs::write(&file, b"x").unwrap();

    alice.command(json!({"cmd": "send_files", "device": "127.0.0.1:1", "name": "Gone", "files": [file]}));
    assert_eq!(alice.wait_phase("failed")["device"], "Gone");
    for bad in [
        json!({"cmd": "send_files", "device": "127.0.0.1:1", "name": "x", "files": ["/"]}),
        json!({"cmd": "send_files", "device": "127.0.0.1:1", "name": "x", "files": ["/nope"]}),
        json!({"cmd": "accept", "id": "nope"}),
        json!({"cmd": "nope"}),
    ] {
        alice.command(bad);
        alice.wait(|e| e["event"] == "error");
    }

    let taken = Command::new(env!("CARGO_BIN_EXE_qshare"))
        .args(["engine", "--hidden", "--no-bluetooth", "--dir", "/tmp", "--port", &alice.port.to_string()])
        .output()
        .unwrap();
    assert!(!taken.status.success());
    let event: Value = serde_json::from_slice(&taken.stdout).unwrap();
    assert_eq!(event["event"], "fatal");
}

#[test]
fn exits_when_the_shell_goes_away() {
    let mut alice = Helper::start("Alice");
    alice.stdin = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while alice.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "still running");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Stands in for NetworkManager: remembers the active profile in a file and logs every change.
const FAKE_NMCLI: &str = r#"#!/bin/sh
cd "$(dirname "$0")"
case "$*" in
  *GENERAL.CON-UUID*) cat active ;;
  *"connection up"*) echo "up $*" >> log; [ -e broken ] && exit 4; echo home > active ;;
  *"connection delete"*) echo "delete $*" >> log ;;
esac
"#;

struct Guard {
    child: Child,
    dir: TempDir,
}

impl Guard {
    fn start(active: &str, home: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let nmcli = dir.path().join("nmcli");
        fs::write(&nmcli, FAKE_NMCLI).unwrap();
        fs::set_permissions(&nmcli, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(dir.path().join("active"), active).unwrap();
        fs::write(dir.path().join("log"), "").unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_qshare"))
            .args(["--wifi-guard", "wlan0", "borrowed", home])
            .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        Self { child, dir }
    }

    fn log(&self) -> String {
        fs::read_to_string(self.dir.path().join("log")).unwrap()
    }

    fn finish(&mut self) -> bool {
        drop(self.child.stdin.take());
        self.child.wait().unwrap().success()
    }
}

#[test]
fn the_guard_goes_back_to_the_old_wifi_even_after_being_told_to_stop() {
    let mut guard = Guard::start("borrowed", "home");
    std::thread::sleep(Duration::from_millis(500));
    let pid = guard.child.id().to_string();
    for signal in ["-TERM", "-INT", "-HUP"] {
        Command::new("kill").args([signal, &pid]).status().unwrap();
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(guard.child.try_wait().unwrap().is_none(), "the guard gave up early");
    assert_eq!(guard.log(), "");

    assert!(guard.finish());
    let log = guard.log();
    let (up, delete) = (log.find("up ").unwrap(), log.find("delete ").unwrap());
    assert!(up < delete && log.contains("uuid home ifname wlan0") && log.contains("uuid borrowed"));
}

#[test]
fn the_guard_leaves_other_choices_alone() {
    for (active, home) in [("home", "home"), ("picked-by-hand", "home"), ("borrowed", "none")] {
        let mut guard = Guard::start(active, home);
        assert!(guard.finish());
        assert!(!guard.log().contains("up "), "{active}: {}", guard.log());
        assert!(guard.log().contains("delete "));
    }
}

#[test]
fn the_guard_reports_when_it_cannot_go_back() {
    let mut guard = Guard::start("borrowed", "home");
    fs::write(guard.dir.path().join("broken"), "").unwrap();
    assert!(!guard.finish());
    assert_eq!(guard.log().lines().filter(|it| it.starts_with("up ")).count(), 2);
}
