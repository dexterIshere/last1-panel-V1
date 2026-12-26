// Écran principal choisi dans Last1 Panel : les jeux s'y ouvrent, même quand vous êtes
// sur un autre écran. Se coupe dans Configuration du système, Scripts KWin. Last1 Panel
// remet ce fichier, et c'est lui qui dit si une fenêtre est un jeu (last1-panel-cli) :
// sans lui, il ne se passe rien.
const games = new Set();

workspace.windowRemoved.connect((window) => games.delete(window));
workspace.windowAdded.connect((window) => {
    if (!window.normalWindow) return;
    const about = [window.pid, String(window.resourceClass)];
    callDBus("fun.last1.Panel", "/Games", "fun.last1.Panel.Games", "IsGame", ...about, (yes) => {
        if (!yes || !workspace.windowList().includes(window)) return;
        const main = workspace.screenOrder[0];
        // the player put a game on another screen: its next windows aren't taken from there
        const elsewhere = [...games].some((other) => other.output !== main);
        games.add(window);
        if (main && window.output !== main && !elsewhere) workspace.sendClientToScreen(window, main);
    });
});
