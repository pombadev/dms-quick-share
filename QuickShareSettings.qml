import QtQuick
import qs.Common
import qs.Modules.Plugins

PluginSettings {
    id: root

    pluginId: "quickShare"

    ToggleSetting {
        settingKey: "visible"
        label: I18n.trFor("quickShare", "Visible to nearby devices")
        description: I18n.trFor("quickShare", "Lets devices on your network find this computer. You still have to accept every transfer.")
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
        label: I18n.trFor("quickShare", "Use Bluetooth to help devices find each other")
        description: I18n.trFor("quickShare", "Files always go over the network. Without this, phones may take longer to appear or not appear at all.")
        defaultValue: true
    }
}
