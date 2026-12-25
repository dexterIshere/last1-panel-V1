//! Razer Blade laptops: on Linux their EC stays in its default mode, while Razer Synapse
//! on Windows switches it to custom mode (cpu Boost, gpu High) and pushes the fans.
//! Last1 Panel does the same while gaming on AC, logs what the EC says in the match
//! report, then puts the old mode back. Talks through the keyboard's internal USB port
//! (HID feature reports, protocol from razer-laptop-control,
//! Razer-Linux/razer-laptop-control-no-dkms, GPL-2.0 or later, and openrazer).
//!
//! /dev/hidraw* is root only: the diagnostic button (Fix::RazerCooling) adds a `uaccess`
//! udev rule for just these devices.

use crate::i18n::t;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

pub const VENDOR: &str = "1532";
pub const UDEV_RULE: &str = "/etc/udev/rules.d/70-last1-panel-razer.rules";

/// Laptops razer-laptop-control knows: product id and max fan speed (rpm).
pub const LAPTOPS: [(u16, u16); 37] = [
    (0x0224, 5000),
    (0x0233, 5000),
    (0x023B, 5000),
    (0x0240, 5000),
    (0x0246, 5000),
    (0x023A, 5300),
    (0x0245, 5300),
    (0x0255, 5000),
    (0x0268, 5200),
    (0x0253, 5300),
    (0x022D, 5000),
    (0x0232, 5000),
    (0x0239, 5300),
    (0x024A, 5000),
    (0x0252, 5000),
    (0x0256, 5300),
    (0x0234, 5300),
    (0x022F, 5000),
    (0x0225, 5000),
    (0x0210, 5000),
    (0x020F, 5000),
    (0x026A, 5000),
    (0x026F, 5000),
    (0x0270, 5000),
    (0x0276, 5000),
    (0x026D, 5000),
    (0x027A, 5000),
    (0x028A, 5000),
    (0x028B, 5000),
    (0x028C, 5000),
    (0x0259, 5000),
    (0x029F, 5000),
    (0x029D, 5000),
    (0x026E, 4300),
    (0x02B6, 5000),
    (0x0279, 4300),
    (0x02A0, 5000),
];

/// EC modes.
pub const BALANCED: u8 = 0;
pub const GAMING: u8 = 1;
pub const CUSTOM: u8 = 4;
/// Custom mode: cpu `Boost`, gpu `High` (Synapse).
pub const CPU_BOOST: u8 = 3;
pub const GPU_HIGH: u8 = 2;

/// This PC's Razer laptop: its hidraw node (interface 0) and fans.
#[derive(Debug, Clone, PartialEq)]
pub struct Laptop {
    pub product: u16,
    pub hidraw: PathBuf,
    pub fan_max: u16,
}

/// Finds interface 0 of a known Razer laptop (/sys/class/hidraw).
pub fn find(sys: &Path, dev: &Path) -> Option<Laptop> {
    fs::read_dir(sys.join("class/hidraw")).ok()?.flatten().find_map(|entry| {
        let device = fs::canonicalize(entry.path().join("device")).ok()?;
        // `0003:1532:0279.0004`
        let name = device.file_name()?.to_string_lossy().into_owned();
        let mut parts = name.split([':', '.']);
        let (_, vendor, product) = (parts.next()?, parts.next()?, parts.next()?);
        if !vendor.eq_ignore_ascii_case(VENDOR) {
            return None;
        }
        let product = u16::from_str_radix(product, 16).ok()?;
        let fan_max = LAPTOPS.iter().find(|(id, _)| *id == product)?.1;
        let interface = fs::read_to_string(device.parent()?.join("bInterfaceNumber")).ok()?;
        (interface.trim() == "00").then(|| Laptop { product, hidraw: dev.join(entry.file_name()), fan_max })
    })
}

/// Can this user talk to it (udev rule in place)?
pub fn writable(laptop: &Laptop) -> bool {
    fs::OpenOptions::new().read(true).write(true).open(&laptop.hidraw).is_ok()
}

