//! Moves this computer's Wi-Fi to a network another device made for one transfer, and back again.
//!
//! Getting back is the job of a separate guard process. It acts as soon as its stdin closes, which
//! also happens when this process crashes or is killed.

use std::net::Ipv4Addr;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use rand::Rng;
use rand::distr::Alphanumeric;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::process::{Child, ChildStdin, Command};
use tokio::signal::unix::{SignalKind, signal};
use tokio::time::{Instant, sleep, timeout};

pub const GUARD_ARGUMENT: &str = "--wifi-guard";

const PROFILE_NAME: &str = "Quick Share (temporary)";
const NO_PROFILE: &str = "none";
const JOIN_ATTEMPTS: usize = 5;
/// Leaves room for two searches of three seconds each: after a failure NetworkManager searches again
const SEARCH_TIMEOUT: Duration = Duration::from_secs(8);
const ADDRESS_TIMEOUT: Duration = Duration::from_secs(12);
const POLL_INTERVAL: Duration = Duration::from_millis(200);
/// The middle channel of the band that every device has and every country allows
const HOSTED_CHANNEL: &str = "6";
const HOSTED_FREQUENCY: i32 = 2437;
const HOST_SECONDS: &str = "20";
const RETURN_SECONDS: &str = "20";
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const RETURN_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone)]
pub struct Credentials {
    pub ssid: String,
    pub password: String,
    pub gateway: String,
    pub port: u16,
    /// In MHz
    pub frequency: Option<u32>,
}

impl Credentials {
    pub fn is_on_slow_band(&self) -> bool {
        self.frequency.is_some_and(|it| it < 3000)
    }
}

/// A network this computer made for one transfer
pub struct HostedNetwork {
    pub ssid: String,
    pub password: String,
    pub gateway: Ipv4Addr,
    /// In MHz
    pub frequency: i32,
}

#[derive(Debug)]
pub struct BorrowedNetwork {
    interface: String,
    profile: String,
    guard: Child,
    guard_stdin: Option<ChildStdin>,
}

impl BorrowedNetwork {
    /// Whether this computer has Wi-Fi that can be moved to another network
    pub async fn is_possible() -> bool {
        if cfg!(test) {
            return false;
        }
        match movable_interface().await {
            Ok(_) => true,
            Err(e) => {
                info!("Can't borrow a network: {e:#}");
                false
            }
        }
    }

