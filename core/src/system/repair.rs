//! One-click system fixes offered by the diagnostic: the same settings go-to-linux sets
//! at install, in files we own (`...last1-panel...`). Everything that needs root goes
//! through one script run by pkexec, so the password is asked once, even for "fix all".

use crate::error::{CoreError, CoreResult};
use crate::exec::Exec;
use crate::i18n::t;
use crate::system::diagnostic::Fix;
use std::path::Path;
use std::time::Duration;

const ZRAM_GENERATOR: &str = "/usr/lib/systemd/system-generators/zram-generator";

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

/// Before installing packages: wait for another install still running (an unfinished
/// update, pacman in a terminal, Shelly), one hour max. The lock is taken away only when
/// nobody has it open (libalpm keeps it open until it's done, whatever the program) and no
/// known package manager runs: that's a program killed mid-install, and pacman fails with
/// `unable to lock database` until it's gone. Same rule as go-to-linux.
fn pacman_wait(lock: &str) -> String {
    format!(
        r#"last1_busy() {{
  pgrep -x 'pacman|paru|yay|pikaur|packagekitd|pamac-daemon|octopi-helper|shelly' >/dev/null ||
    [ -n "$(find /proc/[0-9]*/fd -maxdepth 1 -lname "$(readlink -f {lock})" 2>/dev/null)" ]
}}
waited=0
while [ -e {lock} ]; do
  if ! last1_busy; then rm -f {lock}; break; fi
  if [ "$waited" -ge 3600 ]; then echo 'unable to lock database' >&2; exit 1; fi
  sleep 5
  waited=$((waited + 5))
done"#
    )
}

/// Script that installs `package`, once any other install is done, with a full update if
/// the package lists are too old.
pub fn install_script(package: &str) -> String {
    format!(
        "set -e\n{}\npacman -S --needed --noconfirm {package} || pacman -Syu --needed --noconfirm {package}",
        pacman_wait(PACMAN_LOCK)
    )
}

/// The most a root script takes: an hour waiting for another install, then a whole system
/// update on a slow connection.
pub const ROOT_TIMEOUT: Duration = Duration::from_secs(3 * 3600);

/// Runs `script` as root, the desktop asks for the password once. Never a full update that
/// would break the desktop (system_update.rs). The error says in plain words what kept it
/// from happening.
pub fn as_root(exec: &dyn Exec, script: &str) -> CoreResult<()> {
    let script = crate::system::system_update::guarded(script);
    let output = exec.run("pkexec", &["/bin/sh".into(), "-c".into(), script])?;
    if output.success() {
        return Ok(());
    }
    if refused(output.status) {
        return Err(CoreError::message(if output.stderr.contains("authentication agent") {
            t(
                "Ce bureau n'a pas de fenêtre de mot de passe (agent polkit, hyprpolkitagent sous Hyprland) : rien n'a changé.",
                "This desktop has no password window (polkit agent, hyprpolkitagent on Hyprland): nothing changed.",
            )
        } else {
            t("Mot de passe non donné : rien n'a changé.", "No password given: nothing changed.")
        }));
    }
    if output.stderr.contains("unable to lock database") {
        return Err(CoreError::message(t(
            "Une autre installation de paquets n'a pas fini : rien n'a changé. Réessayez dans quelques minutes.",
            "Another package install hasn't finished: nothing changed. Try again in a few minutes.",
        )));
    }
    Err(CoreError::ToolFailed { program: "pkexec".into(), detail: output.stderr.trim().to_string() })
}

