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
            out.push(InputDevice { name, kind });
        }
    }

    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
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
