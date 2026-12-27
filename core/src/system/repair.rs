//! One-click system fixes offered by the diagnostic: the same settings go-to-linux sets
//! at install, in files we own (`...last1-panel...`). Everything that needs root goes
//! through one script run by pkexec, so the password is asked once, even for "fix all".
//! Each fix runs on its own there: one that fails doesn't stop the others.

use crate::error::{CoreError, CoreResult};
use crate::exec::{Exec, Output};
use crate::i18n::t;
use crate::system::diagnostic::Fix;
use std::path::Path;
use std::time::Duration;

const ZRAM_GENERATOR: &str = "/usr/lib/systemd/system-generators/zram-generator";

/// Our Panel Self Refresh options (modprobe.d), and their last line: the boot image was
/// rebuilt with them.
pub const PSR_FILE: &str = "99-last1-panel-psr.conf";
pub const PSR_DONE: &str = "# initramfs ok";

/// NTSync boot service (see Fix::Ntsync).
const NTSYNC_UNIT: &str = "[Unit]
Description=Last1 Panel : NTSync pour les jeux (Proton)
DefaultDependencies=no
After=systemd-modules-load.service
Before=sysinit.target shutdown.target
Conflicts=shutdown.target

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=modprobe --ignore-install ntsync
ExecStartPost=-chmod 0666 /dev/ntsync

[Install]
WantedBy=sysinit.target
";

/// Pacman's lock, held while packages install.
const PACMAN_LOCK: &str = "/var/lib/pacman/db.lck";

/// Shell functions that install packages. `last1_pacman_wait` first waits for another
/// install still running (an unfinished update, pacman in a terminal, Shelly), one hour max.
/// The lock is taken away only when nobody has it open (libalpm keeps it open until it's
/// done, whatever the program) and no known package manager runs: that's a program killed
/// mid-install, and pacman fails with `unable to lock database` until it's gone. Same rule
/// as go-to-linux. `last1_install <packages>`: with a full update if the package lists are
/// too old, unless this PC holds that update back (`full_update`).
fn installer(lock: &str, full_update: bool) -> String {
    let update = if full_update { r#" || pacman -Syu --needed --noconfirm "$@""# } else { "" };
    format!(
        r#"last1_busy() {{
  pgrep -x 'pacman|paru|yay|pikaur|packagekitd|pamac-daemon|octopi-helper|shelly' >/dev/null ||
    [ -n "$(find /proc/[0-9]*/fd -maxdepth 1 -lname "$(readlink -f {lock})" 2>/dev/null)" ]
}}
last1_pacman_wait() {{
  waited=0
  while [ -e {lock} ]; do
    if ! last1_busy; then rm -f {lock}; break; fi
    if [ "$waited" -ge 3600 ]; then echo 'unable to lock database' >&2; exit 1; fi
    sleep 5
    waited=$((waited + 5))
  done
}}
last1_install() {{
  last1_pacman_wait
  pacman -S --needed --noconfirm "$@"{update}
}}"#
    )
}

/// Script that installs `package`.
pub fn install_script(package: &str) -> String {
    format!("set -e\n{}\nlast1_install {package}", installer(PACMAN_LOCK, true))
}

/// While we're root anyway: rules of older versions that opened more than needed go (the
/// keyboards) or come down to what's used (Razer laptops), which an AppImage update can't do
/// on its own. The package does the same when it's updated.
pub fn old_rules_script(etc: &str) -> String {
    let keyboards = crate::clips::drop_old_rule_script(etc, "/dev");
    let razer = crate::system::razer::narrow_rule_script(etc, "/sys", "/dev", "/run");
    format!("{keyboards}\n{razer}")
}

/// The PC the fixes go to.
pub struct Target<'a> {
    /// /etc, or a test folder.
    pub etc: &'a Path,
    /// power-profiles-daemon has a performance mode (it goes through it, no password).
    pub power_profiles: bool,
    pub pacman: bool,
    /// A package can bring the whole system up to date if it needs to (not when the trial
    /// says that update would break the desktop).
    pub full_update: bool,
    /// Vulkan packages of its cards.
    pub vulkan: &'a [&'a str],
}

