//! Which sound server a game will find, and what is actually behind it.
//!
//! Wine picks its audio driver by what it can connect to, so "is there a Pulse
//! socket" decides whether a game gets `winepulse` or falls back to ALSA — and
//! the fallback is the one that produces silence or crackling. That decision
//! is invisible from inside the game and from Steam.
//!
//! **Sockets and `/proc`, never a client library.** Connecting to PipeWire to
//! ask what it is would mean linking it, and this has to work in the static
//! build. It would also be the wrong question: what matters is what the game
//! will find, which is exactly what a socket's existence says.

use crate::engine::input::LaunchInput;
use crate::snapshot::Fact;

/// Variables that change how a game's audio behaves.
///
/// `PULSE_LATENCY_MSEC` is the one worth naming: raising it is the standard
/// fix for crackling in Proton games, and its absence is not a fault — but
/// when someone has set it, that is a thing they did and should see.
pub const OVERRIDES: &[&str] = &[
    "PULSE_LATENCY_MSEC",
    "PULSE_SERVER",
    "PULSE_SINK",
    "PIPEWIRE_LATENCY",
    "PIPEWIRE_QUANTUM",
    "ALSA_CONFIG_PATH",
    "SDL_AUDIODRIVER",
    "AUDIODEV",
];

pub fn inspect(input: &LaunchInput) -> Vec<Fact> {
    let Some(run) = input.env.get("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) else {
        // Without it we cannot look, and saying "no audio" would be a claim
        // about the machine rather than about what we read (spec §5.1).
        return vec![Fact::plain("audio", "XDG_RUNTIME_DIR is not set, so nothing was checked")];
    };

    let mut out = Vec::new();
    let pipewire = input.resolve(format!("{run}/pipewire-0")).exists();
    let pulse_socket = input.resolve(format!("{run}/pulse/native"));
    let pulse = pulse_socket.exists();

    out.push(match (pipewire, pulse) {
        (true, _) => Fact::plain("server", "PipeWire"),
        (false, true) => Fact::plain("server", "PulseAudio"),
        (false, false) => Fact {
            what: "server".to_string(),
            detail: "none reachable".to_string(),
            concern: Some(
                "Wine chooses its audio driver by what it can connect to. With no server \
                 socket it falls back to ALSA directly, which is the usual cause of a game \
                 with no sound at all, or sound that crackles under load."
                    .to_string(),
            ),
            offer: None,
            path: None,
            example: None,
            wrapper: None,
        },
    });

    // Which implementation is behind the Pulse socket. It matters: the same
    // socket is served by real PulseAudio or by pipewire-pulse, and they take
    // different knobs — PULSE_LATENCY_MSEC for one, a quantum for the other.
    if pulse {
        // The clause is omitted rather than filled with "unknown" when the
        // process cannot be read — a restricted /proc is a thing we could not
        // look at, not a thing we looked at and found nothing in.
        out.push(Fact::plain(
            "pulse socket",
            match pulse_provider(input, run) {
                Some(behind) => format!("{}  (served by {behind})", display(&pulse_socket)),
                None => display(&pulse_socket),
            },
        ));
    }

    out.extend(cards(input));
    out
}

/// The process holding the Pulse socket, from the pid file beside it.
fn pulse_provider(input: &LaunchInput, run: &str) -> Option<String> {
    let pid = std::fs::read_to_string(input.resolve(format!("{run}/pulse/pid")))
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()?;
    let comm = std::fs::read_to_string(input.resolve(format!("/proc/{pid}/comm"))).ok()?;
    let comm = comm.trim();
    (!comm.is_empty()).then(|| format!("{comm}, pid {pid}"))
}

/// The sound cards the kernel sees.
///
/// Included because "my DAC is not even listed" is a real answer to "the game
/// has no sound", and it is one line. Not an inventory: no mixer state, no
/// profiles, no per-device capabilities — that is `inxi -A`'s job.
fn cards(input: &LaunchInput) -> Option<Fact> {
    let text = std::fs::read_to_string(input.resolve("/proc/asound/cards")).ok()?;
    let names = parse_cards(&text);
    (!names.is_empty()).then(|| {
        Fact::plain("cards", format!("{}: {}", names.len(), names.join(", ")))
    })
}

/// `/proc/asound/cards` alternates a header line and an indented detail line:
///
/// ```text
///  0 [HDMI           ]: HDA-Intel - HDA ATI HDMI
///                       HDA ATI HDMI at 0xfcd20000 irq 151
/// ```
///
/// The readable name is after the `- ` on the header. The detail line is
/// dropped: it is the same name plus an address, and repeating it doubles the
/// section for nothing.
fn parse_cards(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let (index, rest) = line.split_once('[')?;
            // Header lines start with the card number; detail lines are blank
            // there, which is what tells the two apart.
            index.trim().parse::<u32>().ok()?;
            let after = rest.split_once("]: ")?.1;
            Some(after.rsplit_once(" - ").map_or(after, |(_, n)| n).trim().to_string())
        })
        .filter(|n| !n.is_empty())
        .collect()
}

fn display(p: &std::path::Path) -> String {
    p.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARDS: &str = " 0 [HDMI           ]: HDA-Intel - HDA ATI HDMI\n\
                          \x20                     HDA ATI HDMI at 0xfcd20000 irq 151\n\
                         \x201 [Generic        ]: HDA-Intel - HD-Audio Generic\n\
                          \x20                     HD-Audio Generic at 0xfcb00000 irq 152\n\
                         \x202 [II             ]: USB-Audio - E30 II\n\
                          \x20                     Topping E30 II at usb-0000:0f:00.3-4.3, high speed";

    #[test]
    fn cards_are_named_once_each() {
        // The detail line repeats the name with an address on it. Counting it
        // would report six cards on a machine with three.
        assert_eq!(parse_cards(CARDS), ["HDA ATI HDMI", "HD-Audio Generic", "E30 II"]);
    }

    #[test]
    fn no_cards_is_not_a_parse_failure() {
        assert!(parse_cards("").is_empty());
        assert!(parse_cards("--- no soundcards ---").is_empty());
    }

    #[test]
    fn no_runtime_dir_says_it_did_not_look() {
        // "No audio server" would be a claim about the machine; this only
        // read what it was given (spec §5.1).
        let mut input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        input.env.remove("XDG_RUNTIME_DIR");

        let facts = inspect(&input);
        assert_eq!(facts.len(), 1);
        assert!(facts[0].detail.contains("nothing was checked"));
    }

    #[test]
    fn no_socket_at_all_is_flagged_as_the_silent_game_case() {
        let mut input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        input.env.insert("XDG_RUNTIME_DIR".into(), "/run/user/9999".into());

        let facts = inspect(&input);
        let server = facts.iter().find(|f| f.what == "server").unwrap();
        assert_eq!(server.detail, "none reachable");
        assert!(server.concern.is_some());
    }
}
