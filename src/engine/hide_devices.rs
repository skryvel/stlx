//! Hiding a controller from one game: Proton's own list of devices to leave out.
//!
//! The list is `SDL_GAMECONTROLLER_IGNORE_DEVICES`, a comma list of
//! `0xVVVV/0xPPPP`. The name says SDL, but Proton's winebus checks it on every
//! path a controller can take into Wine: SDL, hidraw and evdev. It is
//! `is_sdl_ignored_device` in `dlls/winebus.sys/bus_sdl.c`, called again from
//! `bus_udev.c` before a backend is picked. A device on the list never reaches
//! the Windows side, so DirectInput, XInput and raw HID all go without it.
//! Upstream Wine does not do this; every Steam Proton is built on Valve's Wine,
//! which does. Checked in the `winebus.so` of GE-Proton 11-12 and
//! proton-cachyos 11.0.
//!
//! **Appended to, never set.** Steam fills the same variable when Steam Input
//! is on, with the physical pads it stands virtual ones in for. Overwriting it
//! would give the game both.
//!
//! **Proton can still empty it.** Its script deletes the variable in its SDL
//! input mode, and in its Wayland mode when Steam Input is off — see
//! `dropped_by_proton`, which is how the window says so instead of a hidden
//! device that quietly is not.

/// The variable both Steam and Proton read.
pub const VAR: &str = "SDL_GAMECONTROLLER_IGNORE_DEVICES";

/// `existing` with `ids` added at the end, each once.
///
/// Compared without case, because winebus matches with `strcasestr` and Steam
/// writes lower case while a hand-typed id may not be.
pub fn merged<'a>(existing: Option<&str>, ids: impl IntoIterator<Item = &'a str>) -> String {
    let mut out: Vec<String> = existing
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    for id in ids {
        if !out.iter().any(|t| t.eq_ignore_ascii_case(id)) {
            out.push(id.to_string());
        }
    }
    out.join(",")
}

/// Why Proton would delete the list before Wine reads it, if it would.
///
/// The two cases in the Proton scripts installed here (GE 11-12, cachyos
/// 11.0): the SDL input mode always deletes it, and the Wayland mode deletes
/// it when Steam Input is off, which cachyos assumes unless told otherwise.
/// Read from the launch environment, the same place Proton reads them;
/// Steam's per-game compatibility switches arrive as `STEAM_COMPAT_CONFIG`.
pub fn dropped_by_proton<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Option<&'static str> {
    let on = |k: &str| get(k).is_some_and(|v| !v.is_empty() && v != "0");
    let config = get("STEAM_COMPAT_CONFIG").unwrap_or("");
    let switch = |name: &str| config.split(',').any(|c| c.trim() == name);

    if on("PROTON_USE_SDL") || on("PROTON_PREFER_SDL") || switch("sdlinput") {
        return Some("Proton's SDL input mode empties this list, so the game will still see it");
    }
    let wayland = on("PROTON_ENABLE_WAYLAND") || on("PROTON_USE_WAYLAND") || switch("wayland");
    if wayland && get("WAYLAND_DISPLAY").is_some() && get("PROTON_NO_STEAMINPUT") != Some("0") {
        return Some(
            "Proton's Wayland mode empties this list when Steam Input is off; \
             PROTON_NO_STEAMINPUT=0 keeps it",
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steams_list_is_kept_and_ours_goes_on_the_end_once() {
        let steam = "0x28de/0x1002,0x28de/0x1003";
        assert_eq!(
            merged(Some(steam), ["0x044f/0xb687", "0x044F/0xB687"]),
            "0x28de/0x1002,0x28de/0x1003,0x044f/0xb687"
        );
        assert_eq!(merged(None, ["0x044f/0xb10a"]), "0x044f/0xb10a");
        assert_eq!(merged(Some(steam), ["0x28DE/0x1002"]), steam, "already there, in other case");
    }

    #[test]
    fn proton_modes_that_empty_the_list_are_named() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(key, _)| *key == k).map(|(_, v)| *v)
        };
        assert_eq!(dropped_by_proton(env(&[])), None);
        assert!(dropped_by_proton(env(&[("PROTON_USE_SDL", "1")])).is_some());
        assert!(dropped_by_proton(env(&[("STEAM_COMPAT_CONFIG", "noopwr,sdlinput")])).is_some());
        assert_eq!(dropped_by_proton(env(&[("PROTON_USE_SDL", "0")])), None);

        assert!(
            dropped_by_proton(env(&[("PROTON_ENABLE_WAYLAND", "1"), ("WAYLAND_DISPLAY", "wayland-0")]))
                .is_some()
        );
        assert_eq!(
            dropped_by_proton(env(&[
                ("PROTON_ENABLE_WAYLAND", "1"),
                ("WAYLAND_DISPLAY", "wayland-0"),
                ("PROTON_NO_STEAMINPUT", "0"),
            ])),
            None,
            "Steam Input on keeps the list"
        );
        assert_eq!(
            dropped_by_proton(env(&[("PROTON_ENABLE_WAYLAND", "1")])),
            None,
            "no Wayland display, so Proton falls back to X11 and keeps it"
        );
    }
}
