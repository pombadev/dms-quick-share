import QtQuick
import qs.Common
import qs.Modules.Plugins
import qs.Services
import "./components"

PluginComponent {
    id: root

    readonly property var daemon: PluginService.pluginDaemonInstances["quickShare"] ?? null
    readonly property bool sharing: (daemon?.activeCount ?? 0) > 0
    readonly property bool asking: (daemon?.waitingCount ?? 0) > 0
    readonly property bool receiving: daemon?.receivingForNow ?? false
    readonly property bool available: (daemon?.ready ?? false) && daemon.effectiveVisible

    readonly property string progressText: sharing && daemon.activeProgress > 0 ? Math.floor(daemon.activeProgress * 100) + "%" : ""

    readonly property string statusText: {
        if (!daemon || (!daemon.ready && !daemon.problem))
            return I18n.trFor("quickShare", "Starting…");
        if (daemon.problem)
            return I18n.trFor("quickShare", "Not running");
        if (asking)
            return I18n.trFor("quickShare", "Someone wants to share");
        if (daemon.wifiBorrowed)
            return I18n.trFor("quickShare", "Wi-Fi paused") + (progressText ? " · " + progressText : "");
        if (sharing)
            return I18n.trFor("quickShare", "Sharing…") + (progressText ? " " + progressText : "");
        if (receiving)
            return I18n.trFor("quickShare", "Ready to receive");
        return daemon.wantVisible ? I18n.trFor("quickShare", "Visible") : I18n.trFor("quickShare", "Hidden");
    }

    layerNamespacePlugin: "quick-share"

    pillIcon: daemon?.problem ? "error" : asking ? "download" : receiving ? "wifi_tethering" : daemon?.wifiBorrowed ? "wifi_off" : "share"
    pillText: progressText
    pillActive: asking || sharing || receiving || (daemon?.wifiBorrowed ?? false)
    pillIconColor: daemon?.problem ? Theme.error : pillActive ? Theme.widgetActiveIconColor : available ? Theme.widgetIconColor : Theme.withAlpha(Theme.widgetIconColor, 0.5)
    pillDropAction: drop => {
        if (!root.daemon || !drop.hasUrls || !root.daemon.stageFiles(drop.urls))
            return;
        drop.accept();
        root.daemon.openPopout();
    }

    popoutWidth: 380
    popoutContent: Component {
        SharePopout {
            daemon: root.daemon
        }
    }

    ccWidgetIcon: "share"
    ccWidgetPrimaryText: I18n.trFor("quickShare", "Quick Share")
    ccWidgetSecondaryText: statusText
    ccWidgetIsActive: available
    onCcWidgetToggled: root.daemon?.setReceiving(!root.daemon.receiving)
}
