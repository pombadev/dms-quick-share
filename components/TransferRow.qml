import QtQuick
import qs.Common
import qs.DCommon.Widgets
import "./Format.js" as Format

// One finished transfer
Item {
    id: root

    required property var daemon
    required property bool incoming
    required property string phase
    required property string content
    required property var files
    required property string text
    required property string ssid
    required property string device
    property string note: ""
    default property alias moreActions: actions.data

    readonly property bool succeeded: phase === "finished"
    readonly property string summary: {
        switch (content) {
        case "files":
            return files.length === 1 ? Format.baseName(files[0]) : I18n.trFor("quickShare", "%1 files").arg(files.length);
        case "wifi":
            return I18n.trFor("quickShare", "Wi-Fi network %1").arg(ssid);
        default:
            return text;
        }
    }
    readonly property string outcome: {
        switch (phase) {
        case "finished":
            return incoming ? I18n.trFor("quickShare", "Received from %1") : I18n.trFor("quickShare", "Sent to %1");
        case "rejected":
            return incoming ? I18n.trFor("quickShare", "Declined, from %1") : I18n.trFor("quickShare", "Declined by %1");
        case "cancelled":
            return I18n.trFor("quickShare", "Cancelled, %1");
        default:
            return I18n.trFor("quickShare", "Didn't finish, %1");
        }
    }

    implicitHeight: Math.max(labels.implicitHeight, actions.height) + Theme.spacingS

    DIcon {
        id: arrow
        anchors.left: parent.left
        anchors.verticalCenter: parent.verticalCenter
        name: !root.succeeded ? "close" : root.incoming ? "download" : "upload"
        size: Theme.iconSizeMedium
        color: root.succeeded ? Theme.primary : Theme.surfaceVariantText
    }

    Column {
        id: labels
        anchors.left: arrow.right
        anchors.leftMargin: Theme.spacingM
        anchors.right: actions.left
        anchors.rightMargin: Theme.spacingS
        anchors.verticalCenter: parent.verticalCenter

        StyledText {
            width: parent.width
            text: root.summary
            textFormat: Text.PlainText
            maximumLineCount: 1
            elide: Text.ElideMiddle
            font.pixelSize: Theme.fontSizeMedium
            color: Theme.surfaceText
        }

        StyledText {
            width: parent.width
            text: root.outcome.arg(root.device) + (root.note ? " · " + root.note : "")
            textFormat: Text.PlainText
            elide: Text.ElideRight
            font.pixelSize: Theme.fontSizeSmall
            color: Theme.surfaceVariantText
        }
    }

    Row {
        id: actions
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter

        DActionButton {
            visible: root.incoming && root.succeeded && root.content === "files"
            iconName: "folder_open"
            tooltipText: I18n.trFor("quickShare", "Show in folder")
            onClicked: root.daemon.openFolder(root.files[0])
        }

        DActionButton {
            visible: root.incoming && root.succeeded && root.content === "url" && Format.isWebLink(root.text)
            iconName: "open_in_new"
            tooltipText: I18n.trFor("quickShare", "Open link")
            onClicked: root.daemon.openLink(root.text)
        }

        DActionButton {
            visible: root.text !== ""
            iconName: "content_copy"
            tooltipText: root.content === "wifi" ? I18n.trFor("quickShare", "Copy password") : I18n.trFor("quickShare", "Copy")
            onClicked: root.daemon.copyText(root.text)
        }
    }
}
