import QtQuick
import qs.Common
import qs.DCommon.Widgets

StyledRect {
    id: root

    required property var daemon

    readonly property bool isOff: daemon.serviceSettings?.history === false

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

            delegate: TransferRow {
                id: row
                required property var modelData

                width: list.width
                daemon: root.daemon
                incoming: modelData.direction === "in"
                phase: modelData.phase
                content: modelData.content
                files: modelData.files
                text: modelData.text
                ssid: modelData.ssid
                device: modelData.device
                note: root.whenText(modelData.time)

                DActionButton {
                    iconName: "close"
                    tooltipText: I18n.trFor("quickShare", "Remove from history")
                    onClicked: root.daemon.removeFromHistory(row.modelData.id)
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
