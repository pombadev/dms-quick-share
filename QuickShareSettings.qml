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
        label: I18n.trFor("quickShare", "Always allow receiving")
        description: I18n.trFor("quickShare", "Devices on your network, or near you when Bluetooth is on, can then find this computer and ask to share at any time. When this is off, you turn receiving on in the popout, and it turns itself off again. You still have to accept every transfer, except from devices you always accept from.")
        defaultValue: false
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

    StringSetting {
        settingKey: "interfaces"
        label: I18n.trFor("quickShare", "Only share over")
        description: I18n.trFor("quickShare", "Names of network connections, such as wlan0 eth0. Useful to leave out a VPN or a public network.")
        placeholder: I18n.trFor("quickShare", "Every network connection")
    }

    ToggleSetting {
        settingKey: "useBluetooth"
        label: I18n.trFor("quickShare", "Use Bluetooth")
        description: I18n.trFor("quickShare", "Helps devices find each other, and lets you share with ones that aren't on your network. Larger files pause your Wi-Fi until they have arrived. This never turns Bluetooth on by itself.")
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
