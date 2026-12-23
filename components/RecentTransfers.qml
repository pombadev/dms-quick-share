import QtQuick
import qs.Common
import qs.DCommon.Widgets
import "./Format.js" as Format

StyledRect {
    id: root

    required property var daemon

    implicitHeight: column.implicitHeight + Theme.spacingM + Theme.spacingS
    radius: Theme.cornerRadiusXL
    color: Theme.cardSurface

    Column {
        id: column
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.topMargin: Theme.spacingS
        anchors.leftMargin: Theme.spacingL
        anchors.rightMargin: Theme.spacingM

        Item {
            width: parent.width
            height: clearButton.height

            StyledText {
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                text: I18n.trFor("quickShare", "Recent")
                font.pixelSize: Theme.fontSizeSmall
                font.weight: Font.Medium
                color: Theme.surfaceVariantText
            }

            DActionButton {
                id: clearButton
                anchors.right: parent.right
                iconName: "clear_all"
                tooltipText: I18n.trFor("quickShare", "Clear")
                onClicked: root.daemon.removeFinished()
            }
        }

        Repeater {
            model: root.daemon.transfers

            TransferRow {
                id: row
                required property string transferId
                required property string direction
                required property string filesJson
                required property real total

                width: column.width
                visible: Format.isFinal(phase)
                daemon: root.daemon
                incoming: direction === "in"
                files: JSON.parse(filesJson)
                note: total > 0 ? Format.bytes(total) : ""

                DActionButton {
                    visible: !row.incoming && !row.succeeded
                    iconName: "refresh"
                    tooltipText: I18n.trFor("quickShare", "Try again")
                    onClicked: root.daemon.stageAgain(row.transferId, row.content, row.files, row.text)
                }
            }
        }
    }
}