    /// Nothing changes yet, but from here on dropping this returns to the current network.
    pub async fn prepare() -> Result<Self, anyhow::Error> {
        let (interface, home) = movable_interface().await?;
        let profile = uuid::Builder::from_random_bytes(rand::random())
            .into_uuid()
            .to_string();
        let mut guard = Command::new("/proc/self/exe")
            .args([
                GUARD_ARGUMENT,
                &interface,
                &profile,
                home.as_deref().unwrap_or(NO_PROFILE),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .context("Couldn't start the Wi-Fi guard")?;
        Ok(Self {
            interface,
            profile,
            guard_stdin: guard.stdin.take(),
            guard,
        })
    }

    pub fn joiner(&self) -> Joiner {
        Joiner {
            interface: self.interface.clone(),
            profile: self.profile.clone(),
        }
    }

    /// Whether this computer is back where it was
    pub async fn leave(mut self) -> bool {
        drop(self.guard_stdin.take());
        matches!(timeout(RETURN_TIMEOUT, self.guard.wait()).await, Ok(Ok(status)) if status.success())
    }
}

pub struct Joiner {
    interface: String,
    profile: String,
}

impl Joiner {
    pub async fn join(&self, credentials: &Credentials) -> Result<TcpStream, anyhow::Error> {
        let mut add: Vec<&str> = vec![
            "connection",
            "add",
            "save",
            "no",
            "type",
            "wifi",
            "ifname",
            &self.interface,
            "con-name",
            PROFILE_NAME,
            "connection.uuid",
            &self.profile,
            "autoconnect",
            "no",
            "ssid",
            &credentials.ssid,
            "wifi-sec.key-mgmt",
            "wpa-psk",
            "wifi-sec.psk",
            &credentials.password,
            "ipv4.never-default",
            "yes",
            "ipv4.ignore-auto-dns",
            "yes",
            "ipv6.method",
            "disabled",
        ];
        let band_and_channel = credentials.frequency.and_then(band_and_channel);
        let channel;
        if let Some((band, number)) = band_and_channel {
            channel = number.to_string();
            add.extend(["wifi.band", band, "wifi.channel", &channel]);
        }
        nmcli(&add).await?;
        self.connect_to_wifi().await?;

        let address = (credentials.gateway.as_str(), credentials.port);
        let socket = timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
            .await
            .context("The device didn't answer on its own network")??;
        Ok(socket)
    }

    /// Makes a network of its own, with a password that is never used again.
    pub async fn host(&self) -> Result<HostedNetwork, anyhow::Error> {
        let can_host = nmcli(&["-g", "WIFI-PROPERTIES.AP", "device", "show", &self.interface]).await?;
        if can_host.trim() != "yes" {
            bail!("This Wi-Fi card can't make a network");
        }
        // Left over when joining the other device's network didn't work out
        let _ = nmcli(&["connection", "delete", "uuid", &self.profile]).await;

        let ssid = format!("DIRECT-{}", random_text(6));
        let password = random_text(20);
        nmcli(&[
            "connection",
            "add",
            "save",
            "no",
            "type",
            "wifi",
            "ifname",
            &self.interface,
            "con-name",
            PROFILE_NAME,
            "connection.uuid",
            &self.profile,
            "autoconnect",
            "no",
            "ssid",
            &ssid,
            "wifi.mode",
            "ap",
            "wifi.band",
            "bg",
            "wifi.channel",
            HOSTED_CHANNEL,
            "wifi-sec.key-mgmt",
            "wpa-psk",
            "wifi-sec.proto",
            "rsn",
            "wifi-sec.pairwise",
            "ccmp",
            "wifi-sec.group",
            "ccmp",
            "wifi-sec.psk",
            &password,
            "ipv4.method",
            "shared",
            "ipv6.method",
            "disabled",
        ])
        .await?;
        nmcli(&["--wait", HOST_SECONDS, "connection", "up", "uuid", &self.profile]).await?;
        let addresses = nmcli(&["-g", "IP4.ADDRESS", "device", "show", &self.interface]).await?;
        Ok(HostedNetwork {
            ssid,
            password,
            gateway: first_address(&addresses).context("The new network has no address")?,
            frequency: HOSTED_FREQUENCY,
        })
    }

    /// After repeated failures the network is ignored for ten seconds or more, so starting over is
    /// quicker.
    async fn connect_to_wifi(&self) -> Result<(), anyhow::Error> {
        let up = ["--wait", "0", "connection", "up", "uuid", &self.profile];
        for attempt in 1..=JOIN_ATTEMPTS {
            nmcli(&up).await?;
            if self.connects().await? {
                info!("Joined the network at attempt {attempt}");
                return Ok(());
            }
        }
        bail!("No connection after {JOIN_ATTEMPTS} attempts")
    }

    async fn connects(&self) -> Result<bool, anyhow::Error> {
        let show = [
            "-g",
            "GENERAL.STATE,GENERAL.CON-UUID",
            "device",
            "show",
            &self.interface,
        ];
        let start = Instant::now();
        loop {
            let step = join_step(&nmcli(&show).await?, &self.profile);
            let limit = match step {
                JoinStep::Done => return Ok(true),
                JoinStep::Searching => SEARCH_TIMEOUT,
                JoinStep::GettingAddress => ADDRESS_TIMEOUT,
            };
            if start.elapsed() > limit {
                return Ok(false);
            }
            sleep(POLL_INTERVAL).await;
        }
    }
}

fn random_text(length: usize) -> String {
    rand::rng()
        .sample_iter(Alphanumeric)
        .take(length)
        .map(char::from)
        .collect()
}

fn first_address(addresses: &str) -> Option<Ipv4Addr> {
    addresses.split('/').next()?.trim().parse().ok()
}

#[derive(Debug, PartialEq)]
enum JoinStep {
    Searching,
    GettingAddress,
    Done,
}

/// Reads the state number and the profile that `nmcli` prints on separate lines.
fn join_step(device: &str, profile: &str) -> JoinStep {
    const IP_CONFIG: u32 = 70;
    const ACTIVATED: u32 = 100;
    let mut lines = device.lines();
    let state = lines
        .next()
        .and_then(|it| it.split(' ').next()?.parse().ok());
    if lines.next() != Some(profile) {
        return JoinStep::Searching;
    }
    match state {
        Some(ACTIVATED) => JoinStep::Done,
        Some(IP_CONFIG..ACTIVATED) => JoinStep::GettingAddress,
        _ => JoinStep::Searching,
    }
}

/// The body of the guard process; the result is its exit code.
pub async fn run_guard(args: &[String]) -> Result<i32, anyhow::Error> {
    let [interface, profile, home] = args else {
        bail!("The guard needs three arguments")
    };
    // Stopping the shell signals everything it started, and this has to outlive that.
    let mut ignored = vec![];
    for kind in [
        SignalKind::terminate(),
        SignalKind::interrupt(),
        SignalKind::hangup(),
    ] {
        ignored.push(signal(kind)?);
    }
    let _ = tokio::io::stdin().read_to_end(&mut vec![]).await;

    let home = (home != NO_PROFILE).then_some(home.as_str());
    let active = active_profile(interface).await.unwrap_or(None);
    let someone_moved_on = active.as_ref().is_some_and(|it| it != profile);
    let mut is_back = home.is_none() || someone_moved_on;
    if let (Some(home), false) = (home, is_back) {
        let go_home = [
            "--wait",
            RETURN_SECONDS,
            "connection",
            "up",
            "uuid",
            home,
            "ifname",
            interface,
        ];
        is_back = nmcli(&go_home).await.is_ok();
        if !is_back {
            let _ = nmcli(&["connection", "delete", "uuid", profile]).await;
            is_back = nmcli(&go_home).await.is_ok();
        }
    }
    let _ = nmcli(&["connection", "delete", "uuid", profile]).await;
    Ok(if is_back { 0 } else { 1 })
}

/// The Wi-Fi interface and the profile it's using, if any
async fn movable_interface() -> Result<(String, Option<String>), anyhow::Error> {
    let devices = nmcli(&["-t", "-f", "DEVICE,TYPE,STATE", "device"]).await?;
    let interface = pick_interface(&devices).ok_or_else(|| anyhow!("No usable Wi-Fi"))?;
    let profile = active_profile(&interface).await?;
    if let Some(profile) = &profile {
        let mode = nmcli(&[
            "-g",
            "802-11-wireless.mode",
            "connection",
            "show",
            "uuid",
            profile,
        ])
        .await?;
        if mode.trim() == "ap" {
            bail!("This computer is sharing its own hotspot");
        }
    }
    Ok((interface, profile))
}

fn pick_interface(devices: &str) -> Option<String> {
    devices.lines().find_map(|line| {
        let (rest, state) = line.rsplit_once(':')?;
        let (device, kind) = rest.rsplit_once(':')?;
        let is_usable = kind == "wifi" && matches!(state, "connected" | "disconnected");
        is_usable.then(|| device.replace('\\', ""))
    })
}

async fn active_profile(interface: &str) -> Result<Option<String>, anyhow::Error> {
    let uuid = nmcli(&["-g", "GENERAL.CON-UUID", "device", "show", interface]).await?;
    Ok(Some(uuid.trim().to_string()).filter(|it| !it.is_empty() && it != "--"))
}

/// In MHz
pub async fn current_frequency() -> Option<i32> {
    let networks = nmcli(&[
        "-t",
        "-f",
        "IN-USE,FREQ",
        "device",
        "wifi",
        "list",
        "--rescan",
        "no",
    ])
    .await
    .ok()?;
    frequency_in_use(&networks)
}

fn frequency_in_use(networks: &str) -> Option<i32> {
    let line = networks.lines().find_map(|it| it.strip_prefix("*:"))?;
    line.split_whitespace().next()?.parse().ok()
}

fn band_and_channel(frequency: u32) -> Option<(&'static str, u32)> {
    match frequency {
        2412..=2472 => Some(("bg", (frequency - 2407) / 5)),
        5160..=5885 => Some(("a", (frequency - 5000) / 5)),
        _ => None,
    }
}

async fn nmcli(args: &[&str]) -> Result<String, anyhow::Error> {
    let command = Command::new("nmcli")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = timeout(COMMAND_TIMEOUT, command)
        .await
        .context("NetworkManager didn't answer")?
        .context("Couldn't run nmcli")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_wifi_that_is_switched_on() {
        let devices =
            "eth0:ethernet:connected\np2p-dev-wlan0:wifi-p2p:disconnected\nwlan0:wifi:connected\n";
        assert_eq!(pick_interface(devices).as_deref(), Some("wlan0"));
        assert_eq!(
            pick_interface("wlan0:wifi:disconnected").as_deref(),
            Some("wlan0")
        );
        assert_eq!(
            pick_interface("wlan0:wifi:unavailable\neth0:ethernet:connected"),
            None
        );
        assert_eq!(pick_interface(""), None);
    }

    #[test]
    fn reads_the_address_of_a_new_network() {
        let address = Ipv4Addr::new(10, 42, 0, 1);
        assert_eq!(first_address("10.42.0.1/24\n"), Some(address));
        assert_eq!(first_address("10.42.0.1/24 | 10.43.0.1/24"), Some(address));
        assert_eq!(first_address(""), None);
    }

    #[test]
    fn finds_the_frequency_in_use() {
        let networks = " :2412 MHz\n*:5785 MHz\n :5180 MHz";
        assert_eq!(frequency_in_use(networks), Some(5785));
        assert_eq!(frequency_in_use(" :2412 MHz"), None);
    }

    #[test]
    fn only_the_own_profile_counts_as_joined() {
        let step = |device| join_step(device, "ours");
        assert_eq!(step("100 (connected)\nhome"), JoinStep::Searching);
        assert_eq!(
            step("50 (connecting (configuring))\nours"),
            JoinStep::Searching
        );
        assert_eq!(
            step("70 (connecting (getting IP configuration))\nours"),
            JoinStep::GettingAddress
        );
        assert_eq!(step("100 (connected)\nours"), JoinStep::Done);
        assert_eq!(step("30 (disconnected)\n"), JoinStep::Searching);
        assert_eq!(step(""), JoinStep::Searching);
    }

    #[test]
    fn frequencies_become_channels() {
        assert_eq!(band_and_channel(2412), Some(("bg", 1)));
        assert_eq!(band_and_channel(2437), Some(("bg", 6)));
        assert_eq!(band_and_channel(5785), Some(("a", 157)));
        assert_eq!(band_and_channel(5955), None);
    }
}
