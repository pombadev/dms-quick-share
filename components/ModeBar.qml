import QtQuick
import qs.Common
import qs.DCommon.Widgets

Row {
    id: root

    required property var daemon

    component Tab: StyledButton {
        id: tab
        property string label
        property string iconName
        property bool selected

        width: root.width / (root.daemon.wantVisible ? 2 : 3)
        height: 60
        radius: Theme.cornerRadiusL
        Accessible.name: label
        Accessible.role: Accessible.PageTab
        Accessible.selected: selected

        Column {
            anchors.centerIn: parent
            spacing: Theme.spacingXS

            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                width: 56
                height: 30
                radius: height / 2
                color: tab.selected ? Theme.secondaryContainer : tab.hovered || tab.visualFocus ? Theme.surfaceTextHover : "transparent"

                DIcon {
                    anchors.centerIn: parent
                    name: tab.iconName
                    size: Theme.iconSizeMedium
                    color: tab.selected ? Theme.onSecondaryContainer : Theme.surfaceVariantText
                }
            }

            StyledText {
                anchors.horizontalCenter: parent.horizontalCenter
                text: tab.label
                font.pixelSize: Theme.fontSizeSmall
                font.weight: tab.selected ? Font.Medium : Font.Normal
                color: tab.selected ? Theme.surfaceText : Theme.surfaceVariantText
            }
        }
    }

    Tab {
        visible: !root.daemon.wantVisible
        label: I18n.trFor("quickShare", "Receive")
        iconName: "download"
        selected: root.daemon.receiving && !root.daemon.showHistory
        onClicked: {
            root.daemon.showHistory = false;
            if (!root.daemon.receiving)
                root.daemon.startReceiving();
        }
    }

    Tab {
        label: I18n.trFor("quickShare", "Send")
        iconName: "upload"
        selected: !root.daemon.receiving && !root.daemon.showHistory
        onClicked: {
            root.daemon.showHistory = false;
            root.daemon.stopReceiving();
        }
    }

    Tab {
        label: I18n.trFor("quickShare", "History")
        iconName: "history"
        selected: root.daemon.showHistory
        onClicked: root.daemon.showHistory = true
    }
}
