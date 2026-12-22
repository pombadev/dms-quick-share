import QtQuick
import qs.Common
import qs.DCommon.Widgets
import "./Format.js" as Format

Column {
    id: root

    required property var daemon

    readonly property string stagedLabel: {
        if (!daemon)
            return "";
        const files = daemon.stagedFiles;
        if (files.length === 1)
            return Format.baseName(files[0]);
        if (files.length > 1)
            return I18n.trFor("quickShare", "%1 files").arg(files.length);
        return daemon.stagedText.trim().split("\n")[0];
    }

    spacing: Theme.spacingS

    Row {
        id: pickRow
        width: parent.width
        spacing: Theme.spacingS
        visible: !root.daemon.hasStaged

        readonly property real buttonWidth: (width - spacing) / 2

        DButton {
            width: pickRow.buttonWidth
            maximumWidth: pickRow.buttonWidth
            iconName: "attach_file"
            text: I18n.trFor("quickShare", "Send files")
            onClicked: root.daemon.chooseFiles()
        }

        DButton {
            width: pickRow.buttonWidth
            maximumWidth: pickRow.buttonWidth
            variant: "tonal"
            iconName: "content_paste"
            text: I18n.trFor("quickShare", "Send clipboard")
            onClicked: root.daemon.stageClipboard()
        }
    }

    DButton {
        width: parent.width
        visible: !root.daemon.hasStaged
        variant: "tonal"
        iconName: "download"
        text: I18n.trFor("quickShare", "Receive")
        onClicked: root.daemon.startReceiving()
    }

    StyledRect {
        width: parent.width
        height: 44
        visible: root.daemon.hasStaged
        radius: Theme.cornerRadius
        color: Theme.cardSurface

        DIcon {
            id: stagedIcon
            anchors.left: parent.left
            anchors.leftMargin: Theme.spacingM
            anchors.verticalCenter: parent.verticalCenter
            name: root.daemon.stagedFiles.length > 0 ? "draft" : "notes"
            size: Theme.iconSizeMedium
            color: Theme.primary
        }

        StyledText {
            anchors.left: stagedIcon.right
            anchors.leftMargin: Theme.spacingM
            anchors.right: clearButton.left
            anchors.rightMargin: Theme.spacingS
            anchors.verticalCenter: parent.verticalCenter
            text: root.stagedLabel
            textFormat: Text.PlainText
            elide: Text.ElideMiddle
            font.pixelSize: Theme.fontSizeMedium
            color: Theme.surfaceText
        }

        DActionButton {
            id: clearButton
            anchors.right: parent.right
            anchors.rightMargin: Theme.spacingS
            anchors.verticalCenter: parent.verticalCenter
            iconName: "close"
            tooltipText: I18n.trFor("quickShare", "Don't send this")
            onClicked: root.daemon.clearStaged()
        }
    }

    Row {
        visible: root.daemon.hasStaged
        leftPadding: Theme.spacingS
        spacing: Theme.spacingS

        DSpinner {
            anchors.verticalCenter: parent.verticalCenter
            size: Theme.iconSizeSmall
        }

        StyledText {
            anchors.verticalCenter: parent.verticalCenter
            text: root.daemon.devices.count > 0 ? I18n.trFor("quickShare", "Send to") : I18n.trFor("quickShare", "Looking for nearby devices…")
            font.pixelSize: Theme.fontSizeMedium
            color: Theme.surfaceVariantText
        }
    }

    Repeater {
        model: root.daemon.hasStaged ? root.daemon.devices : null

        DListItem {
            id: deviceRow
            required property string deviceId
            required property string name
            required property string kind

            width: root.width
            height: 48
            onClicked: root.daemon.sendStagedTo(deviceId, name)

            DIcon {
                id: deviceIcon
                anchors.left: parent.left
                anchors.leftMargin: Theme.spacingM
                anchors.verticalCenter: parent.verticalCenter
                name: Format.deviceIcon(deviceRow.kind)
                size: Theme.iconSize
                color: Theme.primary
            }

            StyledText {
                anchors.left: deviceIcon.right
                anchors.leftMargin: Theme.spacingM
                anchors.right: parent.right
                anchors.rightMargin: Theme.spacingM
                anchors.verticalCenter: parent.verticalCenter
                text: deviceRow.name
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font.pixelSize: Theme.fontSizeMedium
                color: Theme.surfaceText
            }
        }
    }

    StyledText {
        width: parent.width
        leftPadding: Theme.spacingS
        rightPadding: Theme.spacingS
        text: root.daemon.hasStaged ? I18n.trFor("quickShare", "Phone missing? Put it on the same Wi-Fi, and set Quick Share on it to be visible to everyone.") : I18n.trFor("quickShare", "You can also drop files on the bar icon.")
        visible: !root.daemon.hasStaged || root.daemon.devices.count === 0
        wrapMode: Text.WordWrap
        font.pixelSize: Theme.fontSizeSmall
        color: Theme.surfaceVariantText
    }
}
