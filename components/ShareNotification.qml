import QtQuick
import Quickshell.Io
import "./Format.js" as Format

Process {
    id: root

    property string summary: ""
    property string body: ""
    property string urgency: "normal"
    property var actions: []

    signal chosen(string action)

    // notify-send closes its notification when interrupted
    function dismiss() {
        if (running)
            signal(2);
    }

    command: {
        const args = ["notify-send", "--app-name=Quick Share", "--icon=network-wireless", "--urgency=" + urgency];
        for (const [name, label] of actions)
            args.push("--action=" + name + "=" + label);
        return args.concat("--", summary, Format.escapeMarkup(body));
    }
    stdout: SplitParser {
        onRead: line => root.chosen(line.trim())
    }
    onExited: destroy()
}