/// What `fix` does as root (None: nothing). Err: not possible on this PC.
fn step(fix: Fix, pc: &Target) -> CoreResult<Option<String>> {
    let etc = pc.etc.to_string_lossy();
    let no_pacman = || {
        CoreError::message(t(
            "Mettez le système à jour avec son gestionnaire de paquets.",
            "Update the system with its package manager.",
        ))
    };
    Ok(Some(match fix {
        Fix::SystemUpdate if pc.pacman => "last1_pacman_wait\npacman -Syu --noconfirm".into(),
        Fix::SystemUpdate => return Err(no_pacman()),
        // loaded every boot, open to every user (Proton opens it as the player). Goes
        // through our own service that asks for it by name: systemd-modules-load honors
        // `blacklist ntsync` in modprobe.d and silently skips it (module-util.c,
        // KMOD_PROBE_APPLY_BLACKLIST). modprobe --ignore-install also gets past
        // `install ntsync /bin/false`
        Fix::Ntsync => format!(
            r#"mkdir -p {etc}/modules-load.d {etc}/udev/rules.d {etc}/systemd/system
echo ntsync > {etc}/modules-load.d/last1-panel-ntsync.conf
echo 'KERNEL=="ntsync", MODE="0666"' > {etc}/udev/rules.d/99-last1-panel-ntsync.rules
cat > {etc}/systemd/system/last1-panel-ntsync.service <<'UNIT'
{NTSYNC_UNIT}UNIT
systemctl daemon-reload
systemctl enable last1-panel-ntsync.service
modprobe --ignore-install ntsync
chmod 0666 /dev/ntsync"#
        ),
        // 12 GB for NVIDIA and Mesa (AMD, Intel), same as go-to-linux, old values replaced.
        // Read at login by pam_env (/etc/environment) and by the session's systemd manager
        // (environment.d: uwsm, Plasma, stuff systemd starts), however Steam gets started
        Fix::ShaderCache => format!(
            r#"touch {etc}/environment
if [ -s {etc}/environment ] && [ -n "$(tail -c 1 {etc}/environment)" ]; then echo >> {etc}/environment; fi
sed -i -e '/^# Last1 Panel : cache des shaders/d' -e '/^[[:space:]]*\(export[[:space:]]\{{1,\}}\)\{{0,1\}}__GL_SHADER_DISK_CACHE_SIZE=/d' -e '/^[[:space:]]*\(export[[:space:]]\{{1,\}}\)\{{0,1\}}MESA_SHADER_CACHE_MAX_SIZE=/d' -e '/^[[:space:]]*\(export[[:space:]]\{{1,\}}\)\{{0,1\}}__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=/d' {etc}/environment
printf '%s\n' '# Last1 Panel : cache des shaders de 12 Go' '__GL_SHADER_DISK_CACHE_SIZE=12000000000' '__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1' 'MESA_SHADER_CACHE_MAX_SIZE=12G' >> {etc}/environment
mkdir -p {etc}/environment.d
printf '%s\n' '__GL_SHADER_DISK_CACHE_SIZE=12000000000' '__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1' 'MESA_SHADER_CACHE_MAX_SIZE=12G' > {etc}/environment.d/90-last1-panel-shader-cache.conf"#
        ),
        // same as SteamOS
        Fix::SplitLock => format!(
            r#"mkdir -p {etc}/sysctl.d
echo 'kernel.split_lock_mitigate = 0' > {etc}/sysctl.d/99-last1-panel-split-lock.conf
sysctl -q -w kernel.split_lock_mitigate=0"#
        ),
        // every boot (udev rule, as soon as the driver shows up) and right now
        Fix::X3dCache => format!(
            r#"mkdir -p {etc}/udev/rules.d
echo 'ACTION=="add|bind", SUBSYSTEM=="platform", DRIVER=="amd_x3d_vcache", ATTR{{amd_x3d_mode}}="cache"' > {etc}/udev/rules.d/99-last1-panel-x3d.rules
for f in /sys/bus/platform/drivers/amd_x3d_vcache/*/amd_x3d_mode; do if [ -e "$f" ]; then echo cache > "$f"; fi; done"#
        ),
        // back to the kernel scheduler: no more sched_ext (CachyOS scx_loader or Arch
        // scx.service), not at boot, not now. The service that started it is read from
        // its process cgroup (scx_loader, scx, or a homemade one), then stopped, disabled
        // and masked (no boot, no D-Bus, no restart). Checked after, the error says what
        // keeps bringing it back
        Fix::Scheduler => format!(
            r#"units="scx_loader.service scx.service"
for pid in $(pgrep '^scx_'); do
  unit=$(sed -n 's|^0::/system.slice/\([^/]*\.service\).*|\1|p' "/proc/$pid/cgroup" 2>/dev/null)
  if [ -n "$unit" ]; then units="$units $unit"; fi
done
for unit in $units; do
  systemctl disable --now "$unit" 2>/dev/null || true
  systemctl mask "$unit" 2>/dev/null || true
done
pkill '^scx_' || true
sleep 2
if [ "$(cat /sys/kernel/sched_ext/state 2>/dev/null)" = enabled ]; then
  for pid in $(pgrep '^scx_'); do echo "$(cat /proc/$pid/comm) $(cat /proc/$pid/cgroup)" >&2; done
  echo "{}" >&2
  exit 1
fi"#,
            t("L'ordonnanceur se relance tout seul.", "The scheduler keeps coming back by itself.")
        ),
        // no performance mode in power-profiles-daemon: set the governor every boot
        // (tmpfiles) and right now. The diagnostic never offers this on a laptop
        Fix::Performance if !pc.power_profiles => format!(
            r#"mkdir -p {etc}/tmpfiles.d
echo 'w /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor - - - - performance' > {etc}/tmpfiles.d/last1-panel-performance.conf
for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do if [ -e "$f" ]; then echo performance > "$f"; fi; done"#
        ),
        // GameMode: installed if missing (lib32-gamemode for 32-bit games), then the user
        // who clicked (PKEXEC_UID) goes in its group, or its polkit rule won't change the
        // cpu governor. Works right away, polkit rereads groups on every request
        Fix::GameMode => format!(
            r#"{}user=$(id -nu "$PKEXEC_UID")
if getent group gamemode >/dev/null; then
  id -nG "$user" | tr ' ' '\n' | grep -qx gamemode || gpasswd -a "$user" gamemode >/dev/null
  id -nG "$user" | tr ' ' '\n' | grep -qx gamemode || {{ echo "{}" >&2; exit 1; }}
fi"#,
            if pc.pacman {
                "if ! command -v gamemoderun >/dev/null; then last1_pacman_wait; pacman -S --needed --noconfirm gamemode lib32-gamemode || last1_install gamemode; fi\n"
            } else {
                ""
            },
            t(
                "Votre compte n'a pas pu entrer dans le groupe de GameMode.",
                "Your account couldn't join GameMode's group."
            )
        ),
        // lib32-mangohud for 32-bit games, MangoHud alone without multilib, and with a
        // system update if the package list is too old (same as LACT)
        Fix::InstallMangoHud if pc.pacman => {
            "last1_pacman_wait\npacman -S --needed --noconfirm mangohud lib32-mangohud || last1_install mangohud".into()
        }
        Fix::InstallMangoHud => {
            return Err(CoreError::message(t(
                "Installez MangoHud avec le gestionnaire de paquets du système.",
                "Install MangoHud with the system's package manager.",
            )));
        }
        // zram like CachyOS (ram sized, zstd, before disk swap). Our own drop-in sets the
        // size even if a smaller zram was configured. Rebuilt right away if free ram can
        // take back what's in it, else on reboot. The setup service only creates the
        // device, dev-zram0.swap is what turns it on (swapon). Checked at the end, error
        // otherwise.
        // vm.swappiness 10 like go-to-linux: file cache goes before the game's memory
        // (at 150 the game got compressed and the already maxed cpu kept decompressing it)
        Fix::Zram => {
            if !pc.pacman && !Path::new(ZRAM_GENERATOR).exists() {
                return Err(CoreError::message(t(
                    "Installez zram-generator avec le gestionnaire de paquets du système.",
                    "Install zram-generator with the system's package manager.",
                )));
            }
            format!(
                r#"if [ ! -e {ZRAM_GENERATOR} ]; then last1_install zram-generator; fi
# 16 GB or less: twice the ram (zstd does about 3:1, games fill it up),
# above that: same as the ram
total=$(awk '/^MemTotal/{{print $2}}' /proc/meminfo)
if [ "$total" -le 17000000 ]; then zsize='ram * 2'; target=$((total * 2)); else zsize='ram'; target=$total; fi
if [ ! -e {etc}/systemd/zram-generator.conf ]; then mkdir -p {etc}/systemd; printf '%s\n' '[zram0]' "zram-size = $zsize" 'compression-algorithm = zstd' 'swap-priority = 100' > {etc}/systemd/zram-generator.conf; fi
mkdir -p {etc}/systemd/zram-generator.conf.d
printf '%s\n' '[zram0]' "zram-size = $zsize" 'compression-algorithm = zstd' 'swap-priority = 100' > {etc}/systemd/zram-generator.conf.d/99-last1-panel.conf
mkdir -p {etc}/sysctl.d
printf '%s\n' 'vm.swappiness = 10' 'vm.page-cluster = 0' > {etc}/sysctl.d/99-last1-panel-zram.conf
sysctl -q -p {etc}/sysctl.d/99-last1-panel-zram.conf
systemctl daemon-reload
size=$(awk '$1=="/dev/zram0"{{print $3}}' /proc/swaps); used=$(awk '$1=="/dev/zram0"{{print $4}}' /proc/swaps)
avail=$(awk '/^MemAvailable/{{print $2}}' /proc/meminfo)
if [ -n "$size" ] && [ "$size" -lt $((target * 9 / 10)) ] && [ "$used" -lt "$avail" ]; then swapoff /dev/zram0 && systemctl restart systemd-zram-setup@zram0.service || true; fi
systemctl start dev-zram0.swap || systemctl start swap.target
if ! grep -q '^/dev/zram' /proc/swaps; then journalctl -b -u systemd-zram-setup@zram0 -n 2 -q -o cat >&2; exit 1; fi
# disk swap as last resort (priority -2, under zram), every boot (fstab) and
# right now. Whatever's on it comes back to ram if it fits
if [ -f {etc}/fstab ] && awk '$0 !~ /^[[:space:]]*#/ && $3 == "swap" && $4 !~ /pri=-2([^0-9]|$)/ {{found = 1}} END {{exit !found}}' {etc}/fstab; then
  cp {etc}/fstab {etc}/fstab.last1-panel.bak
  awk 'BEGIN {{OFS = "\t"}} $0 !~ /^[[:space:]]*#/ && $3 == "swap" {{ if ($4 ~ /pri=/) sub(/pri=-?[0-9]+/, "pri=-2", $4); else $4 = $4 ",pri=-2" }} {{print}}' {etc}/fstab.last1-panel.bak > {etc}/fstab
  systemctl daemon-reload
fi
awk 'NR > 1 && $1 !~ /^\/dev\/zram/ {{print $1, $4}}' /proc/swaps | while read -r disk used; do
  avail=$(awk '/^MemAvailable/{{print $2}}' /proc/meminfo)
  if [ "$used" -lt $((avail * 4 / 5)) ]; then swapoff "$disk" && swapon -p -2 "$disk" || true; fi
done"#
            )
        }
        // Vulkan drivers for the PC's cards (64 and 32 bit), with a system update if the
        // package list is too old
        Fix::VulkanDriver if pc.pacman && !pc.vulkan.is_empty() => format!("last1_install {}", pc.vulkan.join(" ")),
        Fix::VulkanDriver => return Err(no_pacman()),
        // for next boot: driver options, copied into the initramfs too (the gpu driver
        // often loads from there). CachyOS with Limine has its own tool: no presets there,
        // `mkinitcpio -P` fails. The options stay only if that worked, and end with the line
        // diagnostic::psr_off trusts: a file older versions left after a failed rebuild has
        // no effect
        Fix::PanelSelfRefresh => format!(
            r#"mkdir -p {etc}/modprobe.d
conf={etc}/modprobe.d/{PSR_FILE}
printf '%s\n' '# Last1 Panel : Panel Self Refresh coupé (quadrillage, image figée)' 'options i915 enable_psr=0' 'options xe enable_psr=0' 'options amdgpu dcdebugmask=0x10' > "$conf"
rebuild=true
if command -v limine-mkinitcpio >/dev/null; then rebuild=limine-mkinitcpio
elif command -v mkinitcpio >/dev/null; then rebuild='mkinitcpio -P'
elif command -v dracut >/dev/null; then rebuild='dracut --regenerate-all -f'
elif command -v update-initramfs >/dev/null; then rebuild='update-initramfs -u -k all'; fi
$rebuild || {{ rm -f "$conf"; exit 1; }}
echo '{PSR_DONE}' >> "$conf""#
        ),
        // hand the cpu's long-term RAPL limit (PL1) to the player's user, every boot
        // (tmpfiles) and now. Their session service lifts it while gaming
        // (power_limit.rs), the only one it writes: the short-term and peak ones stay root's
        Fix::CpuPowerLimit => format!(
            r#"user=$(id -nu "$PKEXEC_UID")
mkdir -p {etc}/tmpfiles.d
conf={etc}/tmpfiles.d/last1-panel-power-limit.conf
echo '# Last1 Panel : limite de puissance longue du processeur relevée le temps des jeux' > "$conf"
for name in /sys/class/powercap/intel-rapl:0/constraint_*_name /sys/class/powercap/intel-rapl-mmio:0/constraint_*_name; do
  if [ "$(cat "$name" 2>/dev/null)" = long_term ] && [ -e "${{name%_name}}_power_limit_uw" ]; then
    echo "z ${{name%_name}}_power_limit_uw 0644 $user root -" >> "$conf"
  fi
done
grep -q '^z ' "$conf" || {{ rm -f "$conf"; echo "{}" >&2; exit 1; }}
systemd-tmpfiles --create "$conf""#,
            t("Ce processeur n'a pas de limite réglable.", "This CPU has no adjustable limit.")
        ),
        // LACT service (keeps the card's power limit across boots), the limit itself is
        // set after that with no password
        Fix::GpuPowerMax => format!(
            "{}systemctl enable --now lactd.service",
            if pc.pacman { "command -v lact >/dev/null || last1_install lact\n" } else { "" }
        ),
        // Razer laptop EC (hidraw) for the logged-in user
        Fix::RazerCooling => format!(
            "mkdir -p {etc}/udev/rules.d\ncat > {etc}/udev/rules.d/70-last1-panel-razer.rules <<'RULES'\n{}RULES\nudevadm control --reload\nudevadm trigger --subsystem-match=hidraw --action=change\nudevadm settle || true",
            crate::system::razer::udev_rule()
        ),
        Fix::Performance | Fix::LowLatency | Fix::WrapGames | Fix::Restart | Fix::HyprlandLua | Fix::GameTextures => {
            return Ok(None);
        }
    }))
}

/// Everything in `fixes` that needs root, with one password. Returns those that didn't work,
/// and why: the others are done. Err: nothing was touched (password refused).
pub fn apply(exec: &dyn Exec, fixes: &[Fix], pc: &Target) -> CoreResult<Vec<(Fix, String)>> {
    let mut failed = Vec::new();
    let mut steps = Vec::new();
    // system first: on Arch nothing installs on a half-updated system
    let (update, rest): (Vec<Fix>, Vec<Fix>) = fixes.iter().partition(|fix| **fix == Fix::SystemUpdate);
    for fix in update.into_iter().chain(rest) {
        match step(fix, pc) {
            Ok(Some(step)) => steps.push((fix, step)),
            Ok(None) => {}
            Err(error) => failed.push((fix, error.to_string())),
        }
    }
    if !steps.is_empty() {
        let output = run_as_root(exec, &root_script(&steps, pc))?;
        failed.extend(failures(&steps, &output));
    }
    Ok(failed)
}

/// Starts the lines where the script says what it's at.
const STEP: &str = "last1-fix";

/// One script for all the steps, each in its own shell. The name of a step comes before its
/// errors (stderr), and with its exit code once it's over (stdout).
fn root_script(steps: &[(Fix, String)], pc: &Target) -> String {
    let mut script = String::new();
    if steps.iter().any(|(_, step)| step.contains("last1_")) {
        script = format!("{}\n", installer(PACMAN_LOCK, pc.full_update));
    }
    // before the steps, one of them writes the Razer rule again
    script += &(old_rules_script(&pc.etc.to_string_lossy()) + "\n");
    for (fix, step) in steps {
        script += &format!(
            "printf '\\n%s\\n' '{STEP} {fix:?}' >&2\n(\nset -e\n{step}\n)\nprintf '\\n%s\\n' \"{STEP} {fix:?} $?\"\n"
        );
    }
    script + "exit 0\n"
}

/// Steps the script didn't get through, and why.
fn failures(steps: &[(Fix, String)], output: &Output) -> Vec<(Fix, String)> {
    let done = |fix: Fix| output.stdout.lines().any(|line| line == format!("{STEP} {fix:?} 0"));
    let errors = |fix: Fix| {
        let lines = output.stderr.lines().skip_while(|line| *line != format!("{STEP} {fix:?}")).skip(1);
        lines.take_while(|line| !line.starts_with(STEP)).collect::<Vec<_>>().join("\n")
    };
    steps.iter().map(|(fix, _)| *fix).filter(|fix| !done(*fix)).map(|fix| (fix, reason(&errors(fix)))).collect()
}

/// The most a root script takes: an hour waiting for another install, then a whole system
/// update on a slow connection.
pub const ROOT_TIMEOUT: Duration = Duration::from_secs(3 * 3600);

/// Runs a script that does one thing as root.
pub fn as_root(exec: &dyn Exec, script: &str) -> CoreResult<()> {
    let output = run_as_root(exec, script)?;
    if output.success() { Ok(()) } else { Err(CoreError::message(reason(&output.stderr))) }
}

/// Runs `script` as root, the desktop asks for the password once. Never a full update that
/// would break the desktop (system_update.rs). Err: it didn't run, in plain words.
fn run_as_root(exec: &dyn Exec, script: &str) -> CoreResult<Output> {
    let script = crate::system::system_update::guarded(script);
    let output = exec.run("pkexec", &["/bin/sh".into(), "-c".into(), script])?;
    // password prompt closed (126), or none could be shown (127)
    if output.status != 126 && output.status != 127 {
        return Ok(output);
    }
    Err(CoreError::message(if output.stderr.contains("authentication agent") {
        t(
            "Ce bureau n'a pas de fenêtre de mot de passe (agent polkit, hyprpolkitagent sous Hyprland) : rien n'a changé.",
            "This desktop has no password window (polkit agent, hyprpolkitagent on Hyprland): nothing changed.",
        )
    } else {
        t("Mot de passe non donné : rien n'a changé.", "No password given: nothing changed.")
    }))
}

/// Why a script failed, from its errors.
fn reason(errors: &str) -> String {
    if errors.contains("unable to lock database") {
        return t(
            "Une autre installation de paquets n'a pas fini. Réessayez dans quelques minutes.",
            "Another package install hasn't finished. Try again in a few minutes.",
        );
    }
    if errors.contains("Could not resolve host") {
        return t(
            "Le PC n'a pas accès à Internet. Réessayez une fois connecté.",
            "The PC has no internet access. Try again once it's online.",
        );
    }
    let lines: Vec<&str> = errors.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    if lines.is_empty() {
        return t("Le PC l'a refusé sans dire pourquoi.", "The PC refused it without saying why.");
    }
    lines[lines.len().saturating_sub(3)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeExec, Output};
    use std::fs;
    use std::process::Command;

    const ALL: [Fix; 18] = [
        Fix::GameMode,
        Fix::PanelSelfRefresh,
        Fix::CpuPowerLimit,
        Fix::GpuPowerMax,
        Fix::RazerCooling,
        Fix::Performance,
        Fix::Ntsync,
        Fix::ShaderCache,
        Fix::SplitLock,
        Fix::X3dCache,
        Fix::Scheduler,
        Fix::InstallMangoHud,
        Fix::LowLatency,
        Fix::WrapGames,
        Fix::Zram,
        Fix::Restart,
        Fix::VulkanDriver,
        Fix::SystemUpdate,
    ];

    /// PC with a Radeon and no power-profiles-daemon.
    fn pc(etc: &str) -> Target<'_> {
        let vulkan = &["vulkan-radeon", "lib32-vulkan-radeon"];
        Target { etc: Path::new(etc), power_profiles: false, pacman: true, full_update: true, vulkan }
    }

    /// Fake tools ahead of the real ones: name and body.
    struct Tools(tempfile::TempDir);

    impl Tools {
        fn new(tools: &[(&str, &str)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            for (name, body) in tools {
                let path = dir.path().join(name);
                fs::write(&path, format!("#!/bin/sh\n{body}\n").replace("DIR", &dir.path().to_string_lossy())).unwrap();
                fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            }
            Self(dir)
        }

        fn shell(&self, script: &str) -> Command {
            let mut shell = Command::new("/bin/sh");
            shell.args(["-c", script]).env("PATH", format!("{}:/usr/bin:/bin", self.0.path().display()));
            shell
        }

        /// What the fake tools noted.
        fn calls(&self) -> String {
            fs::read_to_string(self.0.path().join("calls")).unwrap_or_default()
        }
    }

    /// pkexec that runs the script for real, with the fake tools.
    impl Exec for Tools {
        fn run(&self, program: &str, args: &[String]) -> CoreResult<Output> {
            assert_eq!((program, args[0].as_str(), args[1].as_str()), ("pkexec", "/bin/sh", "-c"));
            let output = self.shell(&args[2]).env("PKEXEC_UID", "1000").output()?;
            Ok(Output {
                status: output.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            })
        }

        fn which(&self, _: &str) -> Option<std::path::PathBuf> {
            None
        }
    }

    #[test]
    fn every_system_fix_has_its_step() {
        let steps: Vec<(Fix, String)> =
            ALL.iter().filter_map(|fix| Some((*fix, step(*fix, &pc("/etc")).unwrap()?))).collect();
        let script = root_script(&steps, &pc("/etc"));
        for expected in [
            "/etc/modules-load.d/last1-panel-ntsync.conf",
            "/etc/udev/rules.d/99-last1-panel-ntsync.rules",
            "/etc/systemd/system/last1-panel-ntsync.service",
            "systemctl enable last1-panel-ntsync.service",
            "ExecStart=modprobe --ignore-install ntsync",
            "__GL_SHADER_DISK_CACHE_SIZE=12000000000",
            "/etc/environment.d/90-last1-panel-shader-cache.conf",
            "kernel.split_lock_mitigate = 0",
            "/etc/udev/rules.d/99-last1-panel-x3d.rules",
            "systemctl disable --now",
            "systemctl mask",
            "/proc/$pid/cgroup",
            "/etc/tmpfiles.d/last1-panel-performance.conf",
            "pacman -S --needed --noconfirm mangohud lib32-mangohud || last1_install mangohud",
            "/etc/systemd/zram-generator.conf",
            "systemctl start dev-zram0.swap",
            "last1_install vulkan-radeon lib32-vulkan-radeon",
            "pacman -S --needed --noconfirm gamemode lib32-gamemode",
            "gpasswd -a \"$user\" gamemode",
            "/etc/modprobe.d/99-last1-panel-psr.conf",
            "options i915 enable_psr=0",
            "/etc/tmpfiles.d/last1-panel-power-limit.conf",
            "= long_term ]",
            "systemd-tmpfiles --create",
            "rm -f /etc/udev/rules.d/70-last1-panel-input.rules",
            "systemctl enable --now lactd.service",
            "/etc/udev/rules.d/70-last1-panel-razer.rules",
            "setfacl -b \"/dev/${node##*/}\"",
            "udevadm trigger --subsystem-match=hidraw",
        ] {
            assert!(script.contains(expected), "{expected}\n{script}");
        }
        // an older Razer rule comes down before the fix writes ours over it
        let at = |text: &str| script.find(text).unwrap();
        assert!(at("setfacl -b \"/dev/${node##*/}\"") < at("70-last1-panel-razer.rules <<"), "{script}");
        // only the long-term cpu limit goes to the player, not every RAPL constraint
        assert!(!script.contains("constraint_*_power_limit_uw"), "{script}");
        // the shell parses it fine
        let check = Command::new("/bin/sh").args(["-n", "-c", &script]).status().unwrap();
        assert!(check.success());
        // Last1 Panel settings, or a performance mode that goes through
        // power-profiles-daemon: no password
        let daemon = Target { power_profiles: true, ..pc("/etc") };
        for fix in [Fix::Performance, Fix::LowLatency, Fix::WrapGames] {
            assert_eq!(step(fix, &daemon).unwrap(), None);
        }
        // no pacman, MangoHud can't be installed from here
        assert!(step(Fix::InstallMangoHud, &Target { pacman: false, ..pc("/etc") }).is_err());
    }

    /// One fix fails, the ones around it are done, and we know which and why.
    #[test]
    fn a_fix_that_fails_does_not_stop_the_others() {
        let etc = tempfile::tempdir().unwrap();
        let pc = pc(etc.path().to_str().unwrap());
        let tools = Tools::new(&[
            ("pgrep", "exit 1"),
            (
                "pacman",
                "[ \"$1\" = -Q ] && exit 1\necho \"pacman $*\" >> DIR/calls\n[ \"$1\" = -S ] || { echo 'conflicting files' >&2; exit 1; }",
            ),
            ("systemctl", "exit 0"),
            ("modprobe", "echo 'Module ntsync not found' >&2; exit 1"),
            ("sysctl", "echo \"sysctl $*\" >> DIR/calls"),
        ]);
        let fixes =
            [Fix::Ntsync, Fix::SplitLock, Fix::LowLatency, Fix::VulkanDriver, Fix::ShaderCache, Fix::SystemUpdate];
        let failed = apply(&tools, &fixes, &pc).unwrap();
        assert_eq!(
            failed,
            [
                (Fix::SystemUpdate, "conflicting files".to_string()),
                (Fix::Ntsync, "Module ntsync not found".to_string())
            ]
        );
        assert_eq!(
            tools.calls(),
            "pacman -Syu --noconfirm\nsysctl -q -w kernel.split_lock_mitigate=0\npacman -S --needed --noconfirm vulkan-radeon lib32-vulkan-radeon\n"
        );
        assert!(etc.path().join("sysctl.d/99-last1-panel-split-lock.conf").exists());
        assert!(etc.path().join("environment.d/90-last1-panel-shader-cache.conf").exists());

        // not possible here: said, the rest is done
        let failed = apply(&tools, &[Fix::InstallMangoHud, Fix::SplitLock], &Target { pacman: false, ..pc }).unwrap();
        assert_eq!(failed.iter().map(|(fix, _)| *fix).collect::<Vec<_>>(), [Fix::InstallMangoHud]);
        // an update this PC holds back never comes in through a package that isn't there anymore
        let old_lists = Tools::new(&[
            ("pgrep", "exit 1"),
            ("pacman", "[ \"$1\" = -Q ] && exit 1\necho \"pacman $*\" >> DIR/calls\n[ \"$1\" = -Syu ]"),
        ]);
        assert_eq!(apply(&old_lists, &[Fix::VulkanDriver], &pc).unwrap(), []);
        assert!(old_lists.calls().contains("pacman -Syu"), "{}", old_lists.calls());
        fs::remove_file(old_lists.0.path().join("calls")).unwrap();
        let held = Target { full_update: false, ..pc };
        assert_eq!(apply(&old_lists, &[Fix::VulkanDriver], &held).unwrap().len(), 1);
        assert!(!old_lists.calls().contains("pacman -Syu"), "{}", old_lists.calls());
        // password refused: nothing was touched
        let refused = FakeExec::new().on_output("pkexec", Output { status: 126, ..Output::default() });
        assert!(apply(&refused, &fixes, &pc).is_err());
    }

    /// The options count only once the boot image has them. CachyOS with Limine rebuilds it
    /// with its own tool.
    #[test]
    fn panel_self_refresh_stays_off_only_if_the_boot_image_was_rebuilt() {
        use crate::system::diagnostic::psr_off;
        let etc = tempfile::tempdir().unwrap();
        let pc = pc(etc.path().to_str().unwrap());
        let modprobe_d = etc.path().join("modprobe.d");
        let no_presets = ("mkinitcpio", "echo 'No presets found in /etc/mkinitcpio.d' >&2; exit 1");
        let broken = Tools::new(&[no_presets, ("limine-mkinitcpio", "echo 'Boot partition is full' >&2; exit 1")]);
        let failed = apply(&broken, &[Fix::PanelSelfRefresh], &pc).unwrap();
        assert_eq!(failed, [(Fix::PanelSelfRefresh, "Boot partition is full".to_string())]);
        assert!(!psr_off(Path::new("/dev/null"), &modprobe_d, false));

        let limine = Tools::new(&[no_presets, ("limine-mkinitcpio", "echo rebuilt >> DIR/calls")]);
        assert_eq!(apply(&limine, &[Fix::PanelSelfRefresh], &pc).unwrap(), []);
        assert_eq!(limine.calls(), "rebuilt\n");
        assert!(psr_off(Path::new("/dev/null"), &modprobe_d, true));
    }

    /// An install already running gets waited for, whatever its program is called. A lock
    /// nobody holds gets removed.
    #[test]
    fn another_package_install_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let lock = dir.path().join("db.lck");
        // fake pgrep: a known package manager runs while the running file exists,
        // fake sleep: the first wait ends the install, notes whether its lock was still there
        let running = dir.path().join("running");
        let holder = dir.path().join("holder");
        for (tool, body) in [
            ("pgrep", format!("[ -e {} ]", running.display())),
            (
                "sleep",
                format!(
                    "[ -e {0} ] && echo waited >> {1}/calls; rm -f {2}\nif [ -e {3} ]; then pid=$(cat {3}); kill $pid; while [ -e /proc/$pid/fd/0 ]; do :; done; fi",
                    lock.display(),
                    dir.path().display(),
                    running.display(),
                    holder.display()
                ),
            ),
        ] {
            let path = bin.join(tool);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let wait = format!("{}\nlast1_pacman_wait", installer(&lock.to_string_lossy(), true));
        let run = || Command::new("/bin/sh").args(["-c", &wait]).env("PATH", &path).status().unwrap().success();
        let waited = || fs::read_to_string(dir.path().join("calls")).unwrap_or_default().lines().count();

        // an install running: waited for, then its lock is gone
        fs::write(&lock, "").unwrap();
        fs::write(&running, "").unwrap();
        assert!(run());
        assert_eq!(waited(), 1);
        assert!(!lock.exists());
        // a lock with nobody behind it: removed without waiting
        fs::write(&lock, "").unwrap();
        assert!(run());
        assert_eq!(waited(), 1);
        assert!(!lock.exists());
        // a program we don't know holds it open, like libalpm does: waited for too
        let file = fs::File::create(&lock).unwrap();
        let mut install = Command::new("/bin/sleep").arg("60").stdin(file).spawn().unwrap();
        fs::write(&holder, install.id().to_string()).unwrap();
        assert!(run());
        assert!(install.try_wait().unwrap().is_some_and(|status| !status.success()));
        assert_eq!(waited(), 2);
        assert!(!lock.exists());
        // nothing to install, none of that
        assert!(!root_script(&[(Fix::SplitLock, "true".into())], &pc("/etc")).contains("db.lck"));
    }

    /// What went wrong with the password or another install is said in plain words.
    #[test]
    fn a_refused_root_script_says_why() {
        let run = |status, stderr: &str| {
            let exec =
                FakeExec::new().on_output("pkexec", Output { status, stderr: stderr.to_string(), ..Output::default() });
            as_root(&exec, &install_script("lact")).map_err(|error| error.to_string())
        };
        assert!(run(0, "warning: something").is_ok());
        assert!(
            run(126, "Error executing command as another user: Request dismissed")
                .unwrap_err()
                .contains("Mot de passe non donné")
        );
        assert!(
            run(127, "Error executing command as another user: No authentication agent found.")
                .unwrap_err()
                .contains("agent polkit")
        );
        assert!(
            run(1, "error: failed to init transaction (unable to lock database)")
                .unwrap_err()
                .contains("Une autre installation")
        );
        assert!(run(1, "error: target not found: lact").unwrap_err().contains("target not found"));
    }

    #[test]
    fn ntsync_boot_service_is_written() {
        // run the real script with fake systemctl, modprobe and chmod (logged to calls):
        // service gets written, then enabled
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        for tool in ["systemctl", "modprobe", "chmod"] {
            let path = bin.join(tool);
            fs::write(&path, format!("#!/bin/sh\necho \"{tool} $*\" >> {}/calls\n", dir.path().display())).unwrap();
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let etc = dir.path().join("etc");
        let script = step(Fix::Ntsync, &pc(etc.to_str().unwrap())).unwrap().unwrap();
        let path = format!("{}:/usr/bin:/bin", bin.display());
        assert!(Command::new("/bin/sh").args(["-c", &script]).env("PATH", path).status().unwrap().success());
        let unit = fs::read_to_string(etc.join("systemd/system/last1-panel-ntsync.service")).unwrap();
        assert_eq!(unit, NTSYNC_UNIT);
        assert_eq!(fs::read_to_string(etc.join("modules-load.d/last1-panel-ntsync.conf")).unwrap(), "ntsync\n");
        let calls = fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(
            calls,
            "systemctl daemon-reload\nsystemctl enable last1-panel-ntsync.service\nmodprobe --ignore-install ntsync\nchmod 0666 /dev/ntsync\n"
        );
    }

    #[test]
    fn gamemode_group_is_given_to_the_account() {
        // run the real script with fake id, getent and gpasswd:
        // the PKEXEC_UID user gets added to the group, only once
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let groups = dir.path().join("groups");
        fs::write(&groups, "alice wheel\n").unwrap();
        let tools = [
            (
                "id",
                format!("if [ \"$1\" = -nu ]; then [ \"$2\" = 1000 ] && echo alice; else cat {}; fi", groups.display()),
            ),
            ("getent", "exit 0".to_string()),
            (
                "gpasswd",
                format!(
                    "echo \"gpasswd $*\" >> {0}/calls; echo \"alice wheel gamemode\" > {1}",
                    dir.path().display(),
                    groups.display()
                ),
            ),
        ];
        for (tool, body) in tools {
            let path = bin.join(tool);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let script = step(Fix::GameMode, &Target { pacman: false, ..pc("/etc") }).unwrap().unwrap();
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let run = || {
            Command::new("/bin/sh").args(["-c", &script]).env("PATH", &path).env("PKEXEC_UID", "1000").status().unwrap()
        };
        assert!(run().success());
        assert!(run().success());
        assert_eq!(fs::read_to_string(dir.path().join("calls")).unwrap(), "gpasswd -a alice gamemode\n");
    }

    #[test]
    fn scheduler_service_is_read_from_its_cgroup() {
        // the script's sed expression, run as is
        let script = step(Fix::Scheduler, &pc("/etc")).unwrap().unwrap();
        let start = script.find("sed -n '").unwrap() + "sed -n '".len();
        let expression = &script[start..start + script[start..].find('\'').unwrap()];
        let dir = tempfile::tempdir().unwrap();
        let unit = |cgroup: &str| {
            let file = dir.path().join("cgroup");
            fs::write(&file, cgroup).unwrap();
            let output = Command::new("sed").args(["-n", expression]).arg(&file).output().unwrap();
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        assert_eq!(unit("0::/system.slice/scx_loader.service\n"), "scx_loader.service");
        assert_eq!(unit("0::/system.slice/scx-lavd.service/payload\n"), "scx-lavd.service");
        assert_eq!(unit("0::/user.slice/user-1000.slice/session-2.scope\n"), "");
    }

    #[test]
    fn shader_cache_replaces_old_values_once() {
        let dir = tempfile::tempdir().unwrap();
        let environment = dir.path().join("environment");
        // no trailing newline, with an old value
        fs::write(&environment, "PATH=/usr/bin\nexport __GL_SHADER_DISK_CACHE_SIZE=1000\nEDITOR=nano").unwrap();
        let script = step(Fix::ShaderCache, &pc(dir.path().to_str().unwrap())).unwrap().unwrap();
        for _ in 0..2 {
            assert!(Command::new("/bin/sh").args(["-c", &script]).status().unwrap().success());
        }
        let text = fs::read_to_string(&environment).unwrap();
        assert_eq!(text.matches("# Last1 Panel").count(), 1);
        assert_eq!(
            text.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>(),
            [
                "PATH=/usr/bin",
                "EDITOR=nano",
                "__GL_SHADER_DISK_CACHE_SIZE=12000000000",
                "__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1",
                "MESA_SHADER_CACHE_MAX_SIZE=12G"
            ]
        );
        assert_eq!(
            crate::system::diagnostic::environment_value(&text, "MESA_SHADER_CACHE_MAX_SIZE").as_deref(),
            Some("12G")
        );
        // and for the session's systemd manager
        let session = fs::read_to_string(dir.path().join("environment.d/90-last1-panel-shader-cache.conf")).unwrap();
        assert_eq!(
            session,
            "__GL_SHADER_DISK_CACHE_SIZE=12000000000\n__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1\nMESA_SHADER_CACHE_MAX_SIZE=12G\n"
        );
    }
}
