# Quick Share for DMS

Send and receive files, links and text with Android phones (Quick Share), Packet, rquickshare
and other computers running this plugin.

![Choosing a device to send to, an incoming request, and receive mode](screenshot.png)

## Setup

1. Download the plugin and build its helper once (needs `rust` and `protobuf`):

   ```sh
   git clone https://github.com/pombadev/dms-quick-share ~/.config/dms/plugins/quickShare
   ~/.config/dms/plugins/quickShare/build.sh
   ```

2. In DMS: Settings → Plugins → Scan, then turn on **Quick Share**.
3. Add it to the bar, the Control Center, or both.

Devices on the same network work best. If you use a firewall, allow TCP port 9300 and mDNS:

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
- **Not on the same network? (experimental)** With Bluetooth on, nearby devices are listed anyway. Texts and links go over
  Bluetooth. For files, the other device makes a temporary Wi-Fi network and this computer joins it, so your own
  Wi-Fi is paused until the files are sent. The popout shows each step. Keep Quick Share open on the other device, and
  turn on Location there: without it, Android picks a slower and less reliable Wi-Fi band.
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

- Receiving only works on the same network. Sending also works without one.
- Sending files without a shared network needs NetworkManager and Wi-Fi. If the temporary network can't be joined,
  they go over Bluetooth, which is slow. It has only been tried with a Samsung tablet: about 37 MB/s with
  Location on, 2 MB/s with it off.
- Joining the temporary network takes about 5 seconds. With Location off on the other device it often fails at first
  and is retried, which can take up to 40 seconds.
- Only devices that announce their Bluetooth address can be found that way.
- Folders can't be sent. Zip them first.
- "Contacts only" and "Your devices" visibility need a Google account and aren't supported.

## How it works

`QuickShareDaemon.qml` runs `bin/quickshare-helper` and exchanges one JSON message per line with it
(see `helper/src/protocol.rs`). The helper exits when the shell does.

Before joining another device's network, the helper starts a second copy of itself as a guard. Once the transfer is
over, or if the helper crashes or is stopped, the guard returns to the previous Wi-Fi and removes the temporary
profile. On that network the data is protected by its Wi-Fi encryption; the one-time password is sent encrypted over
Bluetooth.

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
- Devices can be found and reached over Bluetooth, and files can move to the receiver's Wi-Fi Direct network.

Run the tests with `cargo test --release --workspace` in `helper/`.

## License

GPL-3.0, the same as rquickshare.
