import QtQuick
import qs.Common
import qs.DCommon.Widgets
import "./Format.js" as Format

StyledRect {
    id: root

    required property var daemon
    required property string transferId
    required property string direction
    required property string phase
    required property string route
    required property string device
    required property string deviceKind
    required property string pin
    required property string content
    required property string filesJson
    required property string text
    required property string ssid
    required property real total
    required property real done
    required property real speed
    required property string hardware

    readonly property var files: JSON.parse(filesJson)
    readonly property bool incoming: direction === "in"
    readonly property bool isFinal: Format.isFinal(phase)
    readonly property bool needsAnswer: incoming && phase === "waiting"
    readonly property bool received: incoming && phase === "finished"
    readonly property bool isLink: content === "url" && Format.isWebLink(text)

    readonly property bool isPreparing: phase === "connecting" || isChangingNetwork
    readonly property bool isJoining: route === "joining_network" || route === "joining_slow_network"
    readonly property bool isChangingNetwork: phase === "active" && (route === "asking_for_network" || route === "making_network" || isJoining)
    property bool onSlowBand: false
    readonly property bool canSendAgain: !incoming && isFinal && phase !== "finished"
    readonly property string speedText: {
        if (speed <= 0 || done >= total)
            return "";
        return " · " + I18n.trFor("quickShare", "%1/s, %2 left").arg(Format.bytes(speed)).arg(Format.duration((total - done) / speed));
    }
    readonly property string progressText: I18n.trFor("quickShare", "%1 of %2").arg(Format.bytes(done)).arg(Format.bytes(total))
    readonly property string routeText: {
        switch (route) {
        case "own_network":
            return " · " + I18n.trFor("quickShare", "direct Wi-Fi");
        case "bluetooth":
            return " · " + I18n.trFor("quickShare", "Bluetooth");
        case "bluetooth_only":
            return " · " + I18n.trFor("quickShare", "Bluetooth, this is slow");
        default:
            return "";
        }
    }

    readonly property string status: {
        switch (phase) {
        case "connecting":
            return route === "bluetooth" ? I18n.trFor("quickShare", "Connecting over Bluetooth…") : I18n.trFor("quickShare", "Connecting…");
        case "waiting":
            return incoming ? I18n.trFor("quickShare", "Wants to share with you") : I18n.trFor("quickShare", "Waiting for them to accept");
        case "active":
            if (route === "asking_for_network")
                return I18n.trFor("quickShare", "Asking for a direct Wi-Fi connection…");
            if (route === "making_network")
                return I18n.trFor("quickShare", "Making a Wi-Fi network for them…");
            if (isJoining)
                return I18n.trFor("quickShare", "Switching to its Wi-Fi…");
            return progressText + (speedText || routeText);
        case "finished":
            return incoming ? I18n.trFor("quickShare", "Received") : I18n.trFor("quickShare", "Sent");
        case "rejected":
            return I18n.trFor("quickShare", "Declined");
        case "cancelled":
            return I18n.trFor("quickShare", "Cancelled");
        default:
            return I18n.trFor("quickShare", "Stopped before it finished");
        }
    }

    readonly property string bubbleMood: {
        if (phase === "finished")
            return "done";
        if (isFinal)
            return "failed";
        return phase === "active" || phase === "connecting" ? "working" : "idle";
    }
    readonly property string summary: {
        switch (content) {
        case "files":
            const names = files.length === 1 ? Format.baseName(files[0]) : I18n.trFor("quickShare", "%1 files").arg(files.length);
            return names + (total > 0 && phase !== "active" ? " · " + Format.bytes(total).replace(" ", "\u00a0") : "");
        case "wifi":
            return I18n.trFor("quickShare", "Wi-Fi network %1").arg(ssid);
        default:
            return text;
        }
    }

    function noteSlowBand() {
        if (route === "joining_slow_network")
            onSlowBand = true;
    }

    onRouteChanged: noteSlowBand()
    Component.onCompleted: noteSlowBand()

    implicitHeight: column.implicitHeight + Theme.spacingL * 2
    radius: Theme.cornerRadiusXL
    color: Theme.cardSurface

    Column {
        id: column
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: Theme.spacingL
        spacing: Theme.spacingM

        Item {
            width: parent.width
            height: Math.max(icon.height, labels.implicitHeight, corner.height)

            DeviceBubble {
                id: icon
                anchors.verticalCenter: parent.verticalCenter
                size: 52
                kind: root.deviceKind
                mood: root.bubbleMood
                progress: root.isPreparing || root.total <= 0 ? -1 : root.done / root.total
                highlighted: root.needsAnswer
            }

            Column {
                id: labels
                anchors.left: icon.right
                anchors.leftMargin: Theme.spacingM
                anchors.right: corner.left
                anchors.rightMargin: Theme.spacingS
                anchors.verticalCenter: parent.verticalCenter

                StyledText {
                    width: parent.width
                    text: root.device
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    font.pixelSize: Theme.fontSizeMedium
                    font.weight: Font.Medium
                    color: Theme.surfaceText
                }

                StyledText {
                    width: parent.width
                    text: root.status
                    elide: Text.ElideRight
                    font.pixelSize: Theme.fontSizeSmall
                    color: Theme.surfaceVariantText
                }
            }

            Item {
                id: corner
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                width: Math.max(pinLabel.visible ? pinLabel.implicitWidth : 0, closeButton.visible ? closeButton.width : 0)
                height: Math.max(pinLabel.implicitHeight, closeButton.height)

                StyledText {
                    id: pinLabel
                    anchors.centerIn: parent
                    visible: root.phase === "waiting" && root.pin !== ""
                    text: I18n.trFor("quickShare", "PIN %1").arg(root.pin)
                    font.pixelSize: Theme.fontSizeMedium
                    font.weight: Font.Medium
                    color: Theme.primary
                }

                DActionButton {
                    id: closeButton
                    anchors.centerIn: parent
                    visible: root.isFinal || root.phase === "active"
                    iconName: "close"
                    tooltipText: root.isFinal ? I18n.trFor("quickShare", "Remove from list") : I18n.trFor("quickShare", "Cancel")
                    onClicked: root.isFinal ? root.daemon.removeTransfer(root.transferId) : root.daemon.cancel(root.transferId)
                }
            }
        }

        StyledText {
            width: parent.width
            visible: root.needsAnswer
            text: I18n.trFor("quickShare", "Accept request?")
            font.pixelSize: Theme.fontSizeXLarge
            font.weight: Font.Medium
            color: Theme.surfaceText
        }

        StyledRect {
            width: parent.width
            height: Math.max(preview.visible ? preview.height : 0, summaryText.implicitHeight) + Theme.spacingS * 2
            visible: root.summary !== ""
            radius: Theme.cornerRadiusL
            color: Theme.surfaceContainerHigh

            FilePreviews {
                id: preview
                anchors.left: parent.left
                anchors.leftMargin: Theme.spacingS
                anchors.verticalCenter: parent.verticalCenter
                width: tileSize
                visible: root.content === "files" && root.files.length > 0
                tileSize: 52
                files: root.files.slice(0, 1)
                showPictures: !root.incoming || root.phase === "finished"
            }

            StyledText {
                id: summaryText
                anchors.left: preview.visible ? preview.right : parent.left
                anchors.right: parent.right
                anchors.leftMargin: Theme.spacingM
                anchors.rightMargin: Theme.spacingM
                anchors.verticalCenter: parent.verticalCenter
                text: root.summary
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                font.pixelSize: Theme.fontSizeMedium
                color: Theme.surfaceText
            }
        }

        StyledText {
            width: parent.width
            visible: root.onSlowBand && root.phase === "active"
            text: I18n.trFor("quickShare", "Slow connection. Next time, turn on Location on %1 to make it much faster.").arg(root.device)
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            font.pixelSize: Theme.fontSizeSmall
            color: Theme.surfaceVariantText
        }

        Item {
            width: parent.width
            height: Math.max(alwaysLabel.implicitHeight, alwaysToggle.height)
            visible: root.needsAnswer && root.hardware !== "" && root.content !== "wifi"

            StyledText {
                id: alwaysLabel
                anchors.left: parent.left
                anchors.right: alwaysToggle.left
                anchors.rightMargin: Theme.spacingM
                anchors.verticalCenter: parent.verticalCenter
                text: I18n.trFor("quickShare", "Always accept from this device on this network")
                wrapMode: Text.WordWrap
                font.pixelSize: Theme.fontSizeSmall
                color: Theme.surfaceVariantText
            }

            DToggle {
                id: alwaysToggle
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                checked: false
                Accessible.name: alwaysLabel.text
                onToggled: value => checked = value
            }
        }

        Row {
            anchors.right: parent.right
            spacing: Theme.spacingS
            visible: root.needsAnswer || root.received || root.canSendAgain || (root.phase === "waiting" && !root.incoming)

            DButton {
                visible: root.phase === "waiting" && !root.incoming
                variant: "outlined"
                text: I18n.trFor("quickShare", "Cancel")
                onClicked: root.daemon.cancel(root.transferId)
            }

            DButton {
                visible: root.needsAnswer
                variant: "outlined"
                text: I18n.trFor("quickShare", "Decline")
                onClicked: root.daemon.reject(root.transferId)
            }

            DButton {
                visible: root.needsAnswer
                text: I18n.trFor("quickShare", "Accept")
                onClicked: alwaysToggle.checked ? root.daemon.alwaysAccept(root.transferId) : root.daemon.accept(root.transferId)
            }

            DButton {
                visible: root.canSendAgain
                variant: "tonal"
                text: I18n.trFor("quickShare", "Try again")
                onClicked: root.daemon.stageAgain(root.transferId, root.content, root.files, root.text)
            }

            DButton {
                visible: root.received && root.content === "files"
                text: I18n.trFor("quickShare", "Show in folder")
                onClicked: root.daemon.openFolder(root.files[0])
            }

            DButton {
                visible: root.received && root.content !== "files" && root.text !== ""
                variant: root.isLink ? "text" : "tonal"
                text: root.content === "wifi" ? I18n.trFor("quickShare", "Copy password") : I18n.trFor("quickShare", "Copy")
                onClicked: root.daemon.copyText(root.text)
            }

            DButton {
                visible: root.received && root.isLink
                variant: "tonal"
                text: I18n.trFor("quickShare", "Open link")
                onClicked: root.daemon.openLink(root.text)
            }
        }
    }
}
