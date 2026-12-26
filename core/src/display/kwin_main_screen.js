// Écran principal choisi dans Last1 Panel : les jeux s'y ouvrent, même quand vous êtes
// sur un autre écran. Se coupe dans Configuration du système, Scripts KWin. Last1 Panel
// remet ce fichier.
const shapes = /^(steam_app_.*|.*\.exe|gamescope|osu!|minecraft\*?( [0-9].*)?)$/i;
const game = (window) => window.normalWindow && shapes.test(String(window.resourceClass));

workspace.windowAdded.connect((window) => {
    const main = workspace.screenOrder[0];
    if (!main || !game(window) || window.output === main) return;
    // the player put a game on another screen: its next windows aren't taken from there
    if (workspace.windowList().some((other) => other !== window && game(other) && other.output !== main)) return;
    workspace.sendClientToScreen(window, main);
});
