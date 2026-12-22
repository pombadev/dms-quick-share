import QtQuick
import qs.Common
import qs.DCommon.Widgets
import "./Format.js" as Format

StyledRect {
    id: root

    required property var daemon

    readonly property bool isOff: daemon.serviceSettings?.history === false

    function describe(entry) {
        switch (entry.content) {
        case "files":
            return entry.files.length === 1 ? Format.baseName(entry.files[0]) : I18n.trFor("quickShare", "%1 files").arg(entry.files.length);
        case "wifi":
            return I18n.trFor("quickShare", "Wi-Fi network %1").arg(entry.ssid);
        default:
            return entry.text;
        }
    }

    function outcome(entry) {
        const incoming = entry.direction === "in";
        switch (entry.phase) {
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

    function whenText(time) {
        const date = new Date(time * 1000);
        const isToday = date.toDateString() === new Date().toDateString();
        return isToday ? date.toLocaleTimeString(Qt.locale(), Locale.ShortFormat) : date.toLocaleDateString(Qt.locale(), Locale.ShortFormat);
    }

    height: column.implicitHeight + Theme.spacingL * 2
    radius: Theme.cornerRadiusXL
    color: Theme.cardSurface

    Column {
        id: column
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: Theme.spacingL
        spacing: Theme.spacingM

        StyledText {
            width: parent.width
            visible: root.daemon.history.length === 0
            horizontalAlignment: Text.AlignHCenter
            text: root.isOff ? I18n.trFor("quickShare", "History is turned off in the plugin settings.") : I18n.trFor("quickShare", "Nothing shared yet")
            wrapMode: Text.WordWrap
            font.pixelSize: Theme.fontSizeMedium
            color: Theme.surfaceVariantText
        }

        DListView {
            id: list
            width: parent.width
            height: Math.min(contentHeight, 420)
            visible: count > 0
            clip: true
            spacing: Theme.spacingXS
            model: root.daemon.history

            delegate: Item {
                id: row
                required property var modelData

                readonly property bool received: modelData.direction === "in" && modelData.phase === "finished"
                readonly property bool isLink: modelData.content === "url" && Format.isWebLink(modelData.text)

                width: list.width
                height: Math.max(labels.implicitHeight, actions.height) + Theme.spacingS

                DIcon {
                    id: arrow
                    anchors.left: parent.left
                    anchors.verticalCenter: parent.verticalCenter
                    name: row.modelData.phase !== "finished" ? "close" : row.modelData.direction === "in" ? "download" : "upload"
                    size: Theme.iconSizeMedium
                    color: row.modelData.phase === "finished" ? Theme.primary : Theme.surfaceVariantText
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
                        text: root.describe(row.modelData)
                        textFormat: Text.PlainText
                        maximumLineCount: 1
                        elide: Text.ElideMiddle
                        font.pixelSize: Theme.fontSizeMedium
                        color: Theme.surfaceText
                    }

                    StyledText {
                        width: parent.width
                        text: root.outcome(row.modelData).arg(row.modelData.device) + " · " + root.whenText(row.modelData.time)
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
                        visible: row.received && row.modelData.content === "files"
                        iconName: "folder_open"
                        tooltipText: I18n.trFor("quickShare", "Show in folder")
                        onClicked: root.daemon.openFolder(row.modelData.files[0])
                    }

                    DActionButton {
                        visible: row.received && row.isLink
                        iconName: "open_in_new"
                        tooltipText: I18n.trFor("quickShare", "Open link")
                        onClicked: root.daemon.openLink(row.modelData.text)
                    }

                    DActionButton {
                        visible: row.modelData.text !== ""
                        iconName: "content_copy"
                        tooltipText: I18n.trFor("quickShare", "Copy")
                        onClicked: root.daemon.copyText(row.modelData.text)
                    }

                    DActionButton {
                        iconName: "close"
                        tooltipText: I18n.trFor("quickShare", "Remove from history")
                        onClicked: root.daemon.removeFromHistory(row.modelData.id)
                    }
                }
            }
        }

        DButton {
            anchors.right: parent.right
            visible: list.visible
            variant: "outlined"
            iconName: "delete"
            text: I18n.trFor("quickShare", "Clear history")
            onClicked: root.daemon.clearHistory()
        }
    }
}
