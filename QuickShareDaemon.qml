import QtCore
import QtQuick
import Quickshell
import Quickshell.Io
import qs.Common
import qs.Modals.FileBrowser
import qs.Modules.Plugins
import qs.Services
import "./components"
import "./components/Format.js" as Format

PluginComponent {
    id: root

    readonly property int maxFinishedTransfers: 8
    readonly property int receiveModeSeconds: 600

    readonly property bool wantVisible: pluginData.visible ?? true
    readonly property string downloadDir: {
        const custom = String(pluginData.downloadDir ?? "").trim();
        if (custom)
            return Paths.expandTilde(custom);
        return Format.toLocalPath(StandardPaths.writableLocation(StandardPaths.DownloadLocation));
    }
    readonly property var helperArgs: {
        const args = ["--dir", downloadDir, "--port", String(pluginData.port ?? "9300").trim() || "0"];
        const name = String(pluginData.deviceName ?? "").trim();
        if (name)
            args.push("--name", name);
        if (!(pluginData.useBluetooth ?? true))
            args.push("--no-bluetooth");
        return args;
    }
    readonly property string helperArgsKey: JSON.stringify(helperArgs)

    property bool ready: false
    property string deviceName: ""
    property int port: 0
    property string problem: ""

    property alias transfers: transferModel
    property alias devices: deviceModel
    property int waitingCount: 0
    property int activeCount: 0
    property real activeProgress: 0
    readonly property bool busy: waitingCount > 0 || activeCount > 0

    property double receiveUntil: 0
    property int receiveSecondsLeft: 0
    readonly property bool receiving: receiveSecondsLeft > 0
    readonly property bool effectiveVisible: wantVisible || receiving

    // "away" and "returning" while a transfer has moved this computer's Wi-Fi to another device's network
    property string wifiState: ""
    property string wifiDevice: ""
    readonly property bool wifiBorrowed: wifiState === "away" || wifiState === "returning"

    property var stagedFiles: []
    property string stagedText: ""
    readonly property bool hasStaged: stagedFiles.length > 0 || stagedText !== ""

    property int openPopouts: 0
    readonly property bool discovering: ready && hasStaged && openPopouts > 0

    property string runningArgsKey: ""
    property var requestNotifications: ({})

    ListModel {
        id: transferModel
    }

    ListModel {
        id: deviceModel
    }

    onHelperArgsKeyChanged: restartTimer.restart()
    onBusyChanged: {
        if (!busy)
            restartTimer.restart();
    }
    onEffectiveVisibleChanged: sendCommand({
        "cmd": "set_visible",
        "value": effectiveVisible
    })
    onDiscoveringChanged: {
        deviceModel.clear();
        sendCommand({
            "cmd": "discover",
            "value": discovering
        });
    }
    Component.onCompleted: restartTimer.restart()
    Component.onDestruction: closeAllRequestNotifications()

    function setVisible(value) {
        PluginService.savePluginData("quickShare", "visible", value);
    }

    function startReceiving() {
        clearStaged();
        receiveUntil = Date.now() + receiveModeSeconds * 1000;
        updateReceiveCountdown();
    }

    function stopReceiving() {
        receiveUntil = 0;
        updateReceiveCountdown();
    }

    function updateReceiveCountdown() {
        receiveSecondsLeft = Math.max(0, Math.ceil((receiveUntil - Date.now()) / 1000));
    }

    function retry() {
        problem = "";
        runningArgsKey = "";
        restartTimer.restart();
    }

    function sendCommand(command) {
        if (helper.running && ready)
            helper.write(JSON.stringify(command) + "\n");
    }

    function accept(id) {
        sendCommand({
            "cmd": "accept",
            "id": id
        });
    }

    function reject(id) {
        sendCommand({
            "cmd": "reject",
            "id": id
        });
    }

    function cancel(id) {
        sendCommand({
            "cmd": "cancel",
            "id": id
        });
    }

    function stageFiles(urlsOrPaths) {
        const paths = Array.from(urlsOrPaths, Format.toLocalPath).filter(path => path !== "");
        if (paths.length === 0)
            return false;
        stopReceiving();
        stagedText = "";
        stagedFiles = Array.from(new Set(stagedFiles.concat(paths)));
        return true;
    }

    function stageText(text) {
        if (!text.trim())
            return false;
        stopReceiving();
        stagedFiles = [];
        stagedText = text;
        return true;
    }

    function clearStaged() {
        stagedFiles = [];
        stagedText = "";
    }

    function stageClipboard() {
        Proc.runCommand("quickShare.readClipboard", [Proc.dmsBin, "cl", "paste"], (stdout, exitCode) => {
            if (exitCode !== 0 || !root.stageText(stdout || ""))
                ToastService.showWarning(I18n.trFor("quickShare", "There's no text in the clipboard"));
        });
    }

    function chooseFiles() {
        filePicker.open();
    }

    function sendStagedTo(deviceId, name) {
        if (!hasStaged)
            return;
        const command = {
            "device": deviceId,
            "name": name
        };
        if (stagedFiles.length > 0) {
            command.cmd = "send_files";
            command.files = stagedFiles;
        } else {
            command.cmd = "send_text";
            command.text = stagedText;
        }
        sendCommand(command);
        clearStaged();
    }

    function openPopout() {
        if (openPopouts > 0)
            return;
        if (BarWidgetService.ensureWidget("quickShare"))
            BarWidgetService.triggerWidgetPopout("quickShare");
        else
            onDemandOpenTimer.restart();
    }

    function openFolder(file) {
        Quickshell.execDetached(["xdg-open", file ? Format.parentDir(file) : downloadDir]);
    }

    function openLink(text) {
        if (Format.isWebLink(text))
            Quickshell.execDetached(["xdg-open", text]);
    }

    function copyText(text) {
        clipboardWriter.createObject(root, {
            "text": text
        }).running = true;
        ToastService.showInfo(I18n.trFor("quickShare", "Copied to clipboard"));
    }

    function indexOfTransfer(id) {
        for (let i = 0; i < transferModel.count; i++) {
            if (transferModel.get(i).transferId === id)
                return i;
        }
        return -1;
    }

    function removeTransfer(id) {
        const index = indexOfTransfer(id);
        if (index >= 0)
            transferModel.remove(index);
    }

    function clearFinished() {
        for (let i = transferModel.count - 1; i >= 0; i--) {
            if (Format.isFinal(transferModel.get(i).phase))
                transferModel.remove(i);
        }
    }

    function trimFinished() {
        let kept = 0;
        for (let i = 0; i < transferModel.count; i++) {
            if (!Format.isFinal(transferModel.get(i).phase))
                continue;
            kept++;
            if (kept > maxFinishedTransfers)
                transferModel.remove(i--);
        }
    }

    function updateSummary() {
        let waiting = 0;
        let active = 0;
        let done = 0;
        let total = 0;
        for (let i = 0; i < transferModel.count; i++) {
            const item = transferModel.get(i);
            if (Format.isFinal(item.phase))
                continue;
            if (item.phase === "waiting" && item.direction === "in") {
                waiting++;
                continue;
            }
            active++;
            done += item.done;
            total += item.total;
        }
        waitingCount = waiting;
        activeCount = active;
        activeProgress = total > 0 ? done / total : 0;
    }

    function handleTransfer(event) {
        const row = {
            "transferId": event.id,
            "direction": event.direction,
            "phase": event.phase,
            "route": event.route,
            "device": event.device,
            "deviceKind": event.device_kind,
            "pin": event.pin,
            "content": event.content,
            "filesJson": JSON.stringify(event.files),
            "text": event.text,
            "ssid": event.ssid,
            "total": event.total,
            "done": event.done
        };
        const index = indexOfTransfer(event.id);
        const previousPhase = index >= 0 ? transferModel.get(index).phase : "";
        if (index >= 0)
            transferModel.set(index, row);
        else
            transferModel.insert(0, row);

        if (event.phase !== previousPhase)
            handlePhaseChange(event);
        trimFinished();
        updateSummary();
    }

    function handlePhaseChange(event) {
        if (event.direction === "in" && event.phase === "waiting") {
            showRequestNotification(event);
            return;
        }
        closeRequestNotification(event.id);

        const device = event.device;
        switch (event.phase) {
        case "finished":
            if (event.direction === "in")
                showReceivedNotification(event);
            else
                ToastService.showInfo(I18n.trFor("quickShare", "Sent to %1").arg(device));
            break;
        case "rejected":
            if (event.direction === "in")
                removeTransfer(event.id);
            else
                ToastService.showWarning(I18n.trFor("quickShare", "%1 declined").arg(device));
            break;
        case "failed":
            ToastService.showError(event.direction === "out" ? I18n.trFor("quickShare", "Couldn't send to %1").arg(device) : I18n.trFor("quickShare", "Transfer from %1 didn't finish").arg(device));
            break;
        }
    }

    function describe(event) {
        switch (event.content) {
        case "text":
            return I18n.trFor("quickShare", "Text");
        case "url":
            return I18n.trFor("quickShare", "Link");
        case "wifi":
            return I18n.trFor("quickShare", "Wi-Fi network %1").arg(event.ssid);
        }
        const names = event.files.map(Format.baseName);
        const what = names.length === 1 ? names[0] : I18n.trFor("quickShare", "%1 files").arg(names.length);
        return event.total > 0 ? what + " · " + Format.bytes(event.total) : what;
    }

    function showRequestNotification(event) {
        const process = requestNotification.createObject(root, {
            "transferId": event.id,
            "summary": I18n.trFor("quickShare", "%1 wants to share").arg(event.device),
            "body": describe(event) + "\n" + I18n.trFor("quickShare", "PIN %1").arg(event.pin)
        });
        requestNotifications[event.id] = process;
        process.running = true;
    }

    function closeRequestNotification(id) {
        const process = requestNotifications[id];
        delete requestNotifications[id];
        process?.dismiss();
    }

    function closeAllRequestNotifications() {
        for (const id of Object.keys(requestNotifications))
            closeRequestNotification(id);
    }

    function showReceivedNotification(event) {
        const isLink = event.content === "url" && Format.isWebLink(event.text);
        const actions = event.content === "files" ? [["folder", I18n.trFor("quickShare", "Show in folder")]] : [["copy", I18n.trFor("quickShare", "Copy")]];
        if (isLink)
            actions.unshift(["link", I18n.trFor("quickShare", "Open link")]);
        receivedNotification.createObject(root, {
            "summary": I18n.trFor("quickShare", "Received from %1").arg(event.device),
            "body": event.content === "text" || event.content === "url" ? event.text.substring(0, 200) : describe(event),
            "actions": actions,
            "text": event.text,
            "firstFile": event.files[0] ?? ""
        }).running = true;
    }

    function handleEvent(line) {
        let event;
        try {
            event = JSON.parse(line);
        } catch (e) {
            console.warn("quickShare: unreadable helper output:", line);
            return;
        }
        switch (event.event) {
        case "ready":
            ready = true;
            problem = "";
            deviceName = event.name;
            port = event.port;
            // The setting may have changed while the helper was starting
            sendCommand({
                "cmd": "set_visible",
                "value": effectiveVisible
            });
            if (discovering)
                sendCommand({
                    "cmd": "discover",
                    "value": true
                });
            break;
        case "device":
            forgetDevice(event.id);
            deviceModel.append({
                "deviceId": event.id,
                "name": event.name,
                "kind": event.kind,
                "via": event.via
            });
            break;
        case "device_gone":
            forgetDevice(event.id);
            break;
        case "transfer":
            handleTransfer(event);
            break;
        case "wifi":
            handleWifi(event);
            break;
        case "error":
            ToastService.showError(I18n.trFor("quickShare", "Quick Share"), event.message);
            break;
        case "fatal":
            problem = event.message;
            break;
        }
    }

    function handleWifi(event) {
        wifiState = event.state;
        wifiDevice = event.device;
        switch (event.state) {
        case "away":
            ToastService.showInfo(I18n.trFor("quickShare", "Your Wi-Fi is paused while files go to %1").arg(event.device));
            break;
        case "back":
            ToastService.showInfo(I18n.trFor("quickShare", "Back on your usual Wi-Fi"));
            break;
        case "stuck":
            ToastService.showError(I18n.trFor("quickShare", "Couldn't get back on your Wi-Fi. Pick it again in the network settings."));
            break;
        }
    }

    function forgetDevice(id) {
        for (let i = deviceModel.count - 1; i >= 0; i--) {
            if (deviceModel.get(i).deviceId === id)
                deviceModel.remove(i);
        }
    }

    function handleHelperExit(exitCode) {
        ready = false;
        wifiState = "";
        deviceModel.clear();
        closeAllRequestNotifications();
        for (let i = 0; i < transferModel.count; i++) {
            if (!Format.isFinal(transferModel.get(i).phase))
                transferModel.setProperty(i, "phase", "failed");
        }
        updateSummary();

        if (helperArgsKey !== runningArgsKey) {
            restartTimer.restart();
            return;
        }
        if (!problem)
            problem = I18n.trFor("quickShare", "The helper stopped unexpectedly (exit code %1)").arg(exitCode);
    }

    Timer {
        interval: 1000
        repeat: true
        running: root.receiving
        onTriggered: root.updateReceiveCountdown()
    }

    // Settings arrive one by one and changing them mid-transfer would cut it off, so restarts are debounced and deferred.
    Timer {
        id: restartTimer
        interval: 300
        onTriggered: {
            if (root.busy || root.helperArgsKey === root.runningArgsKey)
                return;
            if (helper.running) {
                helper.running = false;
                return;
            }
            root.problem = "";
            root.runningArgsKey = root.helperArgsKey;
            const args = [PluginService.getPluginPath("quickShare") + "/bin/quickshare-helper"].concat(root.helperArgs);
            if (!root.effectiveVisible)
                args.push("--hidden");
            helper.command = args;
            helper.running = true;
        }
    }

    // A widget that isn't on the bar is created on demand and needs a moment to register.
    Timer {
        id: onDemandOpenTimer
        interval: 300
        onTriggered: BarWidgetService.triggerWidgetPopout("quickShare")
    }

    Process {
        id: helper
        stdinEnabled: true
        stdout: SplitParser {
            onRead: line => root.handleEvent(line)
        }
        stderr: SplitParser {
            onRead: line => console.warn("quickShare helper:", line)
        }
        onExited: exitCode => root.handleHelperExit(exitCode)
    }

    Component {
        id: requestNotification

        ShareNotification {
            property string transferId: ""

            urgency: "critical"
            actions: [["accept", I18n.trFor("quickShare", "Accept")], ["decline", I18n.trFor("quickShare", "Decline")]]
            onChosen: action => {
                if (action === "accept")
                    root.accept(transferId);
                else if (action === "decline")
                    root.reject(transferId);
            }
        }
    }

    Component {
        id: receivedNotification

        ShareNotification {
            property string text: ""
            property string firstFile: ""

            onChosen: action => {
                switch (action) {
                case "folder":
                    root.openFolder(firstFile);
                    break;
                case "link":
                    root.openLink(text);
                    break;
                case "copy":
                    root.copyText(text);
                    break;
                }
            }
        }
    }

    Component {
        id: clipboardWriter

        Process {
            property string text: ""

            command: [Proc.dmsBin, "cl", "copy"]
            stdinEnabled: true
            onStarted: {
                write(text);
                stdinEnabled = false;
            }
            onExited: destroy()
        }
    }

    FileBrowserModal {
        id: filePicker
        browserTitle: I18n.trFor("quickShare", "Choose files to share")
        browserType: "quickShare"
        multiple: true
        onAccepted: paths => {
            if (root.stageFiles(paths))
                root.openPopout();
        }
    }

    IpcHandler {
        target: "quickShare"

        function send(path: string): string {
            if (!root.stageFiles(path.split("\n")))
                return "ERROR: give an absolute file path";
            root.openPopout();
            return "OK";
        }

        function sendText(text: string): string {
            if (!root.stageText(text))
                return "ERROR: nothing to send";
            root.openPopout();
            return "OK";
        }

        function receive(state: string): string {
            if (!["on", "off", "toggle"].includes(state))
                return "ERROR: use on, off or toggle";
            if (state === "off" || (state === "toggle" && root.receiving)) {
                root.stopReceiving();
                return "off";
            }
            root.startReceiving();
            root.openPopout();
            return "on";
        }

        function visible(state: string): string {
            if (!["on", "off", "toggle"].includes(state))
                return "ERROR: use on, off or toggle";
            root.setVisible(state === "toggle" ? !root.wantVisible : state === "on");
            return root.wantVisible ? "visible" : "hidden";
        }

        function status(): string {
            return JSON.stringify({
                "ready": root.ready,
                "problem": root.problem,
                "name": root.deviceName,
                "port": root.port,
                "visible": root.effectiveVisible,
                "receiveSecondsLeft": root.receiveSecondsLeft,
                "wifi": root.wifiState,
                "waiting": root.waitingCount,
                "active": root.activeCount
            });
        }
    }
}