/// A 91-byte report: report id 0, then the Razer packet (status, transaction 0x1f,
/// remaining packets, protocol, size, class, command, 80 bytes of args, checksum, reserved).
pub fn packet(class: u8, command: u8, args: &[u8]) -> [u8; 91] {
    let mut buf = [0u8; 91];
    buf[2] = 0x1f;
    buf[6] = args.len() as u8;
    buf[7] = class;
    buf[8] = command;
    buf[9..9 + args.len()].copy_from_slice(args);
    // same as openrazer: XOR of packet bytes 2 to 87 (shifted by one for the report id)
    buf[89] = buf[3..89].iter().fold(0, |crc, b| crc ^ b);
    buf
}

/// _IOC(_IOC_READ | _IOC_WRITE, 'H', nr, len) from linux/hidraw.h.
const fn hid_ioctl(nr: u64, len: u64) -> u64 {
    (3 << 30) | (len << 16) | ((b'H' as u64) << 8) | nr
}

/// Sends a command and returns the answer (its args).
fn send(laptop: &Laptop, class: u8, command: u8, args: &[u8]) -> io::Result<[u8; 80]> {
    let file = fs::OpenOptions::new().read(true).write(true).open(&laptop.hidraw)?;
    let mut request = packet(class, command, args);
    let mut response = [0u8; 91];

    for _ in 0..3 {
        // SAFETY: HIDIOCSFEATURE / HIDIOCGFEATURE on a buffer of the size we pass.
        let sent = unsafe { libc::ioctl(file.as_raw_fd(), hid_ioctl(0x06, 91) as _, request.as_mut_ptr()) };
        if sent < 0 {
            return Err(io::Error::last_os_error());
        }

        std::thread::sleep(std::time::Duration::from_millis(2));
        response = [0u8; 91];
        let got = unsafe { libc::ioctl(file.as_raw_fd(), hid_ioctl(0x07, 91) as _, response.as_mut_ptr()) };
        // 0x02: command done
        if got >= 0 && response[1] == 0x02 && response[7] == class && response[8] == command {
            let mut out = [0u8; 80];
            out.copy_from_slice(&response[9..89]);
            return Ok(out);
        }
    }
    let answer = response[1];
    Err(io::Error::other(t(
        &format!("le contrôleur Razer a répondu {answer:#04x}"),
        &format!("the Razer controller answered {answer:#04x}"),
    )))
}

/// Current mode (Balanced 0, Gaming 1, Creator 2, Custom 4).
pub fn mode(laptop: &Laptop) -> io::Result<u8> {
    send(laptop, 0x0d, 0x82, &[0x00, 0x01, 0x00, 0x00]).map(|args| args[2])
}

/// Fans maxed in a mode, both zones.
fn fans_max(laptop: &Laptop, mode: u8) -> io::Result<()> {
    let rpm = (laptop.fan_max / 100) as u8;
    for zone in [0x01, 0x02] {
        send(laptop, 0x0d, 0x02, &[0x00, zone, mode, 0x01])?;
        send(laptop, 0x0d, 0x01, &[0x00, zone, rpm])?;
    }
    Ok(())
}

/// What Synapse sets on Windows for gaming: custom mode, cpu Boost, gpu High, fans maxed.
/// A model that refuses custom mode gets Gaming mode with fans maxed.
pub fn boost(laptop: &Laptop) -> io::Result<()> {
    let custom = (|| {
        send(laptop, 0x0d, 0x02, &[0x00, 0x01, CUSTOM, 0x00])?;
        send(laptop, 0x0d, 0x07, &[0x00, 0x01, CPU_BOOST])?;
        send(laptop, 0x0d, 0x07, &[0x00, 0x02, GPU_HIGH])?;
        send(laptop, 0x0d, 0x02, &[0x00, 0x02, CUSTOM, 0x00])?;
        fans_max(laptop, CUSTOM)
    })();
    custom.or_else(|_| fans_max(laptop, GAMING))
}

