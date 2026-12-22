import QtQuick
import qs.Common
import qs.Services

QtObject {
    function check(done) {
        const pluginDir = PluginService.getPluginPath("quickShare");
        Proc.runCommand("quickShare.startupCheck", ["test", "-x", pluginDir + "/bin/quickshare-helper"], (_stdout, exitCode) => {
            if (exitCode === 0) {
                done(null);
                return;
            }
            done({
                "title": I18n.trFor("quickShare", "The Quick Share helper isn't built yet"),
                "details": I18n.trFor("quickShare", "Run this once in a terminal, then enable the plugin again:\n\n%1").arg(pluginDir + "/build.sh")
            });
        });
    }
}
