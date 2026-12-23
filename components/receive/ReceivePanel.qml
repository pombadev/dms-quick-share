import QtQuick
import qs.Common
import qs.DCommon.Widgets

StyledRect {
    id: root

    required property var daemon
    property bool live: true
    readonly property bool compact: daemon.transfers.count > 0

    readonly property bool isOn: daemon.receiving
    readonly property string title: isOn ? I18n.trFor("quickShare", "Ready to receive") : I18n.trFor("quickShare", "Receiving is off")

    readonly property string hint: isOn ? I18n.trFor("quickShare", "Click to turn off") : I18n.trFor("quickShare", "Click to turn on")

    function toggle() {
        daemon.setReceiving(!isOn);
    }

    height: compact ? compactRow.height + Theme.spacingM * 2 : column.implicitHeight + Theme.spacingXL * 2
    radius: Theme.cornerRadiusXL
    color: Theme.cardSurface

    StyledButton {
        id: compactRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        height: Math.max(compactIcon.height, compactLabels.implicitHeight)
        visible: root.compact
        color: "transparent"
        Accessible.name: root.title
        Accessible.description: root.hint
        onClicked: root.toggle()

        Rectangle {
            id: compactIcon
            anchors.left: parent.left
            anchors.leftMargin: Theme.spacingL
            anchors.verticalCenter: parent.verticalCenter
            width: 44
            height: 44
            radius: 14
            color: root.isOn ? Theme.primary : Theme.surfaceContainerHighest
            border.width: compactRow.hovered || compactRow.visualFocus ? 2 : 0
            border.color: Theme.primaryContainer

            DIcon {
                anchors.centerIn: parent
                name: "computer"
                size: Theme.iconSize
                color: root.isOn ? Theme.onPrimary : Theme.surfaceVariantText
            }
        }

        Column {
            id: compactLabels
            anchors.left: compactIcon.right
            anchors.leftMargin: Theme.spacingM
            anchors.right: parent.right
            anchors.rightMargin: Theme.spacingL
            anchors.verticalCenter: parent.verticalCenter

            StyledText {
                width: parent.width
                text: root.title
                elide: Text.ElideRight
                font.pixelSize: Theme.fontSizeMedium
                font.weight: Font.Medium
                color: Theme.surfaceText
            }

            StyledText {
                width: parent.width
                text: root.hint
                elide: Text.ElideRight
                font.pixelSize: Theme.fontSizeSmall
                color: Theme.primary
            }
        }
    }

    Column {
        id: column
        visible: !root.compact
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.margins: Theme.spacingL
        spacing: Theme.spacingS

        Item {
            id: beacon
            anchors.horizontalCenter: parent.horizontalCenter
            width: 140
            height: 140

            Repeater {
                model: Theme.reduceMotion ? 0 : 2

                Rectangle {
                    id: ring
                    required property int index

                    anchors.fill: parent
                    radius: width / 2
                    visible: root.isOn
                    color: Theme.withAlpha(Theme.primary, 0.25)
                    opacity: 0

                    SequentialAnimation {
                        running: root.live && root.visible && root.isOn
                        loops: Animation.Infinite

                        PauseAnimation {
                            duration: ring.index * 1000
                        }
                        ParallelAnimation {
                            ScaleAnimator {
                                target: ring
                                from: 0.45
                                to: 1
                                duration: 2000
                                easing.type: Easing.OutCubic
                            }
                            OpacityAnimator {
                                target: ring
                                from: 1
                                to: 0
                                duration: 2000
                            }
                        }
                        PauseAnimation {
                            duration: (1 - ring.index) * 1000
                        }
                    }
                }
            }

            StyledButton {
                id: beaconButton
                anchors.centerIn: parent
                width: 72
                height: 72
                radius: 24
                scale: pressed ? 0.92 : hovered || visualFocus ? 1.08 : 1
                color: root.isOn ? Theme.primary : Theme.surfaceContainerHighest
                border.width: visualFocus ? 2 : 0
                border.color: Theme.surfaceText
                Accessible.name: root.title
                Accessible.description: root.hint
                onClicked: root.toggle()

                Behavior on scale {
                    enabled: !Theme.reduceMotion
                    NumberAnimation {
                        duration: 120
                        easing.type: Easing.OutCubic
                    }
                }

                DIcon {
                    anchors.centerIn: parent
                    name: "computer"
                    size: Theme.iconSizeLarge
                    color: root.isOn ? Theme.onPrimary : Theme.surfaceVariantText
                }
            }
        }

        StyledText {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            text: root.hint
            font.pixelSize: Theme.fontSizeSmall
            color: Theme.primary
        }

        StyledText {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            text: root.title
            font.pixelSize: Theme.fontSizeLarge
            font.weight: Font.Medium
            color: Theme.surfaceText
        }

        StyledText {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            text: root.isOn ? I18n.trFor("quickShare", "On the other device, share something with Quick Share and pick “%1”.").arg(root.daemon.deviceName) : I18n.trFor("quickShare", "Nobody nearby can find this computer or send it anything.")
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            font.pixelSize: Theme.fontSizeSmall
            color: Theme.surfaceVariantText
        }

        StyledText {
            width: parent.width
            visible: root.daemon.receivingForNow
            horizontalAlignment: Text.AlignHCenter
            text: I18n.trFor("quickShare", "Turns off 10 minutes after you close this")
            wrapMode: Text.WordWrap
            font.pixelSize: Theme.fontSizeSmall
            color: Theme.surfaceVariantText
        }
    }
}