/// Root script for `fixes` (None if nothing needs root). `etc` is /etc or a test folder.
/// `power_profiles`: power-profiles-daemon is there (performance mode goes through it,
/// no password). `pacman`: MangoHud installs through it.
pub fn root_script(
    fixes: &[Fix],
    etc: &Path,
    power_profiles: bool,
    pacman: bool,
    vulkan: &[&str],
) -> CoreResult<Option<String>> {
    let etc = etc.to_string_lossy();
    let mut parts: Vec<String> = Vec::new();
    let no_pacman = || {
        CoreError::message(t(
            "Mettez le système à jour avec son gestionnaire de paquets.",
            "Update the system with its package manager.",
        ))
    };

    // system first: on Arch nothing installs on a half-updated system
    if fixes.contains(&Fix::SystemUpdate) {
        if !pacman {
            return Err(no_pacman());
        }
        parts.push("pacman -Syu --noconfirm".into());
    }

    for fix in fixes {
        match fix {
            // loaded every boot, open to every user (Proton opens it as the player). Goes
            // through our own service that asks for it by name: systemd-modules-load honors
            // `blacklist ntsync` in modprobe.d and silently skips it (module-util.c,
            // KMOD_PROBE_APPLY_BLACKLIST). modprobe --ignore-install also gets past
            // `install ntsync /bin/false`
            Fix::Ntsync => parts.push(format!(
                r#"mkdir -p {etc}/modules-load.d {etc}/udev/rules.d {etc}/systemd/system
echo ntsync > {etc}/modules-load.d/last1-panel-ntsync.conf
echo 'KERNEL=="ntsync", MODE="0666"' > {etc}/udev/rules.d/99-last1-panel-ntsync.rules
cat > {etc}/systemd/system/last1-panel-ntsync.service <<'UNIT'
{NTSYNC_UNIT}UNIT
systemctl daemon-reload
systemctl enable last1-panel-ntsync.service
modprobe --ignore-install ntsync
chmod 0666 /dev/ntsync"#
            )),
            // 12 GB for NVIDIA and Mesa (AMD, Intel), same as go-to-linux, old values replaced.
            // Read at login by pam_env (/etc/environment) and by the session's systemd manager
            // (environment.d: uwsm, Plasma, stuff systemd starts), however Steam gets started
            Fix::ShaderCache => parts.push(format!(
                r#"touch {etc}/environment
if [ -s {etc}/environment ] && [ -n "$(tail -c 1 {etc}/environment)" ]; then echo >> {etc}/environment; fi
sed -i -e '/^# Last1 Panel : cache des shaders/d' -e '/^[[:space:]]*\(export[[:space:]]\{{1,\}}\)\{{0,1\}}__GL_SHADER_DISK_CACHE_SIZE=/d' -e '/^[[:space:]]*\(export[[:space:]]\{{1,\}}\)\{{0,1\}}MESA_SHADER_CACHE_MAX_SIZE=/d' -e '/^[[:space:]]*\(export[[:space:]]\{{1,\}}\)\{{0,1\}}__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=/d' {etc}/environment
printf '%s\n' '# Last1 Panel : cache des shaders de 12 Go' '__GL_SHADER_DISK_CACHE_SIZE=12000000000' '__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1' 'MESA_SHADER_CACHE_MAX_SIZE=12G' >> {etc}/environment
mkdir -p {etc}/environment.d
printf '%s\n' '__GL_SHADER_DISK_CACHE_SIZE=12000000000' '__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1' 'MESA_SHADER_CACHE_MAX_SIZE=12G' > {etc}/environment.d/90-last1-panel-shader-cache.conf"#
            )),
            // same as SteamOS
            Fix::SplitLock => parts.push(format!(
                r#"mkdir -p {etc}/sysctl.d
echo 'kernel.split_lock_mitigate = 0' > {etc}/sysctl.d/99-last1-panel-split-lock.conf
sysctl -q -w kernel.split_lock_mitigate=0"#
            )),
            // every boot (udev rule, as soon as the driver shows up) and right now
            Fix::X3dCache => parts.push(format!(
                r#"mkdir -p {etc}/udev/rules.d
echo 'ACTION=="add|bind", SUBSYSTEM=="platform", DRIVER=="amd_x3d_vcache", ATTR{{amd_x3d_mode}}="cache"' > {etc}/udev/rules.d/99-last1-panel-x3d.rules
for f in /sys/bus/platform/drivers/amd_x3d_vcache/*/amd_x3d_mode; do if [ -e "$f" ]; then echo cache > "$f"; fi; done"#
            )),
            // back to the kernel scheduler: no more sched_ext (CachyOS scx_loader or Arch
            // scx.service), not at boot, not now. The service that started it is read from
            // its process cgroup (scx_loader, scx, or a homemade one), then stopped, disabled
            // and masked (no boot, no D-Bus, no restart). Checked after, the error says what
            // keeps bringing it back
            Fix::Scheduler => parts.push(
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
  for pid in $(pgrep '^scx_'); do echo "relancé : $(cat /proc/$pid/comm) ($(cat /proc/$pid/cgroup))" >&2; done
  echo "l'ordonnanceur sched_ext est encore actif (services arrêtés : $units)" >&2
  exit 1
fi"#
                .to_string(),
            ),
            // no power-profiles-daemon: set the governor every boot (tmpfiles) and right now.
            // The diagnostic never offers this on a laptop
            Fix::Performance if !power_profiles => parts.push(format!(
                r#"mkdir -p {etc}/tmpfiles.d
echo 'w /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor - - - - performance' > {etc}/tmpfiles.d/last1-panel-performance.conf
for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do if [ -e "$f" ]; then echo performance > "$f"; fi; done"#
            )),
            // GameMode: installed if missing (lib32-gamemode for 32-bit games), then the user
            // who clicked (PKEXEC_UID) goes in its group, or its polkit rule won't change the
            // cpu governor. Works right away, polkit rereads groups on every request
            Fix::GameMode => {
                if pacman {
                    parts.push(
                        "command -v gamemoderun >/dev/null || pacman -S --needed --noconfirm gamemode lib32-gamemode || pacman -S --needed --noconfirm gamemode || pacman -Syu --needed --noconfirm gamemode"
                            .to_string(),
                    );
                }
                parts.push(
                    r#"user=$(id -nu "$PKEXEC_UID")
if getent group gamemode >/dev/null; then
  id -nG "$user" | tr ' ' '\n' | grep -qx gamemode || gpasswd -a "$user" gamemode >/dev/null
  id -nG "$user" | tr ' ' '\n' | grep -qx gamemode || { echo "$user n'est pas dans le groupe gamemode" >&2; exit 1; }
fi"#
                        .to_string(),
                );
            }
            // lib32-mangohud for 32-bit games, MangoHud alone without multilib, and with a
            // system update if the package list is too old (same as LACT)
            Fix::InstallMangoHud if pacman => parts.push(
                "pacman -S --needed --noconfirm mangohud lib32-mangohud || pacman -S --needed --noconfirm mangohud || pacman -Syu --needed --noconfirm mangohud"
                    .to_string(),
            ),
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
                if !pacman && !Path::new(ZRAM_GENERATOR).exists() {
                    return Err(CoreError::message(t(
                        "Installez zram-generator avec le gestionnaire de paquets du système.",
                        "Install zram-generator with the system's package manager.",
                    )));
                }
                parts.push(format!(
                    r#"if [ ! -e {ZRAM_GENERATOR} ]; then pacman -S --needed --noconfirm zram-generator || pacman -Syu --needed --noconfirm zram-generator; fi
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
if ! grep -q '^/dev/zram' /proc/swaps; then echo "zram ne s'est pas activé (zramctl, journalctl -b -u systemd-zram-setup@zram0)" >&2; exit 1; fi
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
                ));
            }
            // Vulkan drivers for the PC's cards (64 and 32 bit), with a system update if the
            // package list is too old
            Fix::VulkanDriver if pacman && !vulkan.is_empty() => {
                let packages = vulkan.join(" ");
                parts.push(format!(
                    "pacman -S --needed --noconfirm {packages} || pacman -Syu --needed --noconfirm {packages}"
                ));
            }
            Fix::VulkanDriver => return Err(no_pacman()),
            // for next boot: driver options, copied into the initramfs too (the gpu driver
            // often loads from there)
            Fix::PanelSelfRefresh => parts.push(format!(
                r#"mkdir -p {etc}/modprobe.d
printf '%s\n' '# Last1 Panel : Panel Self Refresh coupé (quadrillage, image figée)' 'options i915 enable_psr=0' 'options xe enable_psr=0' 'options amdgpu dcdebugmask=0x10' > {etc}/modprobe.d/99-last1-panel-psr.conf
if command -v mkinitcpio >/dev/null; then mkinitcpio -P; elif command -v dracut >/dev/null; then dracut --regenerate-all -f; elif command -v update-initramfs >/dev/null; then update-initramfs -u -k all; fi"#
            )),
            // hand the cpu's long-term RAPL limit (PL1) to the player's user, every boot
            // (tmpfiles) and now. Their session service lifts it while gaming
            // (power_limit.rs), the only one it writes: the short-term and peak ones stay root's
            Fix::CpuPowerLimit => parts.push(format!(
                r#"user=$(id -nu "$PKEXEC_UID")
mkdir -p {etc}/tmpfiles.d
conf={etc}/tmpfiles.d/last1-panel-power-limit.conf
echo '# Last1 Panel : limite de puissance longue du processeur relevée le temps des jeux' > "$conf"
for name in /sys/class/powercap/intel-rapl:0/constraint_*_name /sys/class/powercap/intel-rapl-mmio:0/constraint_*_name; do
  if [ "$(cat "$name" 2>/dev/null)" = long_term ] && [ -e "${{name%_name}}_power_limit_uw" ]; then
    echo "z ${{name%_name}}_power_limit_uw 0644 $user root -" >> "$conf"
  fi
done
grep -q '^z ' "$conf" || {{ echo "pas de limite de puissance réglable sur ce processeur" >&2; exit 1; }}
systemd-tmpfiles --create "$conf""#
            )),
            // LACT service (keeps the card's power limit across boots), the limit itself is
            // set after that with no password
            Fix::GpuPowerMax if pacman => parts.push(
                "command -v lact >/dev/null || pacman -S --needed --noconfirm lact || pacman -Syu --needed --noconfirm lact\nsystemctl enable --now lactd.service".to_string(),
            ),
            Fix::GpuPowerMax => parts.push("systemctl enable --now lactd.service".to_string()),
            // Razer laptop EC (hidraw) for the logged-in user
            Fix::RazerCooling => parts.push(format!(
                "mkdir -p {etc}/udev/rules.d\ncat > {etc}/udev/rules.d/70-last1-panel-razer.rules <<'RULES'\n{}RULES\nudevadm control --reload\nudevadm trigger --subsystem-match=hidraw --action=change\nudevadm settle || true",
                crate::system::razer::udev_rule()
            )),
            Fix::Performance | Fix::LowLatency | Fix::WrapGames | Fix::Restart | Fix::SystemUpdate | Fix::HyprlandLua | Fix::GameTextures => {}
        }
    }

    if parts.iter().any(|part| part.contains("pacman ")) {
        parts.insert(0, pacman_wait(PACMAN_LOCK));
    }
    // while we're root anyway: the keyboard rule of older versions goes (an
    // AppImage update can't take it off on its own)
    if !parts.is_empty() {
        parts.push(crate::clips::drop_old_rule_script(&etc, "/dev"));
    }

    Ok((!parts.is_empty()).then(|| format!("set -e\n{}\n", parts.join("\n"))))
}

/// pkexec refused (password prompt closed), nothing changed.
fn refused(status: i32) -> bool {
    status == 126 || status == 127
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

    #[test]
    fn one_script_for_every_system_fix() {
        let script = root_script(&ALL, Path::new("/etc"), false, true, &["vulkan-radeon", "lib32-vulkan-radeon"])
            .unwrap()
            .unwrap();
        for expected in [
            "/etc/modules-load.d/last1-panel-ntsync.conf",
            "/etc/udev/rules.d/99-last1-panel-ntsync.rules",
            "/etc/systemd/system/last1-panel-ntsync.service",
            "systemctl enable last1-panel-ntsync.service",
            "ExecStart=modprobe --ignore-install ntsync",
            "__GL_SHADER_DISK_CACHE_SIZE=12000000000",
            "/etc/environment.d/90-last1-panel-shader-cache.conf",
            "/etc/sysctl.d/99-last1-panel-split-lock.conf",
            "/etc/udev/rules.d/99-last1-panel-x3d.rules",
            "systemctl disable --now",
            "systemctl mask",
            "/proc/$pid/cgroup",
            "/etc/tmpfiles.d/last1-panel-performance.conf",
            "pacman -S --needed --noconfirm mangohud",
            "/etc/systemd/zram-generator.conf",
            "systemctl start dev-zram0.swap",
            "pacman -S --needed --noconfirm vulkan-radeon lib32-vulkan-radeon",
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
            "udevadm trigger --subsystem-match=hidraw",
            "mkinitcpio -P",
        ] {
            assert!(script.contains(expected), "{expected}\n{script}");
        }
        // only the long-term cpu limit goes to the player, not every RAPL constraint
        assert!(!script.contains("constraint_*_power_limit_uw"), "{script}");
        // system update goes before everything else
        assert!(script.contains("\ndone\npacman -Syu --noconfirm\n"), "{script}");
        // the shell parses it fine
        let check = Command::new("/bin/sh").args(["-n", "-c", &script]).status().unwrap();
        assert!(check.success());
        // power-profiles-daemon: performance mode goes through it
        let script = root_script(&[Fix::Performance], Path::new("/etc"), true, true, &[]).unwrap();
        assert_eq!(script, None);
        // Last1 Panel settings only: no password
        assert_eq!(root_script(&[Fix::LowLatency, Fix::WrapGames], Path::new("/etc"), false, true, &[]).unwrap(), None);
        // no pacman, MangoHud can't be installed from here
        assert!(root_script(&[Fix::InstallMangoHud], Path::new("/etc"), false, false, &[]).is_err());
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
        let wait = pacman_wait(&lock.to_string_lossy());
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
        let script = root_script(&[Fix::SplitLock], Path::new("/etc"), false, true, &[]).unwrap().unwrap();
        assert!(!script.contains("db.lck"));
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
        let script = root_script(&[Fix::Ntsync], &etc, false, true, &[]).unwrap().unwrap();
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
        let script = root_script(&[Fix::GameMode], Path::new("/etc"), false, false, &[]).unwrap().unwrap();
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
        let script = root_script(&[Fix::Scheduler], Path::new("/etc"), false, true, &[]).unwrap().unwrap();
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
        let script = root_script(&[Fix::ShaderCache], dir.path(), false, true, &[]).unwrap().unwrap();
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
