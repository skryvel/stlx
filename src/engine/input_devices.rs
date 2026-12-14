//! Game controllers, wheels and HOTAS attached at launch.
//!
//! No SDL, no `dlopen`, no udev: `/dev/input/by-id/` already carries the
//! device names the kernel was told, so this is a directory read that works in
//! the static build. It is tier 0 by §11's definition — a bounded filesystem
//! read the snapshot names — and it belongs in the snapshot because "which
//! wheel was plugged in" is a property of *that launch*, not of the prefix.

use crate::engine::input::LaunchInput;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InputDevice {
    /// Human name, recovered from the by-id symlink.
    pub name: String,
    /// Always "joystick" today — the class covers wheels, pedals, throttles
    /// and gamepads.
    pub kind: String,
    /// The kernel driver actually bound to it, read from sysfs.
    ///
    /// Read, never guessed from the name. A table mapping "Logitech" to
    /// `hid-logitech-hidpp` would be wrong for every Logitech device that is
    /// not a wheel, and would go stale besides; the kernel already knows what
    /// it bound. `hid-generic` here is the answer to "why has my wheel no
    /// force feedback".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    /// The vendor and product, `0x044f/0xb687`: what Proton's list of
    /// controllers to leave out matches, so what "hide it from the game"
    /// writes (see `engine::hide_devices`).
    ///
    /// The kernel's own `id/` pair, the one winebus reads too, so a Bluetooth
    /// pad has one as well as a USB stick. Not the name: `Thrustmaster
    /// T.16000M 1` carries a serial Wine never sees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_id: Option<String>,
}

pub fn detect(input: &LaunchInput) -> Vec<InputDevice> {
    let dir = input.resolve("/dev/input/by-id");
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };

    let mut out: Vec<InputDevice> = Vec::new();

    for entry in entries.filter_map(|e| e.ok()) {
        let raw = entry.file_name().to_string_lossy().into_owned();

        // Each device appears several times: `-joystick`, `-event-joystick`,
        // sometimes `-if02-event-joystick`. Keep the plain interface and drop
        // the event duplicates, or a single wheel is reported twice.
        // Joysticks only: wheels, pedals, throttles and gamepads all land in
        // this class. Mice and keyboards are noise here — a wireless receiver
        // alone reports three interfaces — and nothing about a game launch
        // depends on which mouse is plugged in.
        let Some(kind) = raw.rsplit('-').next().map(str::to_string) else { continue };
        if kind != "joystick" {
            continue;
        }
        if raw.contains("-event-") {
            continue;
        }

        let name = pretty_name(&raw, &kind);
        if !out.iter().any(|d| d.name == name && d.kind == kind) {
            let driver = driver_of(input, &entry.path());
            let usb_id = input_dir(input, &entry.path()).and_then(|d| usb_id(&d));
            out.push(InputDevice { name, kind, driver, usb_id });
        }
    }

    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The driver bound to a device, by walking up from its sysfs node.
///
/// The input node itself has no driver — the binding is on the HID device
/// above it, so this climbs until it finds one. Bounded to a few levels
/// because sysfs paths are long and an unbounded climb would eventually reach
/// the PCI root and report *its* driver, which would be confidently wrong.
fn driver_of(input: &LaunchInput, by_id: &std::path::Path) -> Option<String> {
    let node = std::fs::canonicalize(by_id).ok()?;
    let node = node.file_name()?.to_string_lossy().into_owned();

    let mut dir = std::fs::canonicalize(
        input.resolve(format!("/sys/class/input/{node}/device")),
    )
    .ok()?;

    for _ in 0..4 {
        let link = dir.join("driver");
        if link.exists()
            && let Ok(target) = std::fs::canonicalize(&link)
            && let Some(name) = target.file_name()
        {
            return Some(name.to_string_lossy().into_owned());
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

/// The input device's own directory in sysfs, `/sys/devices/…/inputN`.
fn input_dir(input: &LaunchInput, by_id: &std::path::Path) -> Option<std::path::PathBuf> {
    let node = std::fs::canonicalize(by_id).ok()?;
    let node = node.file_name()?.to_string_lossy().into_owned();
    std::fs::canonicalize(input.resolve(format!("/sys/class/input/{node}/device"))).ok()
}

/// `0x044f/0xb687`, from the input device's `id/vendor` and `id/product`.
///
/// Lower case and zero-padded, the way Steam writes the same list, so a value
/// stlx appends reads like the ones already there.
pub(crate) fn usb_id(input_dir: &std::path::Path) -> Option<String> {
    let read = |f: &str| {
        let v = std::fs::read_to_string(input_dir.join("id").join(f)).ok()?;
        u16::from_str_radix(v.trim(), 16).ok()
    };
    Some(format!("0x{:04x}/0x{:04x}", read("vendor")?, read("product")?))
}

/// `usb-Logitech_PRO_Racing_Wheel_for_PlayStation_PC_2243WD02A938-joystick`
/// becomes `Logitech PRO Racing Wheel for PlayStation PC 2243WD02A938`.
fn pretty_name(raw: &str, kind: &str) -> String {
    raw.trim_end_matches(kind)
        .trim_end_matches('-')
        .trim_start_matches("usb-")
        .trim_start_matches("bluetooth-")
        .replace('_', " ")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sysfs branch as a plain tree: no links, since the walk is upward
    /// from a directory that has already been resolved.
    fn branch(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("stlx-sysfs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, body) in files {
            let p = root.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        root
    }

    #[test]
    fn the_id_is_the_kernels_vendor_and_product() {
        // The TWCS throttle, as the kernel lists it.
        let root = branch("id", &[("input7/id/vendor", "044f\n"), ("input7/id/product", "B687\n")]);
        assert_eq!(usb_id(&root.join("input7")).as_deref(), Some("0x044f/0xb687"));
        assert_eq!(usb_id(&root.join("nothing-here")), None, "no id, no offer");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_are_recovered_from_the_symlink() {
        assert_eq!(
            pretty_name("usb-Logitech_PRO_Racing_Wheel_for_PlayStation_PC_2243WD02A938-joystick", "joystick"),
            "Logitech PRO Racing Wheel for PlayStation PC 2243WD02A938"
        );
        assert_eq!(
            pretty_name("usb-Thrustmaster_TWCS_Throttle-joystick", "joystick"),
            "Thrustmaster TWCS Throttle"
        );
    }
}
