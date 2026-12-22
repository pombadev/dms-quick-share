# Quick Share for DMS

Send and receive files, links and text with Android phones (Quick Share), Packet, rquickshare
and other computers running this plugin.

![Receive mode, an incoming request, and choosing a device to send to](screenshot.png)

## Setup

1. Download the plugin and build its helper once (needs `rust` and `protobuf`):

   ```sh
   git clone https://github.com/pombadev/dms-quick-share ~/.config/dms/plugins/quickShare
   ~/.config/dms/plugins/quickShare/build.sh
   ```

2. In DMS: Settings → Plugins → Scan, then turn on **Quick Share**.
3. Add it to the bar, the Control Center, or both.

Both devices must be on the same network. If you use a firewall, allow TCP port 9300 and mDNS:

```sh
sudo firewall-cmd --permanent --add-port=9300/tcp --add-service=mdns && sudo firewall-cmd --reload
```

Packet uses the same port by default, so close it or pick another port in the plugin settings.

## Use

- **Receive:** accept from the notification or the popout. Check that the PIN matches the other device.
- **Receive mode:** click **Receive** in the popout to be visible for 10 minutes, like the Receive screen on a phone.
  With the visibility switch off, this is the only time others can find the computer.
- **Send:** click the bar icon and choose files, send the clipboard, or drop files on the icon. Then pick a device.
  The phone has to be visible to everyone in its own Quick Share settings.
- **Hide:** the switch in the popout, or the Control Center tile.

From scripts or keybinds:

```sh
dms ipc call quickShare send /absolute/path/to/file
dms ipc call quickShare sendText "some text"
dms ipc call quickShare receive on         # on | off | toggle
dms ipc call quickShare visible toggle     # on | off | toggle
dms ipc call quickShare status
```

## Limits

- This is an early version. Transfers have been tested between two copies of the helper, not yet with a real phone.
- Transfers go over the local network only: no Wi-Fi Direct, hotspot or Bluetooth transfer.
- Folders can't be sent. Zip them first.
- "Contacts only" and "Your devices" visibility need a Google account and aren't supported.

## How it works

`QuickShareDaemon.qml` runs `bin/quickshare-helper` and exchanges one JSON message per line with it
(see `helper/src/protocol.rs`). The helper exits when the shell does.

The protocol code in `helper/rqs_lib` is [nozwock's fork](https://github.com/nozwock/rquickshare)
(commit `c9ac93f`) of [rquickshare](https://github.com/Martichou/rquickshare), the library behind
[Packet](https://github.com/nozwock/packet). Changes made here:

- A sender can't choose where files land; names are reduced to a plain file name.
- Existing files are never overwritten, and unfinished files are deleted.
- Nothing is delivered before you accept.
- Cancelling is passed on to the other device, and its disconnect is noticed.
- Sending no longer blocks receiving, and failed connections are reported.
- Bluetooth is never switched on by itself, and can be left unused.
- Stopping a device search closes its sockets.

Run the tests with `cargo test --release --workspace` in `helper/`.

## License

GPL-3.0, the same as rquickshare.
