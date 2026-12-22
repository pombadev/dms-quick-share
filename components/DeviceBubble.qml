import QtQuick
import qs.Common
import qs.DCommon.Widgets
import "./Format.js" as Format

Item {
    id: root

    property string kind
    // "idle", "working", "done" or "failed"
    property string mood: "idle"
    property real progress: -1
    property bool highlighted: false
    property real size: 56

    readonly property bool squared: mood !== "idle"
    readonly property color container: {
        switch (mood) {
        case "done":
            return Theme.primary;
        case "failed":
            return Theme.errorContainer;
        default:
            return highlighted || mood === "working" ? Theme.primaryContainer : Theme.surfaceContainerHighest;
        }
    }
    readonly property color ink: {
        switch (mood) {
        case "done":
            return Theme.onPrimary;
        case "failed":
            return Theme.error;
        default:
            return highlighted || mood === "working" ? Theme.onPrimaryContainer : Theme.surfaceText;
        }
    }

    implicitWidth: size
    implicitHeight: size

    Rectangle {
        anchors.fill: parent
        anchors.margins: root.mood === "working" ? 5 : 0
        radius: root.squared && root.mood !== "working" ? width * 0.32 : width / 2
        color: root.container

        Behavior on radius {
            enabled: !Theme.reduceMotion
            NumberAnimation {
                duration: 350
                easing.type: Easing.OutBack
            }
        }
        Behavior on color {
            ColorAnimation {
                duration: 200
            }
        }

        DIcon {
            anchors.centerIn: parent
            name: root.mood === "done" ? "check" : root.mood === "failed" ? "close" : Format.deviceIcon(root.kind)
            size: Math.round(root.size * 0.44)
            color: root.ink
        }
    }

    DRingGauge {
        anchors.fill: parent
        visible: root.mood === "working" && root.progress >= 0
        value: root.progress
        strokeWidth: 3
    }

    DSpinner {
        anchors.centerIn: parent
        visible: root.mood === "working" && root.progress < 0
        size: root.size
        strokeWidth: 3
    }
}
