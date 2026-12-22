.pragma library

const FINAL_PHASES = ["finished", "rejected", "cancelled", "failed"];

function isFinal(phase) {
    return FINAL_PHASES.includes(phase);
}

function bytes(count) {
    const units = ["B", "KB", "MB", "GB", "TB"];
    let value = count;
    let unit = 0;
    while (value >= 1000 && unit < units.length - 1) {
        value /= 1000;
        unit++;
    }
    return (unit === 0 || value >= 100 ? Math.round(value) : value.toFixed(1)) + " " + units[unit];
}

function baseName(path) {
    return path.substring(path.lastIndexOf("/") + 1);
}

function parentDir(path) {
    return path.substring(0, path.lastIndexOf("/")) || "/";
}

function toLocalPath(urlOrPath) {
    const text = String(urlOrPath);
    if (text.startsWith("file://"))
        return decodeURIComponent(text.substring("file://".length));
    return text.startsWith("/") ? text : "";
}

function isWebLink(text) {
    return /^https?:\/\/\S+$/i.test(text);
}

function escapeMarkup(text) {
    return String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function deviceIcon(kind) {
    switch (kind) {
    case "phone":
        return "smartphone";
    case "tablet":
        return "tablet_android";
    case "laptop":
        return "computer";
    default:
        return "devices";
    }
}
