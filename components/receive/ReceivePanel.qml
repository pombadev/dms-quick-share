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

    height: compact ? compactRow.height + Theme.spacingM * 2 : column.implicitHeight + Theme.spacingXL * 2
    radius: Theme.cornerRadiusXL
    color: Theme.cardSurface

    Item {
        id: compactRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.leftMargin: Theme.spacingL
        anchors.rightMargin: Theme.spacingL
        height: Math.max(compactIcon.height, compactToggle.height)
        visible: root.compact

        DIcon {
            id: compactIcon
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            name: "computer"
            size: Theme.iconSize
            color: Theme.primary
        }

        StyledText {
            anchors.left: compactIcon.right
            anchors.leftMargin: Theme.spacingM
            anchors.right: compactToggle.left
            anchors.rightMargin: Theme.spacingS
            anchors.verticalCenter: parent.verticalCenter
            text: root.title
            elide: Text.ElideRight
            font.pixelSize: Theme.fontSizeMedium
            font.weight: Font.Medium
            color: Theme.surfaceText
        }

        DToggle {
            id: compactToggle
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            checked: root.isOn
            Accessible.name: I18n.trFor("quickShare", "Receive")
            onToggled: checked => root.daemon.setReceiving(checked)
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

            Rectangle {
                anchors.centerIn: parent
                width: 64
                height: 64
                radius: 22
                color: root.isOn ? Theme.primary : Theme.surfaceContainerHighest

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

        DToggle {
            anchors.horizontalCenter: parent.horizontalCenter
            checked: root.isOn
            Accessible.name: I18n.trFor("quickShare", "Receive")
            onToggled: checked => root.daemon.setReceiving(checked)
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
