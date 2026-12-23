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

    // What the service calls each setting, by the name it has here
    readonly property var settingNames: ({
            "visible": "visible",
            "deviceName": "name",
            "downloadDir": "download_dir",
            "port": "port",
            "interfaces": "interfaces",
            "useBluetooth": "bluetooth",
            "keepHistory": "history"
        })
    property var serviceSettings: null
    readonly property var trustedDevices: serviceSettings?.trusted ?? []

    property bool showHistory: false
    property int historyRevision: 0
    property var history: []
    readonly property bool wantVisible: serviceSettings?.visible ?? false

    property bool ready: false
    property string deviceName: ""
    property int port: 0
    property bool effectiveVisible: false
    property string problem: ""

    property alias transfers: transferModel
    property alias devices: deviceModel
    property int waitingCount: 0
    property int activeCount: 0
    property int finishedCount: 0
    property real activeProgress: 0

    property double receiveUntil: 0
    property int receiveSecondsLeft: 0
    readonly property bool receiving: wantVisible || receiveSecondsLeft > 0
    readonly property bool receivingForNow: receiving && !wantVisible
    property bool receiveChosen: false
    readonly property bool showReceive: receiveChosen && !showHistory

    // "away" and "returning" while a transfer has moved this computer's Wi-Fi to another device's network
    property string wifiState: ""
    property string wifiDevice: ""
    readonly property bool wifiBorrowed: wifiState === "away" || wifiState === "returning"

    property var stagedFiles: []
    property string stagedText: ""
    readonly property bool hasStaged: stagedFiles.length > 0 || stagedText !== ""

    property int openPopouts: 0
    readonly property bool discovering: ready && hasStaged && openPopouts > 0

    // Until this is set, the settings from before the service existed are still to be handed over
    readonly property bool settingsHandedOver: pluginData.settingsHandedOver ?? false

    ListModel {
        id: transferModel
    }

    ListModel {
        id: deviceModel
    }

    onPluginDataChanged: settingsTimer.restart()
    onShowHistoryChanged: {
        if (showHistory)
            request("history");
    }
    onHistoryRevisionChanged: {
        if (showHistory)
            request("history");
    }
    onOpenPopoutsChanged: {
        if (openPopouts > 0) {
            receiveChosen = receivingForNow && !hasStaged;
            return;
        }
        showHistory = false;
        if (receivingForNow)
            startReceiving();
    }
    onReceivingForNowChanged: {
        if (receivingForNow && openPopouts > 0 && !hasStaged)
            receiveChosen = true;
    }
    onDiscoveringChanged: {
        deviceModel.clear();
        request("set_discovering", {
            "value": discovering
        });
    }
    Component.onCompleted: connection.running = true

    function request(name, details) {
        if (connection.running)
            connection.write(JSON.stringify(Object.assign({
                "cmd": name
            }, details)) + "\n");
    }

    function setVisible(value) {
        request("change_settings", {
            "settings": {
                "visible": value
            }
        });
    }

    // It turns itself off after 10 minutes, counted from the last time this was asked
    function startReceiving() {
        request("set_receiving", {
            "value": true
        });
    }

    function stopReceiving() {
        receiveUntil = 0;
        updateReceiveCountdown();
        if (wantVisible)
            setVisible(false);
        else
            request("set_receiving", {
                "value": false
            });
    }

    function setReceiving(value) {
        if (value)
            startReceiving();
        else
            stopReceiving();
    }

    function updateReceiveCountdown() {
        receiveSecondsLeft = Math.max(0, Math.ceil(receiveUntil - Date.now() / 1000));
    }

    function retry() {
        problem = "";
        if (connection.running)
            request("retry");
        else
            connection.running = true;
    }

    function accept(id) {
        request("accept", {
            "id": id
        });
    }

    function alwaysAccept(id) {
        request("always_accept", {
            "id": id
        });
    }

    function stopTrusting(hardware) {
        request("change_settings", {
            "settings": {
                "trusted": trustedDevices.filter(it => it.hardware !== hardware)
            }
        });
    }

    function removeFromHistory(id) {
        request("remove_from_history", {
            "id": id
        });
    }

    function clearHistory() {
        request("clear_history");
    }

    // The device is picked again, because someone else may be using its name by now
    function stageAgain(id, content, files, text) {
        const isReady = content === "files" ? stageFiles(files) : stageText(text);
        if (isReady)
            removeTransfer(id);
    }

    function reject(id) {
        request("reject", {
            "id": id
        });
    }

    function cancel(id) {
        request("cancel", {
            "id": id
        });
    }

    function removeTransfer(id) {
        request("remove", {
            "id": id
        });
    }

    function removeFinished() {
        const finished = [];
        for (let i = 0; i < transferModel.count; i++) {
            const transfer = transferModel.get(i);
            if (Format.isFinal(transfer.phase))
                finished.push(transfer.transferId);
        }
        finished.forEach(removeTransfer);
    }

    function stageFiles(urlsOrPaths) {
        const isNew = path => path !== "" && !stagedFiles.some(it => Format.withoutSlash(it) === path);
        const given = Array.from(urlsOrPaths, it => Format.withoutSlash(Format.toLocalPath(it))).filter(path => path !== "");
        const paths = Array.from(new Set(given)).filter(isNew);
        if (given.length === 0)
            return false;
        receiveChosen = false;
        stagedText = "";
        stagedFiles = stagedFiles.concat(paths);
        if (paths.length > 0)
            markFolders(paths);
        return true;
    }

    function markFolders(paths) {
        Proc.runCommand(null, ["find", "-L"].concat(paths, ["-maxdepth", "0", "-type", "d"]), stdout => {
            const folders = (stdout || "").split("\n");
            stagedFiles = stagedFiles.map(it => folders.includes(it) ? it + "/" : it);
        });
    }

    function describeFiles(files) {
        if (files.length === 1)
            return Format.baseName(files[0]);
        const text = files.some(Format.isFolder) ? I18n.trFor("quickShare", "%1 items") : I18n.trFor("quickShare", "%1 files");
        return text.arg(files.length);
    }

    function stageText(text) {
        if (!text.trim())
            return false;
        receiveChosen = false;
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
            const lines = (stdout || "").trim().split(/\r?\n/);
            if (exitCode === 0 && lines.every(it => it.startsWith("file:///")) && root.stageFiles(lines))
                return;
            if (exitCode !== 0 || !root.stageText(stdout || ""))
                ToastService.showWarning(I18n.trFor("quickShare", "There's no text in the clipboard"));
        });
    }

    function chooseFiles() {
        filePicker.open();
    }

    function chooseFolder() {
        folderPicker.open();
    }

    function sendStagedTo(deviceId) {
        if (!hasStaged)
            return;
        if (stagedFiles.length > 0)
            request("send_files", {
                "device": deviceId,
                "files": stagedFiles
            });
        else
            request("send_text", {
                "device": deviceId,
                "text": stagedText
            });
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
        Quickshell.execDetached(["xdg-open", Format.parentDir(file)]);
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

    // Changes rows in place, so that cards keep their state and animations
    function updateModel(model, key, rows) {
        const wanted = new Set(rows.map(row => row[key]));
        for (let i = model.count - 1; i >= 0; i--) {
            if (!wanted.has(model.get(i)[key]))
                model.remove(i);
        }
        rows.forEach((row, index) => {
            let current = index;
            while (current < model.count && model.get(current)[key] !== row[key])
                current++;
            if (current === model.count) {
                model.insert(index, row);
                return;
            }
            if (current !== index)
                model.move(current, index, 1);
            model.set(index, row);
        });
    }

    function handleLine(line) {
        let event;
        try {
            event = JSON.parse(line);
        } catch (e) {
            console.warn("quickShare: unreadable output:", line);
            return;
        }
        switch (event.event) {
        case "state":
            handleState(event);
            break;
        case "message":
            handleMessage(event);
            break;
        case "history":
            history = event.entries;
            break;
        case "error":
            ToastService.showError(I18n.trFor("quickShare", "Quick Share"), event.text);
            break;
        case "stopped":
            forgetState();
            problem = I18n.trFor("quickShare", "The Quick Share service isn't running.");
            break;
        }
    }

    function handleState(state) {
        problem = state.problem;
        ready = state.ready;
        deviceName = state.name;
        port = state.port;
        effectiveVisible = state.visible;
        receiveUntil = state.receive_until;
        updateReceiveCountdown();
        historyRevision = state.history_revision;
        wifiState = state.wifi?.state ?? "";
        wifiDevice = state.wifi?.device ?? "";
        waitingCount = state.waiting;
        activeCount = state.active;
        finishedCount = state.transfers.filter(it => Format.isFinal(it.phase)).length;
        activeProgress = state.progress;
        updateModel(transferModel, "transferId", state.transfers.map(it => ({
                    "transferId": it.id,
                    "direction": it.direction,
                    "phase": it.phase,
                    "route": it.route,
                    "device": it.device,
                    "deviceKind": it.device_kind,
                    "pin": it.pin,
                    "content": it.content,
                    "filesJson": JSON.stringify(it.files),
                    "text": it.text,
                    "ssid": it.ssid,
                    "total": it.total,
                    "done": it.done,
                    "speed": it.speed,
                    "hardware": it.hardware
                })));
        updateModel(deviceModel, "deviceId", state.devices.map(it => ({
                    "deviceId": it.id,
                    "name": it.name,
                    "kind": it.kind,
                    "via": it.via
                })));
        handleSettings(state.settings);
    }

    function forgetState() {
        ready = false;
        effectiveVisible = false;
        receiveUntil = 0;
        updateReceiveCountdown();
        wifiState = "";
        waitingCount = 0;
        activeCount = 0;
        finishedCount = 0;
        activeProgress = 0;
        transferModel.clear();
        deviceModel.clear();
    }

    function handleSettings(settings) {
        const isNew = JSON.stringify(settings) !== JSON.stringify(serviceSettings);
        serviceSettings = settings;
        if (!settingsHandedOver)
            settingsTimer.restart();
        else if (isNew && !settingsTimer.running)
            showServiceSettings();
    }

    // The settings page keeps its own copy, so it has to follow changes made elsewhere.
    function showServiceSettings() {
        for (const [here, there] of Object.entries(settingNames)) {
            const value = there === "port" ? String(serviceSettings.port) : serviceSettings[there];
            if ((pluginData[here] ?? defaultOf(here)) !== value)
                PluginService.savePluginData("quickShare", here, value);
        }
        // These came from the service, so sending them back could only undo a newer change
        settingsTimer.stop();
    }

    function defaultOf(setting) {
        return ({
                "visible": false,
                "port": "9300",
                "useBluetooth": true,
                "keepHistory": true
            })[setting] ?? "";
    }

    function sendSettings() {
        if (!serviceSettings)
            return;
        const changes = {};
        for (const [here, there] of Object.entries(settingNames)) {
            // Ones that were never set here say nothing about what the service should use
            if (!settingsHandedOver && pluginData[here] === undefined)
                continue;
            let value = pluginData[here] ?? defaultOf(here);
            if (there === "port")
                value = /^\d+$/.test(String(value).trim()) ? Number(value) : value;
            if (value !== serviceSettings[there])
                changes[there] = value;
        }
        if (Object.keys(changes).length > 0)
            request("change_settings", {
                "settings": changes
            });
        if (!settingsHandedOver)
            PluginService.savePluginData("quickShare", "settingsHandedOver", true);
    }

    function handleMessage(message) {
        const device = message.device;
        switch (message.kind) {
        case "sent":
            ToastService.showInfo(I18n.trFor("quickShare", "Sent to %1").arg(device));
            break;
        case "declined":
            ToastService.showWarning(I18n.trFor("quickShare", "%1 declined").arg(device));
            break;
        case "send_failed":
            ToastService.showError(I18n.trFor("quickShare", "Couldn't send to %1").arg(device));
            break;
        case "receive_failed":
            ToastService.showError(I18n.trFor("quickShare", "Transfer from %1 didn't finish").arg(device));
            break;
        case "wifi_away":
            ToastService.showInfo(I18n.trFor("quickShare", "Your Wi-Fi is paused while you share with %1").arg(device));
            break;
        case "wifi_back":
            ToastService.showInfo(I18n.trFor("quickShare", "Back on your usual Wi-Fi"));
            break;
        case "wifi_stuck":
            ToastService.showError(I18n.trFor("quickShare", "Couldn't get back on your Wi-Fi. Pick it again in the network settings."));
            break;
        default:
            ToastService.showError(I18n.trFor("quickShare", "Quick Share"), message.text);
        }
    }

    Timer {
        interval: 1000
        repeat: true
        running: root.receivingForNow
        onTriggered: root.updateReceiveCountdown()
    }

    // Stays on while a popout is open
    Timer {
        interval: 5 * 60 * 1000
        running: root.receivingForNow && root.openPopouts > 0
        repeat: true
        triggeredOnStart: true
        onTriggered: root.startReceiving()
    }

    // Text settings are saved with every key press
    Timer {
        id: settingsTimer
        interval: 600
        onTriggered: root.sendSettings()
    }

    Timer {
        id: reconnectTimer
        interval: 5000
        onTriggered: connection.running = true
    }

    // A widget that isn't on the bar is created on demand and needs a moment to register.
    Timer {
        id: onDemandOpenTimer
        interval: 300
        onTriggered: BarWidgetService.triggerWidgetPopout("quickShare")
    }

    // Also starts the service. ~/.local/bin is often missing from the PATH that shells are started with.
    Process {
        id: connection
        command: ["sh", "-c", 'PATH="$PATH:$HOME/.local/bin"; exec qshare connect']
        stdinEnabled: true
        stdout: SplitParser {
            onRead: line => root.handleLine(line)
        }
        stderr: SplitParser {
            onRead: line => console.warn("quickShare:", line)
        }
        onStarted: {
            root.request("shows_messages", {
                "value": true
            });
            root.request("set_discovering", {
                "value": root.discovering
            });
        }
        onExited: exitCode => {
            root.forgetState();
            root.problem = exitCode === 127 ? I18n.trFor("quickShare", "qshare isn't installed.") : I18n.trFor("quickShare", "Lost the connection to the Quick Share service.");
            reconnectTimer.restart();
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

    FileBrowserModal {
        id: folderPicker
        browserTitle: I18n.trFor("quickShare", "Choose a folder to share")
        browserType: "quickShare"
        mode: "openFolder"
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
