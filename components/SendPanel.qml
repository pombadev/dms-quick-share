import QtQuick
import qs.Common
import qs.DCommon.Widgets
import "./Format.js" as Format

Column {
    id: root

    required property var daemon

    readonly property bool hasFiles: daemon.stagedFiles.length > 0
    readonly property bool compact: daemon.transfers.count > 0

    function kindLabel(kind) {
        switch (kind) {
        case "phone":
            return I18n.trFor("quickShare", "Phone");
        case "tablet":
            return I18n.trFor("quickShare", "Tablet");
        case "laptop":
            return I18n.trFor("quickShare", "Computer");
        default:
            return I18n.trFor("quickShare", "Device");
        }
    }

    spacing: Theme.spacingM

    StyledRect {
        width: parent.width
        height: emptyColumn.implicitHeight + (root.compact ? Theme.spacingL : Theme.spacingXL) * 2
        visible: !root.daemon.hasStaged
        radius: Theme.cornerRadiusXL
        color: Theme.cardSurface

        Column {
            id: emptyColumn
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            anchors.margins: Theme.spacingL
            spacing: Theme.spacingM

            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                visible: !root.compact
                width: 72
                height: 72
                radius: 24
                color: Theme.primaryContainer

                DIcon {
                    anchors.centerIn: parent
                    name: "upload_file"
                    size: 36
                    color: Theme.onPrimaryContainer
                }
            }

            StyledText {
                width: parent.width
                visible: !root.compact
                horizontalAlignment: Text.AlignHCenter
                text: I18n.trFor("quickShare", "What do you want to send?")
                wrapMode: Text.WordWrap
                font.pixelSize: Theme.fontSizeLarge
                font.weight: Font.Medium
                color: Theme.surfaceText
            }

            Row {
                id: pickRow
                width: parent.width
                spacing: Theme.spacingS

                readonly property real buttonWidth: (width - spacing) / 2

                DButton {
                    width: pickRow.buttonWidth
                    maximumWidth: pickRow.buttonWidth
                    variant: "outlined"
                    iconName: "content_paste"
                    text: I18n.trFor("quickShare", "Clipboard")
                    onClicked: root.daemon.stageClipboard()
                }

                DButton {
                    width: pickRow.buttonWidth
                    maximumWidth: pickRow.buttonWidth
                    iconName: "add"
                    text: I18n.trFor("quickShare", "Files")
                    onClicked: root.daemon.chooseFiles()
                }
            }

            StyledText {
                width: parent.width
                visible: !root.compact
                horizontalAlignment: Text.AlignHCenter
                text: I18n.trFor("quickShare", "You can also drop files on the bar icon.")
                wrapMode: Text.WordWrap
                font.pixelSize: Theme.fontSizeSmall
                color: Theme.surfaceVariantText
            }
        }
    }

    StyledRect {
        width: parent.width
        height: stagedColumn.implicitHeight + Theme.spacingL * 2
        visible: root.daemon.hasStaged
        radius: Theme.cornerRadiusXL
        color: Theme.cardSurface

        Column {
            id: stagedColumn
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.spacingL
            spacing: Theme.spacingM

            Row {
                width: parent.width
                spacing: Theme.spacingM

                Rectangle {
                    id: checkCircle
                    anchors.verticalCenter: parent.verticalCenter
                    width: 36
                    height: 36
                    radius: 18
                    color: Theme.surfaceContainerHighest

                    DIcon {
                        anchors.centerIn: parent
                        name: "check"
                        size: Theme.iconSizeMedium
                        color: Theme.surfaceText
                    }
                }

                Column {
                    width: parent.width - checkCircle.width - parent.spacing
                    anchors.verticalCenter: parent.verticalCenter

                    StyledText {
                        width: parent.width
                        text: root.hasFiles ? I18n.trFor("quickShare", "Selected files") : I18n.trFor("quickShare", "Text to send")
                        elide: Text.ElideRight
                        font.pixelSize: Theme.fontSizeMedium
                        font.weight: Font.Medium
                        color: Theme.surfaceText
                    }

                    StyledText {
                        width: parent.width
                        visible: root.hasFiles
                        text: root.daemon.stagedFiles.length === 1 ? Format.baseName(root.daemon.stagedFiles[0]) : I18n.trFor("quickShare", "%1 files").arg(root.daemon.stagedFiles.length)
                        textFormat: Text.PlainText
                        elide: Text.ElideMiddle
                        font.pixelSize: Theme.fontSizeSmall
                        color: Theme.surfaceVariantText
                    }
                }
            }

            FilePreviews {
                width: parent.width
                visible: root.hasFiles
                files: root.daemon.stagedFiles
            }

            StyledText {
                width: parent.width
                visible: !root.hasFiles
                text: root.daemon.stagedText.trim()
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                font.pixelSize: Theme.fontSizeMedium
                color: Theme.surfaceText
            }

            Row {
                anchors.right: parent.right
                spacing: Theme.spacingS

                DButton {
                    variant: "outlined"
                    iconName: "delete"
                    text: I18n.trFor("quickShare", "Clear")
                    onClicked: root.daemon.clearStaged()
                }

                DButton {
                    visible: root.hasFiles
                    iconName: "add"
                    text: I18n.trFor("quickShare", "Add")
                    onClicked: root.daemon.chooseFiles()
                }
            }
        }
    }

    StyledText {
        visible: root.daemon.hasStaged
        leftPadding: Theme.spacingS
        text: I18n.trFor("quickShare", "Send to nearby devices")
        font.pixelSize: Theme.fontSizeSmall
        font.weight: Font.Medium
        color: Theme.surfaceVariantText
    }

    StyledRect {
        width: parent.width
        height: (deviceGrid.visible ? deviceGrid.implicitHeight : searching.implicitHeight) + Theme.spacingL * 2
        visible: root.daemon.hasStaged
        radius: Theme.cornerRadiusXL
        color: Theme.cardSurface

        Column {
            id: searching
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            anchors.margins: Theme.spacingL
            visible: root.daemon.devices.count === 0
            spacing: Theme.spacingM

            DLoadingIndicator {
                anchors.horizontalCenter: parent.horizontalCenter
                size: 48
            }

            StyledText {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: I18n.trFor("quickShare", "Looking for nearby devices…")
                font.pixelSize: Theme.fontSizeMedium
                color: Theme.surfaceText
            }

            StyledText {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: I18n.trFor("quickShare", "Phone missing? Unlock it and set Quick Share on it to be visible to everyone. Turn on Bluetooth if it's on another network.")
                wrapMode: Text.WordWrap
                font.pixelSize: Theme.fontSizeSmall
                color: Theme.surfaceVariantText
            }
        }

        Flow {
            id: deviceGrid
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.spacingL
            visible: root.daemon.devices.count > 0
            spacing: Theme.spacingS

            readonly property real cellWidth: Math.floor((width - spacing * 2) / 3)

            Repeater {
                model: root.daemon.hasStaged ? root.daemon.devices : null

                StyledButton {
                    id: device
                    required property string deviceId
                    required property string name
                    required property string kind
                    required property string via

                    width: deviceGrid.cellWidth
                    height: deviceColumn.implicitHeight + Theme.spacingS * 2
                    radius: Theme.cornerRadiusL
                    color: visualFocus ? Theme.surfaceTextHover : "transparent"
                    Accessible.name: name
                    Accessible.description: note.text
                    onClicked: root.daemon.sendStagedTo(deviceId, name)

                    Column {
                        id: deviceColumn
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter

                        DeviceBubble {
                            anchors.horizontalCenter: parent.horizontalCenter
                            kind: device.kind
                            highlighted: device.hovered || device.visualFocus
                            scale: device.pressed ? 0.94 : 1

                            Behavior on scale {
                                enabled: !Theme.reduceMotion
                                NumberAnimation {
                                    duration: 120
                                    easing.type: Easing.OutCubic
                                }
                            }
                        }

                        StyledText {
                            width: parent.width
                            topPadding: Theme.spacingS
                            horizontalAlignment: Text.AlignHCenter
                            text: device.name
                            textFormat: Text.PlainText
                            wrapMode: Text.NoWrap
                            elide: Text.ElideRight
                            font.pixelSize: Theme.fontSizeMedium
                            font.weight: Font.Medium
                            color: Theme.surfaceText
                        }

                        StyledText {
                            id: note
                            width: parent.width
                            horizontalAlignment: Text.AlignHCenter
                            text: {
                                if (device.via !== "bluetooth")
                                    return root.kindLabel(device.kind);
                                return root.hasFiles ? I18n.trFor("quickShare", "Pauses Wi-Fi") : I18n.trFor("quickShare", "Bluetooth");
                            }
                            elide: Text.ElideRight
                            font.pixelSize: Theme.fontSizeSmall
                            color: Theme.surfaceVariantText
                        }
                    }
                }
            }
        }
    }
}
