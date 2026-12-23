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

function duration(seconds) {
    const whole = Math.ceil(seconds);
    if (whole < 60)
        return whole + " s";
    if (whole < 3600)
        return Math.ceil(whole / 60) + " min";
    return Math.floor(whole / 3600) + " h " + Math.ceil(whole % 3600 / 60) + " min";
}

// Paths of folders end with a slash
function isFolder(path) {
    return path.endsWith("/");
}

function withoutSlash(path) {
    return path.replace(/\/+$/, "");
}

function baseName(path) {
    const plain = withoutSlash(path);
    return plain.substring(plain.lastIndexOf("/") + 1);
}

function parentDir(path) {
    const plain = withoutSlash(path);
    return plain.substring(0, plain.lastIndexOf("/")) || "/";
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

const PICTURES = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "avif"];
const FILE_ICONS = {
    "movie": ["mp4", "mkv", "mov", "webm", "avi", "m4v"],
    "music_note": ["mp3", "flac", "ogg", "opus", "wav", "m4a", "aac"],
    "folder_zip": ["zip", "gz", "xz", "zst", "7z", "rar", "tar", "bz2"],
    "picture_as_pdf": ["pdf"],
    "android": ["apk"],
    "image": PICTURES.concat(["heic", "heif", "tiff", "raw"])
};

function extension(path) {
    const name = baseName(path);
    const dot = name.lastIndexOf(".");
    return dot > 0 ? name.substring(dot + 1).toLowerCase() : "";
}

function isPicture(path) {
    return !isFolder(path) && PICTURES.includes(extension(path));
}

function fileIcon(path) {
    if (isFolder(path))
        return "folder";
    const wanted = extension(path);
    return Object.keys(FILE_ICONS).find(icon => FILE_ICONS[icon].includes(wanted)) ?? "draft";
}

function toUrl(path) {
    return "file://" + path.split("/").map(encodeURIComponent).join("/");
}
