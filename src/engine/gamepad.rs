//! Answering the window with a controller instead of a mouse.
//!
//! The precondition gate (spec §11.3) fires exactly when a mouse is least
//! reachable — headset on, wheel in your lap — so a window you can only answer
//! by reaching for a mouse fails at the moment it exists for.
//!
//! **evdev directly, no SDL and no `dlopen`.** The same reasoning as
//! `input_devices`: a library here would break the static build and add a
//! dependency to read four numbers. A `/dev/input/event*` record is 24 bytes
//! of fixed layout.
//!
//! ## D-pad and buttons only, deliberately
//!
//! Analogue sticks report in whatever range their device chose — 0..255 on
//! one, ±32767 on another — and the range is only knowable through an ioctl.
//! Hat (d-pad) axes are always -1, 0 or 1 on every device, so restricting to
//! them removes an entire class of "works on my controller". A stick would be
//! nicer; a stick that scrolls at random speeds would be worse than nothing.

use crate::engine::input::LaunchInput;
use std::io::Read;

/// What the controller asked for, with no idea that egui exists.
///
/// Deliberately not egui events: this is the vocabulary of *moving around a
/// list*, which is testable without a window, and the translation to keys
/// belongs with the window that knows what focus means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nudge {
    Up,
    Down,
    Left,
    Right,
    Activate,
}

const EV_KEY: u16 = 0x01;
const EV_ABS: u16 = 0x03;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

/// `BTN_DPAD_UP/DOWN/LEFT/RIGHT`. Plenty of devices report a d-pad as four
/// buttons rather than as a hat axis.
const DPAD_UP: u16 = 0x220;
const DPAD_DOWN: u16 = 0x221;
const DPAD_LEFT: u16 = 0x222;
const DPAD_RIGHT: u16 = 0x223;

/// One `struct input_event`: a 16-byte timeval, then type, code, value.
const EVENT_SIZE: usize = 24;

// Every button activates, and none cancels.
//
// Measured, after two rounds of guessing: a Logitech PRO wheel sends
// 0x121-0x12b and 0x2c3-0x2c7, and a whitelist of 0x120, 0x130 and 0x2c0
// matched not one of them. Picking codes out of a space that large is the same
// mistake as a name table, so there is no list. A button is a button.
//
// Nothing maps to cancel. The obvious pairing is a second button meaning Back,
// but Back is Escape and Escape refuses to launch the game: a wheel with
// twenty-five buttons would be twenty-five ways to not start playing.
// Cancelling stays deliberate.

/// One raw event and what, if anything, it meant.
///
/// Exists for `stlx controller`: when a device does nothing, the only useful
/// answer is what it actually sends, and no amount of reasoning from here
/// substitutes for looking.
pub struct Seen {
    pub device: String,
    pub kind: u16,
    pub code: u16,
    pub value: i32,
    pub nudge: Option<Nudge>,
}

pub struct Reader {
    devices: Vec<(String, std::fs::File)>,
    /// Hat axes rest at 0 and are held at ±1, so a held direction repeats.
    /// Remembering the last value turns a held direction into one nudge.
    last_hat: (i32, i32),
    buffer: Vec<u8>,
}

impl Reader {
    /// Open every joystick-class device, or none.
    ///
    /// Failure is silent and total: no permission on `/dev/input` means no
    /// controller navigation, never a window that will not open.
    pub fn open(input: &LaunchInput) -> Self {
        let mut devices = Vec::new();

        if let Ok(entries) = std::fs::read_dir(input.resolve("/dev/input/by-id")) {
            let mut paths: Vec<_> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                // The EVENT node, not the legacy `js` one: `input_devices`
                // skips these because it wants one row per device, and this
                // wants the node that actually carries events.
                .filter(|p| p.to_string_lossy().ends_with("-event-joystick"))
                .collect();
            paths.sort();

            for path in paths {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if let Ok(file) = std::fs::File::open(&path) {
                    // Non-blocking, or polling a quiet controller would hang
                    // the window until somebody moved it.
                    unsafe {
                        libc::fcntl(
                            std::os::unix::io::AsRawFd::as_raw_fd(&file),
                            libc::F_SETFL,
                            libc::O_NONBLOCK,
                        );
                    }
                    devices.push((name, file));
                }
            }
        }

        Reader { devices, last_hat: (0, 0), buffer: vec![0u8; EVENT_SIZE * 64] }
    }

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    /// Everything asked for since the last call.
    pub fn poll(&mut self) -> Vec<Nudge> {
        self.watch().into_iter().filter_map(|s| s.nudge).collect()
    }

