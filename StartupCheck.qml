import QtQuick
import qs.Common

QtObject {
    function check(done) {
        const findService = 'PATH="$PATH:$HOME/.local/bin"; command -v qshare';
        Proc.runCommand("quickShare.startupCheck", ["sh", "-c", findService], (_stdout, exitCode) => {
            if (exitCode === 0) {
                done(null);
                return;
            }
            done({
                "title": I18n.trFor("quickShare", "Quick Share needs qshare"),
                "details": I18n.trFor("quickShare", "Run this once, then enable the plugin again:\n\n%1").arg(decodeURIComponent(String(Qt.resolvedUrl("install.sh")).replace("file://", "")))
            });
        });
    }
}
