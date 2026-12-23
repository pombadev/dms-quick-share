# qshare

Quick Share for Linux as a background service. It sends and receives files, links and text with Android phones,
Packet, rquickshare and other computers running qshare. Any desktop shell, bar or script can use it, through D-Bus,
a command, or JSON lines.

## Install

Needs `rust` and `protobuf` to build.

```sh
git clone https://github.com/pombadev/dms-quick-share
cd dms-quick-share/service
make build
make install                      # into ~/.local
sudo make install PREFIX=/usr UNITDIR=/usr/lib/systemd/user    # or for everyone
```

The service starts by itself when something uses it. To be reachable from login on:

```sh
qshare visible on
systemctl --user enable --now qshare
```

If you use a firewall, allow TCP port 9300 and mDNS. Packet uses the same port by default, so close it or pick
another port with `qshare settings port 9301`.

## Use

```sh
qshare send photo.jpg --to "My phone"    # asks which device when --to is left out
qshare send --text "https://example.org"
qshare devices
qshare receive                           # allow receiving for ten minutes
qshare visible on                        # allow it all the time: on | off | toggle
qshare accept                            # or decline, cancel
qshare status --follow                   # --format text | json | waybar
qshare settings                          # visible, name, download_dir, port, interfaces, bluetooth, notifications, history
```

Requests also arrive as notifications with Accept and Decline buttons, so no front end is needed.
Check that the PIN matches the other device before accepting.

For Waybar:

```json
"custom/qshare": {
    "exec": "qshare status --follow --format waybar",
    "return-type": "json",
    "on-click": "qshare receive toggle"
}
```

## Write a front end

Shells that can't talk D-Bus run `qshare connect` and exchange one JSON object per line. It prints

- `{"event":"state", …}` at the start and after every change, with everything there is to show,
- `{"event":"message","kind":…,"device":…,"text":…}` for short notes such as "Sent to …",
- `{"event":"error","text":…}` when a request can't be done,
- `{"event":"stopped"}` when the service goes away. The next state means that it's back.

and reads requests such as

```json
{"cmd":"set_discovering","value":true}
{"cmd":"send_files","device":"<id from devices>","files":["/home/me/photo.jpg"]}
{"cmd":"accept","id":"<id from transfers>"}
```

The D-Bus service is `io.github.pombadev.QShare`, at `/io/github/pombadev/QShare`, with the interface
`io.github.pombadev.QShare1`. It has a method for each request, a `State` property and a `MessagePosted` signal,
both JSON. All fields and requests are described in [`src/api.rs`](src/api.rs).

- Devices are only listed while someone asks for them with `set_discovering`.
- Send `shows_messages` if you show messages yourself. Otherwise they're sent as notifications.

The DMS plugin in [the folder above](..) is a complete example.

## Limits

- Sharing without a shared network is experimental. Texts, links and small files go over Bluetooth. For larger ones, one
  of the two makes a temporary Wi-Fi network, so your own Wi-Fi is paused until they have arrived. That needs
  NetworkManager. It has only been tried with a Samsung tablet, which made the network.
- This computer only makes such a network itself when receiving. When sending, the phone has to.
- With `interfaces` set, only those network connections are used. If none of them exists, nothing is reachable over the
  network. Bluetooth and the temporary networks aren't affected.
- Folders are sent as zip files, made in `~/.cache/qshare` and deleted after the transfer. Links inside them aren't
  followed.
- "Contacts only" and "Your devices" visibility need a Google account and aren't supported.

## How it works

`qshare daemon` keeps the state and runs `qshare engine`, which does the transfers. If the engine crashes, it's started
again. Before joining another network, the engine starts a guard that returns to the previous Wi-Fi even if the engine
is killed.

The protocol code in `rqs_lib` is [nozwock's fork](https://github.com/nozwock/rquickshare) (commit `c9ac93f`) of
[rquickshare](https://github.com/Martichou/rquickshare). Changes made here:

- A sender can't choose where files land, existing files are never overwritten, and unfinished files are deleted.
- Nothing is delivered before you accept.
- Cancelling is passed on to the other device, and its disconnect is noticed.
- Sending no longer blocks receiving, and failed connections are reported.
- About one in 64 connections failed because of how keys were read. They no longer do.
- Bluetooth is never switched on by itself, and can be left unused.
- Devices can be found and reached over Bluetooth, and files can move to a temporary Wi-Fi network.
- Phones without a shared network can find this computer and send to it. How they do that was learned from
  [open-quickshare](https://github.com/ignotusbucius/open-quickshare) (GPL-3.0); the code here is our own.

`make test` runs all tests. They use private buses and never touch the real desktop.

## License

GPL-3.0, the same as rquickshare.