    /// Every event since the last call, meaningful or not.
    pub fn watch(&mut self) -> Vec<Seen> {
        let mut out = Vec::new();
        // Indices, because reading needs `&mut self.devices[i]` while
        // `decode` needs `&mut self.last_hat`.
        for i in 0..self.devices.len() {
            loop {
                match self.devices[i].1.read(&mut self.buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        let chunk = self.buffer[..n].to_vec();
                        let name = self.devices[i].0.clone();
                        out.extend(decode(&chunk, &mut self.last_hat).into_iter().map(
                            |(kind, code, value, nudge)| Seen {
                                device: name.clone(),
                                kind,
                                code,
                                value,
                                nudge,
                            },
                        ));
                        if n < EVENT_SIZE * 64 {
                            break;
                        }
                    }
                    // WouldBlock is the normal case: nobody touched it.
                    Err(_) => break,
                }
            }
        }
        out
    }
}

/// Turn raw event bytes into nudges.
///
/// Separated from the reading so the interesting half — edge detection on a
/// held direction — can be tested without a controller, which is the half
/// that is actually easy to get wrong.
fn decode(bytes: &[u8], last_hat: &mut (i32, i32)) -> Vec<(u16, u16, i32, Option<Nudge>)> {
    let mut out = Vec::new();

    for record in bytes.as_chunks::<EVENT_SIZE>().0 {
        let kind = u16::from_ne_bytes([record[16], record[17]]);
        let code = u16::from_ne_bytes([record[18], record[19]]);
        let value = i32::from_ne_bytes([record[20], record[21], record[22], record[23]]);

        match kind {
            // Press only. A release is 0 and an autorepeat is 2; acting on
            // either would fire twice for one press.
            EV_KEY if value == 1 => {
                // The d-pad first, where a device reports it as buttons;
                // everything else is a press.
                let nudge = match code {
                    DPAD_UP => Some(Nudge::Up),
                    DPAD_DOWN => Some(Nudge::Down),
                    DPAD_LEFT => Some(Nudge::Left),
                    DPAD_RIGHT => Some(Nudge::Right),
                    _ => Some(Nudge::Activate),
                };
                out.push((kind, code, value, nudge));
            }
            EV_ABS if code == ABS_HAT0X || code == ABS_HAT0Y => {
                let previous =
                    if code == ABS_HAT0X { &mut last_hat.0 } else { &mut last_hat.1 };
                // Only the transition counts. A held direction repeats its
                // value, and one press would otherwise walk the whole list.
                // The two axes mean different things. Mapping both onto one
                // "next/previous" made left/right a duplicate of up/down —
                // half a d-pad doing nothing new.
                let horizontal = code == ABS_HAT0X;
                let nudge = if *previous != value {
                    *previous = value;
                    match (value, horizontal) {
                        (1, false) => Some(Nudge::Down),
                        (-1, false) => Some(Nudge::Up),
                        (1, true) => Some(Nudge::Right),
                        (-1, true) => Some(Nudge::Left),
                        // Back to centre: re-arms, means nothing.
                        _ => None,
                    }
                } else {
                    None
                };
                out.push((kind, code, value, nudge));
            }
            // Reported so `stlx controller` can show it, with no meaning
            // attached — which is exactly what someone debugging needs.
            EV_KEY | EV_ABS => out.push((kind, code, value, None)),
            _ => {}
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: u16, code: u16, value: i32) -> Vec<u8> {
        let mut e = vec![0u8; EVENT_SIZE];
        e[16..18].copy_from_slice(&kind.to_ne_bytes());
        e[18..20].copy_from_slice(&code.to_ne_bytes());
        e[20..24].copy_from_slice(&value.to_ne_bytes());
        e
    }

    fn stream(events: &[Vec<u8>]) -> Vec<u8> {
        events.iter().flatten().copied().collect()
    }

    /// Only the events that meant something, which is what the window sees.
    fn nudges(bytes: &[u8], hat: &mut (i32, i32)) -> Vec<Nudge> {
        decode(bytes, hat).into_iter().filter_map(|(_, _, _, n)| n).collect()
    }

    #[test]
    fn a_held_direction_is_one_nudge_and_not_a_stampede() {
        // The bug this exists to prevent: hat axes repeat while held, so
        // without edge detection one press walks the entire list.
        let mut hat = (0, 0);
        let held = stream(&[
            event(EV_ABS, ABS_HAT0Y, 1),
            event(EV_ABS, ABS_HAT0Y, 1),
            event(EV_ABS, ABS_HAT0Y, 1),
        ]);
        assert_eq!(nudges(&held, &mut hat), [Nudge::Down]);
    }

    #[test]
    fn releasing_re_arms_the_direction() {
        let mut hat = (0, 0);
        let press_release_press = stream(&[
            event(EV_ABS, ABS_HAT0Y, 1),
            event(EV_ABS, ABS_HAT0Y, 0),
            event(EV_ABS, ABS_HAT0Y, 1),
        ]);
        assert_eq!(nudges(&press_release_press, &mut hat), [Nudge::Down, Nudge::Down]);
    }

    #[test]
    fn returning_to_centre_moves_nothing() {
        let mut hat = (0, 0);
        assert!(nudges(&event(EV_ABS, ABS_HAT0Y, 0), &mut hat).is_empty());
    }

    #[test]
    fn both_axes_are_tracked_separately() {
        // One shared "last value" would make a horizontal press swallow the
        // next vertical one.
        let mut hat = (0, 0);
        let both = stream(&[event(EV_ABS, ABS_HAT0X, 1), event(EV_ABS, ABS_HAT0Y, 1)]);
        assert_eq!(nudges(&both, &mut hat), [Nudge::Right, Nudge::Down]);
    }

    #[test]
    fn the_two_axes_mean_different_directions() {
        // They used to collapse onto one next/previous, which made left and
        // right a duplicate of up and down — half a d-pad doing nothing new.
        let mut hat = (0, 0);
        assert_eq!(nudges(&event(EV_ABS, ABS_HAT0Y, -1), &mut hat), [Nudge::Up]);
        let mut hat = (0, 0);
        assert_eq!(nudges(&event(EV_ABS, ABS_HAT0X, -1), &mut hat), [Nudge::Left]);
        let mut hat = (0, 0);
        assert_eq!(nudges(&event(EV_ABS, ABS_HAT0X, 1), &mut hat), [Nudge::Right]);
    }

    #[test]
    fn only_a_press_counts_not_a_release_or_an_autorepeat() {
        // value 0 is release and 2 is autorepeat; acting on either fires a
        // second time for one press.
        let mut hat = (0, 0);
        let all_three = stream(&[
            event(EV_KEY, 0x130, 1),
            event(EV_KEY, 0x130, 0),
            event(EV_KEY, 0x130, 2),
        ]);
        assert_eq!(nudges(&all_three, &mut hat), [Nudge::Activate]);
    }

    #[test]
    fn a_dpad_reported_as_buttons_navigates_too() {
        // Hat axes alone meant nothing happened on a wheel, which reports its
        // d-pad as BTN_DPAD_*. The device this was built for was the one it
        // did not work on.
        let mut hat = (0, 0);
        assert_eq!(nudges(&event(EV_KEY, 0x221, 1), &mut hat), [Nudge::Down]);
        assert_eq!(nudges(&event(EV_KEY, 0x220, 1), &mut hat), [Nudge::Up]);
        assert_eq!(nudges(&event(EV_KEY, 0x222, 1), &mut hat), [Nudge::Left]);
        // And a release still does nothing.
        assert!(nudges(&event(EV_KEY, 0x221, 0), &mut hat).is_empty());
    }

    #[test]
    fn every_button_activates_whatever_the_device_calls_it() {
        // Measured from a real wheel: it sends 0x121-0x12b and 0x2c3-0x2c7,
        // and a whitelist of 0x120/0x130/0x2c0 matched none of them. A list
        // was the wrong shape, not the wrong contents.
        let mut hat = (0, 0);
        for code in [0x120u16, 0x121, 0x12b, 0x130, 0x2c0, 0x2c7] {
            assert_eq!(
                nudges(&event(EV_KEY, code, 1), &mut hat),
                [Nudge::Activate],
                "button 0x{code:x}"
            );
        }
    }

    #[test]
    fn no_button_cancels_the_launch() {
        // Back was Escape, and Escape refuses to start the game. A wheel with
        // twenty-five buttons would have been twenty-five ways to not play.
        let mut hat = (0, 0);
        for code in [0x121u16, 0x131, 0x2c1] {
            assert_eq!(nudges(&event(EV_KEY, code, 1), &mut hat), [Nudge::Activate]);
        }
    }

    #[test]
    fn a_partial_record_is_ignored_rather_than_misread() {
        // A short read must not be interpreted as an event with garbage in it.
        let mut hat = (0, 0);
        let truncated = &event(EV_ABS, ABS_HAT0Y, 1)[..EVENT_SIZE - 4];
        assert!(nudges(truncated, &mut hat).is_empty());
    }

    #[test]
    fn unrelated_events_are_skipped() {
        // A wheel reports its steering axis constantly; none of it means
        // "move down a row".
        let mut hat = (0, 0);
        // A wheel reports steering constantly, and none of it is navigation.
        let noise = stream(&[event(EV_ABS, 0x00, 32_000), event(0x04, 0x04, 12345)]);
        assert!(nudges(&noise, &mut hat).is_empty());
    }
}