/// What the EC reports, for the match report:
/// `mode 4/4, CPU 3, card 2, fans 4300/4300 rpm` (zones 1 and 2).
pub fn state(laptop: &Laptop) -> io::Result<String> {
    let mode = |zone| send(laptop, 0x0d, 0x82, &[0x00, zone, 0x00, 0x00]).map(|a| a[2]);
    let boost = |part| send(laptop, 0x0d, 0x87, &[0x00, part, 0x00]).map(|a| a[2]);
    let fan = |zone| send(laptop, 0x0d, 0x81, &[0x00, zone, 0x00]).map(|a| a[2] as u32 * 100);

    let (m1, m2) = (mode(0x01)?, mode(0x02)?);
    let mut text = format!("mode {m1}/{m2}");
    if m1 == CUSTOM {
        let (cpu, gpu) = (boost(0x01)?, boost(0x02)?);
        text.push_str(&t(&format!(", processeur {cpu}, carte {gpu}"), &format!(", CPU {cpu}, card {gpu}")));
    }
    if let (Ok(f1), Ok(f2)) = (fan(0x01), fan(0x02)) {
        text.push_str(&t(&format!(", ventilateurs {f1}/{f2} tr/min"), &format!(", fans {f1}/{f2} rpm")));
    }
    Ok(text)
}

/// Does the report show the gaming setup in place?
pub fn applied(state: &str) -> bool {
    state.starts_with(&format!("mode {CUSTOM}/{CUSTOM}")) || state.starts_with(&format!("mode {GAMING}/{GAMING}"))
}

/// Puts a mode back, fans on auto.
pub fn restore(laptop: &Laptop, mode: u8) -> io::Result<()> {
    for zone in [0x01, 0x02] {
        send(laptop, 0x0d, 0x02, &[0x00, zone, mode, 0x00])?;
    }
    Ok(())
}

/// Udev rule: known laptops, for the logged-in user.
pub fn udev_rule() -> String {
    let mut text =
        String::from("# Last1 Panel : contrôleur des portables Razer (mode, ventilateurs) pendant les jeux\n");
    for (product, _) in LAPTOPS {
        text.push_str(&format!(
            "SUBSYSTEM==\"hidraw\", ATTRS{{idVendor}}==\"{VENDOR}\", ATTRS{{idProduct}}==\"{product:04x}\", TAG+=\"uaccess\"\n"
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_is_laid_out_like_openrazer() {
        let p = packet(0x0d, 0x02, &[0x00, 0x01, GAMING, 0x01]);
        assert_eq!(&p[..10], &[0x00, 0x00, 0x1f, 0x00, 0x00, 0x00, 0x04, 0x0d, 0x02, 0x00]);
        assert_eq!(&p[10..13], &[0x01, GAMING, 0x01]);
        // XOR of size, class, command and args
        assert_eq!(p[89], 0x04 ^ 0x0d ^ 0x02 ^ 0x01 ^ GAMING ^ 0x01);
        assert_eq!(hid_ioctl(0x06, 91), 0xC05B_4806);
    }

    #[test]
    fn game_setting_is_seen_in_the_state() {
        assert!(applied("mode 4/4, processeur 3, carte 2, ventilateurs 4300/4300 tr/min"));
        assert!(applied("mode 1/1"));
        assert!(!applied("mode 0/0, ventilateurs 2100/2100 tr/min"));
        assert!(!applied("refusé : le contrôleur Razer a répondu 0x05"));
    }

    #[test]
    fn blade_17_2021_is_found_on_its_interface_0() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("sys");
        let usb = dir.path().join("devices/usb1/1-8");
        let hid = |interface: &str, n: u8| {
            let node = usb.join(format!("1-8:1.{interface}"));
            let device = node.join(format!("0003:1532:0279.000{n}"));
            fs::create_dir_all(&device).unwrap();
            fs::write(node.join("bInterfaceNumber"), format!("0{interface}\n")).unwrap();
            let class = sys.join(format!("class/hidraw/hidraw{n}"));
            fs::create_dir_all(&class).unwrap();
            std::os::unix::fs::symlink(&device, class.join("device")).unwrap();
        };
        hid("1", 3);
        assert_eq!(find(&sys, Path::new("/dev")), None, "interface 0 only");
        hid("0", 2);
        assert_eq!(
            find(&sys, Path::new("/dev")),
            Some(Laptop { product: 0x0279, hidraw: PathBuf::from("/dev/hidraw2"), fan_max: 4300 })
        );
        assert!(udev_rule().contains("ATTRS{idProduct}==\"0279\", TAG+=\"uaccess\""));
    }
}
