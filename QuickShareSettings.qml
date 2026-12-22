import QtQuick
import qs.Common
import qs.DCommon.Widgets
import qs.Modules.Plugins
import qs.Services

PluginSettings {
    id: root

    pluginId: "quickShare"

    readonly property var daemon: PluginService.pluginDaemonInstances["quickShare"] ?? null
    readonly property var trustedDevices: daemon?.trustedDevices ?? []

    ToggleSetting {
        settingKey: "visible"
        label: I18n.trFor("quickShare", "Visible to nearby devices")
        description: I18n.trFor("quickShare", "Lets devices on your network find this computer. You still have to accept every transfer, except from devices you always accept from.")
        defaultValue: true
    }

    StringSetting {
        settingKey: "deviceName"
        label: I18n.trFor("quickShare", "Name shown to others")
        placeholder: I18n.trFor("quickShare", "This computer's host name")
    }

    StringSetting {
        settingKey: "downloadDir"
        label: I18n.trFor("quickShare", "Save received files in")
        placeholder: I18n.trFor("quickShare", "Your Downloads folder")
    }

    StringSetting {
        settingKey: "port"
        label: I18n.trFor("quickShare", "Port")
        description: I18n.trFor("quickShare", "If you use a firewall, allow this TCP port. 0 picks a random one each time.")
        defaultValue: "9300"
    }

    ToggleSetting {
        settingKey: "useBluetooth"
        label: I18n.trFor("quickShare", "Use Bluetooth")
        description: I18n.trFor("quickShare", "Helps devices find each other, and reaches ones that aren't on your network. Sending files to those pauses your Wi-Fi until they're sent.")
        defaultValue: true
    }

    ToggleSetting {
        settingKey: "keepHistory"
        label: I18n.trFor("quickShare", "Keep a history")
        description: I18n.trFor("quickShare", "Remembers the last 200 transfers, including texts and links. Turning this off deletes them.")
        defaultValue: true
    }

    Column {
        width: parent.width
        spacing: Theme.spacingXS

        StyledText {
            text: I18n.trFor("quickShare", "Always accepted devices")
            font.pixelSize: Theme.fontSizeMedium
            font.weight: Font.Medium
            color: Theme.surfaceText
        }

        StyledText {
            width: parent.width
            text: root.trustedDevices.length > 0 ? I18n.trFor("quickShare", "Recognised by name and network card, and only on the network where you allowed it.") : I18n.trFor("quickShare", "None. You can add a device when it asks to share something.")
            wrapMode: Text.WordWrap
            font.pixelSize: Theme.fontSizeSmall
            color: Theme.surfaceVariantText
        }

        Repeater {
            model: root.trustedDevices

            Item {
                id: trusted
                required property var modelData

                width: parent.width
                height: forget.height

                StyledText {
                    anchors.left: parent.left
                    anchors.right: forget.left
                    anchors.rightMargin: Theme.spacingS
                    anchors.verticalCenter: parent.verticalCenter
                    text: trusted.modelData.name + " · " + trusted.modelData.hardware
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    font.pixelSize: Theme.fontSizeMedium
                    color: Theme.surfaceText
                }

                DActionButton {
                    id: forget
                    anchors.right: parent.right
                    iconName: "close"
                    tooltipText: I18n.trFor("quickShare", "Ask again from now on")
                    onClicked: root.daemon.stopTrusting(trusted.modelData.hardware)
                }
            }
        }
    }
}
