import QtQuick
import qs.Common
import qs.DCommon.Widgets
import qs.Modules.Plugins
import "./receive"
import "./Format.js" as Format

PopoutComponent {
    id: root

    required property var daemon

    readonly property bool isOpen: parentPopout?.shouldBeVisible ?? false
    property bool counted: false

    function syncOpenCount() {
        const open = isOpen && !!daemon;
        if (open === counted)
            return;
        counted = open;
        if (daemon)
            daemon.openPopouts += open ? 1 : -1;
    }

    headerText: I18n.trFor("quickShare", "Quick Share")
    detailsText: {
        if (!daemon || daemon.problem)
            return "";
        if (!daemon.ready)
            return I18n.trFor("quickShare", "Starting…");
        return daemon.effectiveVisible ? I18n.trFor("quickShare", "Nearby devices see this computer as “%1”").arg(daemon.deviceName) : I18n.trFor("quickShare", "Receiving is off. Press Receive to turn it on for 10 minutes.");
    }
    spacing: Theme.spacingS

    onIsOpenChanged: syncOpenCount()
    onDaemonChanged: syncOpenCount()
    Component.onCompleted: syncOpenCount()
    Component.onDestruction: {
        if (counted && daemon)
            daemon.openPopouts--;
    }

    headerActions: Component {
        DToggle {
            checked: root.daemon?.wantVisible ?? false
            enabled: !!root.daemon
            Accessible.name: I18n.trFor("quickShare", "Visible to nearby devices")
            onToggled: checked => root.daemon.setVisible(checked)
        }
    }

    Loader {
        width: parent.width
        active: !!root.daemon
        visible: active
        sourceComponent: Column {
            spacing: Theme.spacingM

            StyledRect {
                width: parent.width
                height: problemColumn.implicitHeight + Theme.spacingM * 2
                visible: root.daemon.problem !== ""
                radius: Theme.cornerRadiusXL
                color: Theme.errorContainer

                Column {
                    id: problemColumn
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.margins: Theme.spacingM
                    spacing: Theme.spacingS

                    StyledText {
                        width: parent.width
                        text: root.daemon.problem
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        font.pixelSize: Theme.fontSizeMedium
                        color: Theme.surfaceText
                    }

                    StyledText {
                        width: parent.width
                        visible: root.daemon.problem.includes("listen on port")
                        text: I18n.trFor("quickShare", "Another app, such as Packet, may be using this port. Close it, or pick another port in the plugin settings.")
                        wrapMode: Text.WordWrap
                        font.pixelSize: Theme.fontSizeSmall
                        color: Theme.surfaceText
                    }

                    DButton {
                        anchors.right: parent.right
                        variant: "tonal"
                        text: I18n.trFor("quickShare", "Try again")
                        onClicked: root.daemon.retry()
                    }
                }
            }

            StyledRect {
                width: parent.width
                height: wifiRow.implicitHeight + Theme.spacingM * 2
                visible: root.daemon.wifiBorrowed
                radius: Theme.cornerRadiusXL
                color: Theme.cardSurface

                Row {
                    id: wifiRow
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.margins: Theme.spacingM
                    spacing: Theme.spacingM

                    DIcon {
                        id: wifiIcon
                        anchors.verticalCenter: parent.verticalCenter
                        name: root.daemon.wifiState === "returning" ? "wifi_find" : "wifi_off"
                        size: Theme.iconSize
                        color: Theme.primary
                    }

                    StyledText {
                        width: parent.width - wifiIcon.width - parent.spacing
                        anchors.verticalCenter: parent.verticalCenter
                        text: root.daemon.wifiState === "returning" ? I18n.trFor("quickShare", "Going back to your usual Wi-Fi…") : I18n.trFor("quickShare", "Your Wi-Fi is paused while this computer is connected straight to %1. It comes back by itself.").arg(root.daemon.wifiDevice)
                        textFormat: Text.PlainText
                        wrapMode: Text.WordWrap
                        font.pixelSize: Theme.fontSizeSmall
                        color: Theme.surfaceText
                    }
                }
            }

            DFlickable {
                id: transferList
                readonly property bool isScrollable: contentHeight > height
                readonly property bool isAtEnd: contentY + height >= contentHeight - Theme.spacingL

                width: parent.width
                height: Math.min(contentHeight, 400)
                contentHeight: transferColumn.implicitHeight
                visible: root.daemon.transfers.count > 0 && !root.daemon.showHistory
                clip: true

                Column {
                    id: transferColumn
                    width: parent.width
                    spacing: Theme.spacingS

                    Repeater {
                        model: root.daemon.transfers

                        TransferCard {
                            width: transferColumn.width
                            visible: !Format.isFinal(phase)
                            daemon: root.daemon
                        }
                    }

                    RecentTransfers {
                        width: parent.width
                        visible: root.daemon.finishedCount > 0 && root.daemon.waitingCount === 0
                        daemon: root.daemon
                    }
                }

                NumberAnimation {
                    id: scrolling
                    target: transferList
                    property: "contentY"
                    duration: Theme.reduceMotion ? 0 : 250
                    easing.type: Easing.OutCubic
                }
            }

            DActionButton {
                anchors.horizontalCenter: parent.horizontalCenter
                visible: transferList.visible && transferList.isScrollable
                iconName: transferList.isAtEnd ? "keyboard_arrow_up" : "keyboard_arrow_down"
                tooltipText: transferList.isAtEnd ? I18n.trFor("quickShare", "Back to the top") : I18n.trFor("quickShare", "Show more")
                onClicked: {
                    const end = transferList.contentHeight - transferList.height;
                    scrolling.to = transferList.isAtEnd ? 0 : Math.min(transferList.contentY + transferList.height * 0.8, end);
                    scrolling.restart();
                }
            }

            ReceivePanel {
                width: parent.width
                visible: root.daemon.ready && root.daemon.receiving && !root.daemon.showHistory
                live: root.isOpen
                daemon: root.daemon
            }

            SendPanel {
                width: parent.width
                visible: root.daemon.ready && !root.daemon.receiving && !root.daemon.showHistory
                daemon: root.daemon
            }

            HistoryPanel {
                width: parent.width
                visible: root.daemon.ready && root.daemon.showHistory
                daemon: root.daemon
            }

            ModeBar {
                width: parent.width
                visible: root.daemon.ready
                daemon: root.daemon
            }
        }
    }
}
