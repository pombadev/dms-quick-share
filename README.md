# Quick Share for DMS

Send and receive files, links and text with Android phones (Quick Share), Packet, rquickshare
and other computers running this plugin.

![Ready to receive, choosing a device to send to, an incoming request, and a transfer in progress](screenshot.png)

## Setup

1. Download it and install its service, `qshare` (needs `rust`, `protobuf` and `make`):

   ```sh
   git clone https://github.com/pombadev/dms-quick-share ~/.config/dms/plugins/quickShare
   ~/.config/dms/plugins/quickShare/install.sh
   ```

   Run `install.sh` again after an update.

2. In DMS: Settings → Plugins → Scan, then turn on **Quick Share**.
3. Add it to the bar, the Control Center, or both.

Devices on the same network work best. If you use a firewall, allow TCP port 9300 and mDNS:

```sh
sudo firewall-cmd --permanent --add-port=9300/tcp --add-service=mdns && sudo firewall-cmd --reload
```

Packet uses the same port by default, so close it or pick another port in the plugin settings.

**Not using DMS?** The service works with any shell, bar or script. See [`service/`](service/README.md).

## Use

- **Receive:** open the **Receive** tab and click the computer. Devices can then find this computer and ask to share. It turns off
  10 minutes after you close the popout, and while it's off nobody can send you anything. Accept from the notification
  or the popout, and check that the PIN matches the other device. The Control Center tile does the same, and the
  settings can allow receiving all the time.
- **Send:** click the bar icon and choose files or a folder, send the clipboard, or drop files on the icon. Then pick a device.
  The phone has to be visible to everyone in its own Quick Share settings.
- **Not on the same network? (experimental)** With Bluetooth on, nearby devices are listed anyway, and phones can find
  this computer. Texts, links and small files go over Bluetooth. For larger files, one of the two makes a temporary
  Wi-Fi network and the other joins it, so your own Wi-Fi is paused until the files have arrived. The popout shows each step. Keep Quick Share open on the other device, and
  turn on Location there: without it, Android picks a slower and less reliable Wi-Fi band.
- **Always accept:** tick it on a request to skip the question next time. It only counts for the same device on the same
  network, and never for transfers over Bluetooth.
- **History:** past transfers are kept on this computer only. You can remove them or turn this off in the settings.
- **Only some networks:** name the connections to use in the settings, for example to leave out a VPN.

From scripts or keybinds:

```sh
dms ipc call quickShare send /absolute/path/to/file
dms ipc call quickShare sendText "some text"
dms ipc call quickShare receive on         # on | off | toggle
dms ipc call quickShare visible toggle     # on | off | toggle
dms ipc call quickShare status
```

## Limits

- Sharing files without a shared network needs NetworkManager and Wi-Fi. If the temporary network can't be joined,
  they go over Bluetooth, which is slow. It has only been tried with a Samsung tablet, both ways: 15 to 37 MB/s
  with Location on, 2 MB/s with it off.
- Joining the temporary network usually takes about 5 seconds, but has taken 34. With Location off on the other device
  it often fails at first and is retried, which can take up to 40 seconds.
- The case where this computer has to make the temporary network hasn't been tried yet.
- Folders arrive as zip files, because Quick Share only sends files. While zipping, this computer needs up to as much
  free space as the folder takes.
- "Contacts only" and "Your devices" visibility need a Google account and aren't supported.

## How it works

`QuickShareDaemon.qml` runs `qshare connect` and exchanges one JSON message per line with it. The service keeps running
without the shell, so its `qshare` command and other front ends show the same transfers and settings.
Settings from before version 0.4 are handed over to the service the first time.

## Translations

German, Spanish, French, Lithuanian, Polish and Portuguese are in `translations/`. They were machine-made and not checked by
native speakers, so corrections are welcome. Error messages from the service are in English.

## License

GPL-3.0
