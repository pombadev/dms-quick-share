import QtQuick
import Quickshell.Widgets
import qs.Common
import qs.DCommon.Widgets
import "./Format.js" as Format

Row {
    id: root

    required property var files
    property bool showPictures: true
    property real tileSize: 72

    readonly property int slots: Math.max(1, Math.floor((width + spacing) / (tileSize + spacing)))
    readonly property int shownCount: files.length > slots ? slots - 1 : files.length

    spacing: Theme.spacingS

    Repeater {
        model: root.files.slice(0, root.shownCount)

        Rectangle {
            id: tile
            required property string modelData

            width: root.tileSize
            height: root.tileSize
            radius: 16
            color: Theme.surfaceContainerHighest

            DIcon {
                anchors.centerIn: parent
                visible: picture.status !== Image.Ready
                name: Format.fileIcon(tile.modelData)
                size: Theme.iconSizeLarge
                color: Theme.surfaceVariantText
            }

            ClippingRectangle {
                anchors.fill: parent
                radius: tile.radius
                color: "transparent"
                visible: picture.status === Image.Ready

                Image {
                    id: picture
                    anchors.fill: parent
                    source: root.showPictures && Format.isPicture(tile.modelData) ? Format.toUrl(tile.modelData) : ""
                    sourceSize: Qt.size(root.tileSize * 2, root.tileSize * 2)
                    fillMode: Image.PreserveAspectCrop
                    asynchronous: true
                    cache: false
                }
            }
        }
    }

    Rectangle {
        width: root.tileSize
        height: root.tileSize
        radius: 16
        visible: root.files.length > root.shownCount
        color: Theme.secondaryContainer

        StyledText {
            anchors.centerIn: parent
            text: "+" + (root.files.length - root.shownCount)
            font.pixelSize: Theme.fontSizeLarge
            font.weight: Font.Medium
            color: Theme.onSecondaryContainer
        }
    }
}
