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
    required property string device
    required property string deviceKind
    required property string pin
    required property string content
    required property string filesJson
    required property string text
    required property string ssid
    required property real total
    required property real done

    readonly property var files: JSON.parse(filesJson)
    readonly property bool incoming: direction === "in"
    readonly property bool isFinal: Format.isFinal(phase)
    readonly property bool needsAnswer: incoming && phase === "waiting"
    readonly property bool received: incoming && phase === "finished"
    readonly property bool isLink: content === "url" && Format.isWebLink(text)

    readonly property string status: {
        switch (phase) {
        case "connecting":
            return I18n.trFor("quickShare", "Connecting…");
        case "waiting":
            return incoming ? I18n.trFor("quickShare", "Wants to share with you") : I18n.trFor("quickShare", "Waiting for them to accept");
        case "active":
            return I18n.trFor("quickShare", "%1 of %2").arg(Format.bytes(done)).arg(Format.bytes(total));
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

    implicitHeight: column.implicitHeight + Theme.spacingM * 2
    radius: Theme.cornerRadius
    color: Theme.cardSurface

    Column {
        id: column
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: Theme.spacingM
        spacing: Theme.spacingS

        Item {
            width: parent.width
            height: Math.max(labels.implicitHeight, corner.height)

            DIcon {
                id: icon
                anchors.verticalCenter: parent.verticalCenter
                name: root.phase === "failed" ? "error" : root.isFinal ? (root.phase === "finished" ? "check_circle" : "cancel") : Format.deviceIcon(root.deviceKind)
                size: Theme.iconSize
                color: root.phase === "failed" ? Theme.error : root.needsAnswer || root.phase === "finished" ? Theme.primary : Theme.surfaceVariantText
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
            visible: text !== ""
            text: {
                switch (root.content) {
                case "files":
                    return root.files.map(Format.baseName).join(", ") + (root.phase === "waiting" && root.total > 0 ? " (" + Format.bytes(root.total) + ")" : "");
                case "wifi":
                    return I18n.trFor("quickShare", "Wi-Fi network %1").arg(root.ssid);
                default:
                    return root.text;
                }
            }
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 3
            elide: Text.ElideRight
            font.pixelSize: Theme.fontSizeSmall
            color: Theme.surfaceText
        }

        DLinearProgress {
            width: parent.width
            visible: root.phase === "active" || root.phase === "connecting"
            indeterminate: root.phase === "connecting" || root.total <= 0
            value: root.total > 0 ? root.done / root.total : 0
        }

        Row {
            anchors.right: parent.right
            spacing: Theme.spacingS
            visible: root.needsAnswer || root.received || (root.phase === "waiting" && !root.incoming)

            DButton {
                visible: root.phase === "waiting" && !root.incoming
                variant: "text"
                text: I18n.trFor("quickShare", "Cancel")
                onClicked: root.daemon.cancel(root.transferId)
            }

            DButton {
                visible: root.needsAnswer
                variant: "text"
                text: I18n.trFor("quickShare", "Decline")
                onClicked: root.daemon.reject(root.transferId)
            }

            DButton {
                visible: root.needsAnswer
                text: I18n.trFor("quickShare", "Accept")
                onClicked: root.daemon.accept(root.transferId)
            }

            DButton {
                visible: root.received && root.content === "files"
                variant: "tonal"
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
