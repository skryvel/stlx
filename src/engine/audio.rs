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
//!
//! One thing is not in any file, and that is the list of outputs: a sink is an
//! object in the running server's head, and `wivrn.sink` exists while WiVRn
//! runs and not a moment before. So `outputs` asks `pactl`, which is the
//! desktop's own tool rather than a library linked into this binary, only on a
//! live machine, only where there is a socket to ask about, and silently
//! nowhere else.

use crate::engine::input::LaunchInput;
use crate::snapshot::{ChainLink, Fact};

/// Variables that change how a game's audio behaves.
///
/// `PULSE_LATENCY_MSEC` is the one worth naming: raising it is the standard
/// fix for crackling in Proton games, and its absence is not a fault — but
/// when someone has set it, that is a thing they did and should see.
pub const OVERRIDES: &[&str] = &[
    "PULSE_LATENCY_MSEC",
    "PULSE_SERVER",
    "PULSE_SINK",
    "PULSE_SOURCE",
    "PIPEWIRE_LATENCY",
    "PIPEWIRE_QUANTUM",
    "ALSA_CONFIG_PATH",
    "SDL_AUDIODRIVER",
    "AUDIODEV",
];

pub fn inspect(
    input: &LaunchInput,
    chain: &[ChainLink],
    game_name: Option<&str>,
) -> Vec<Fact> {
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
            docs: None,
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

    // Asked once, because two rows below want the same answer: where a stream
    // lands when nothing says otherwise.
    let default = pulse.then(|| pactl(input, &["info"])).flatten().and_then(|i| default_sink(&i));

    out.extend(outputs(input, pulse, default.as_deref()));
    out.extend(remembered(input, chain, game_name, default.as_deref()));
    out.extend(cards(input));
    out
}

/// The outputs this launch could be sent to, each offering the variable that
/// sends it there.
///
/// `PULSE_SINK` is the lever, and a strong one. Measured here rather than
/// recalled: with it set, the stream arrives at the server carrying
/// `target.object`, and WirePlumber's own `state-stream.lua` says in as many
/// words that it will not restore a remembered target for a stream that
/// already has one. So the variable beats the thing that sends one game to
/// yesterday's speakers while everything else follows the default. Naming a
/// sink that is not there is not fatal either — measured on pipewire-pulse,
/// the stream lands on the default instead — which is what makes
/// `PULSE_SINK=wivrn.sink` safe to leave set on a game you sometimes play flat.
fn outputs(input: &LaunchInput, pulse: bool, default: Option<&str>) -> Vec<Fact> {
    if !pulse {
        return Vec::new();
    }
    let Some(list) = pactl(input, &["list", "short", "sinks"]) else { return Vec::new() };
    sink_names(&list)
        .into_iter()
        .map(|name| Fact {
            offer: Some(("PULSE_SINK".to_string(), name.clone())),
            ..Fact::plain(
                "output",
                match Some(name.as_str()) == default {
                    true => format!("{name}  (where sound goes now)"),
                    false => name,
                },
            )
        })
        .collect()
}

/// Where WirePlumber will put this game's sound, from what it remembers.
///
/// The answer to "why does this one game come out of the speakers when
/// everything else follows the default". WirePlumber keeps a target per
/// application in `restore-stream` and applies it before the default, so a
/// game that once played through a device it can still see goes back to it —
/// silently, and for as long as that file says so.
///
/// Matched on the exact name the sound server sees, which is the game's own
/// name or its executable. Nothing fuzzy: a near-miss here would blame a file
/// for something it is not doing.
fn remembered(
    input: &LaunchInput,
    chain: &[ChainLink],
    game_name: Option<&str>,
    default: Option<&str>,
) -> Option<Fact> {
    let home = input.env.get("HOME")?;
    let state = input
        .env
        .get("XDG_STATE_HOME")
        .cloned()
        .unwrap_or_else(|| format!("{home}/.local/state"));
    let file = input.resolve(format!("{state}/wireplumber/restore-stream"));
    let text = std::fs::read_to_string(&file).ok()?;

    let exe = chain.iter().find(|l| l.role == "game").and_then(|l| l.path.rsplit('/').next());
    let (who, target) = targets(&text)
        .into_iter()
        .find(|(who, _)| [game_name, exe].iter().flatten().any(|n| n.eq_ignore_ascii_case(who)))?;

    // Only where it disagrees with the default. Remembering the output
    // everything else is using is the system working, and an orange note on it
    // would teach people to ignore the orange notes.
    let concern = (default.is_some_and(|d| d != target)).then(|| {
        format!(
            "WirePlumber sends this game to `{target}` whatever the default output is, \
             because it is what this game did last time. Changing the default will not \
             move it; setting PULSE_SINK will, because a stream that arrives with a \
             target of its own is one WirePlumber leaves alone."
        )
    });
    Some(Fact {
        concern,
        // The file, so it can be opened: this is a line somebody is about to
        // want to delete.
        path: Some(file.display().to_string()),
        ..Fact::plain("remembered", format!("{who} → {target}"))
    })
}

/// Ask `pactl`, or say nothing.
///
/// Never an error. A machine without it is one this has nothing to say about,
/// which is not the same as a fault — and a launch must not slow down or gain
/// a warning because a diagnostic tool is missing.
///
/// The variables that pick a server are passed through from the LAUNCH rather
/// than inherited from our own process, so the answer is about the server the
/// game will find. They are the same on every ordinary machine and different
/// on exactly the one where it matters.
fn pactl(input: &LaunchInput, args: &[&str]) -> Option<String> {
    if !input.is_live() {
        return None;
    }
    let mut command = std::process::Command::new("pactl");
    command.args(args);
    for key in ["XDG_RUNTIME_DIR", "PULSE_SERVER", "PULSE_COOKIE"] {
        if let Some(value) = input.env.get(key) {
            command.env(key, value);
        }
    }
    let out = command.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `pactl list short sinks` is tab separated — index, name, driver, format,
/// state — and the name is the second field. It is the only one of the five a
/// variable can name, which is why the rest are dropped rather than shown.
fn sink_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split('\t').nth(1))
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect()
}

/// `pactl info` prints one `Default Sink:` line.
fn default_sink(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("Default Sink:"))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

/// The `Output/Audio:…:target=<sink>` lines, as (application, sink).
///
/// Spaces in an application's name are stored as `\s`; colons in it are not
/// escaped at all — `Baldur's Gate II: Enhanced Edition` is one key with a
/// colon in the middle of it — so the target is taken from the END of the line
/// and everything before it is the name.
fn targets(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("Output/Audio:")?;
            let (who, target) = rest.rsplit_once(":target=")?;
            let who = who
                .strip_prefix("application.name:")
                .or_else(|| who.strip_prefix("application.id:"))?;
            Some((who.replace("\\s", " "), target.to_string()))
        })
        .collect()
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

    /// What `pactl list short sinks` prints on the machine this was written
    /// on, WiVRn running.
    const SINKS: &str = "65\talsa_output.pci-0000_0f_00.4.pro-output-0\tPipeWire\ts32le 6ch 48000Hz\tSUSPENDED\n\
                         9633\talsa_output.usb-Topping_E30_II-00.HiFi__Headphones__sink\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED\n\
                         12975\twivrn.sink\tPipeWire\ts16le 2ch 48000Hz\tRUNNING";

    /// WirePlumber's own file, four lines of it. The awkward ones are here on
    /// purpose: a space stored as `\s`, and a colon inside a name.
    const REMEMBERED: &str = "[restore-stream]\n\
        Output/Audio:application.name:HITMAN3.exe:target=easyeffects_sink\n\
        Output/Audio:application.name:Automobilista\\s2:target=alsa_output.usb-Topping_E30_II-00.HiFi__Headphones__sink\n\
        Output/Audio:application.name:Baldur's\\sGate\\sII:\\sEnhanced\\sEdition:target=easyeffects_sink\n\
        Output/Audio:application.name:HITMAN3.exe:volume=1.0\n\
        Input/Audio:application.name:Apex\\sLegends:target=easyeffects_source";

    #[test]
    fn a_sink_is_named_by_the_second_field() {
        // The first is an index that changes every time the server restarts,
        // and a variable set to one of those would be set to nothing.
        assert_eq!(
            sink_names(SINKS),
            [
                "alsa_output.pci-0000_0f_00.4.pro-output-0",
                "alsa_output.usb-Topping_E30_II-00.HiFi__Headphones__sink",
                "wivrn.sink",
            ]
        );
    }

    #[test]
    fn the_default_comes_off_its_own_line() {
        let info = "Server Name: PulseAudio (on PipeWire 1.6.8)\n\
                    Default Sample Specification: float32le 2ch 48000Hz\n\
                    Default Sink: wivrn.sink\n\
                    Default Source: alsa_input.usb-FIFINE";
        // Not "Default Sample Specification", which comes first and starts
        // with the same word.
        assert_eq!(default_sink(info).as_deref(), Some("wivrn.sink"));
        assert_eq!(default_sink("Server Name: x"), None);
    }

    #[test]
    fn remembered_targets_survive_the_names_people_actually_have() {
        let found = targets(REMEMBERED);
        assert_eq!(
            found,
            [
                ("HITMAN3.exe".to_string(), "easyeffects_sink".to_string()),
                (
                    "Automobilista 2".to_string(),
                    "alsa_output.usb-Topping_E30_II-00.HiFi__Headphones__sink".to_string()
                ),
                // The colon in the middle of the name is not escaped, so the
                // target has to be read from the end of the line.
                ("Baldur's Gate II: Enhanced Edition".to_string(), "easyeffects_sink".to_string()),
            ],
            "outputs only, targets only",
        );
    }

    #[test]
    fn the_remembered_output_is_found_by_the_name_the_server_sees() {
        let (root, home) = scratch("remembered");
        std::fs::create_dir_all(home.join(".local/state/wireplumber")).unwrap();
        std::fs::write(home.join(".local/state/wireplumber/restore-stream"), REMEMBERED).unwrap();

        let mut input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        input.fs_root = root.clone();
        input.env.insert("HOME".into(), "/home/tester".into());
        let chain = vec![ChainLink {
            role: "game".to_string(),
            path: "/games/Hitman 3/HITMAN3.exe".to_string(),
            version: None,
            args: Vec::new(),
        }];

        let found = remembered(&input, &chain, Some("Hitman 3"), Some("wivrn.sink"))
            .expect("the executable is what the sound server sees");
        assert_eq!(found.detail, "HITMAN3.exe → easyeffects_sink");
        assert!(found.concern.is_some(), "it disagrees with the default, which is the point");
        assert!(found.path.is_some(), "the line is one somebody will want to go and delete");

        // Agreeing with the default is the system working. No orange text.
        let quiet = remembered(&input, &chain, None, Some("easyeffects_sink")).unwrap();
        assert!(quiet.concern.is_none());

        // A game it has never heard of is not mentioned at all.
        assert!(remembered(&input, &[], Some("Hades"), Some("wivrn.sink")).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_recording_is_never_asked_about_a_running_server() {
        // The fixture would otherwise report the sinks of whoever is holding
        // the machine, and the test would pass or fail by what is plugged in.
        let input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        assert!(pactl(&input, &["info"]).is_none());
        assert!(inspect(&input, &[], None).iter().all(|f| f.what != "output"));
    }

    fn scratch(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let d = std::env::temp_dir().join(format!("stlx-audio-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let home = d.join("home/tester");
        std::fs::create_dir_all(&home).unwrap();
        (d, home)
    }

    #[test]
    fn no_runtime_dir_says_it_did_not_look() {
        // "No audio server" would be a claim about the machine; this only
        // read what it was given (spec §5.1).
        let mut input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        input.env.remove("XDG_RUNTIME_DIR");

        let facts = inspect(&input, &[], None);
        assert_eq!(facts.len(), 1);
        assert!(facts[0].detail.contains("nothing was checked"));
    }

    #[test]
    fn no_socket_at_all_is_flagged_as_the_silent_game_case() {
        let mut input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        input.env.insert("XDG_RUNTIME_DIR".into(), "/run/user/9999".into());

        let facts = inspect(&input, &[], None);
        let server = facts.iter().find(|f| f.what == "server").unwrap();
        assert_eq!(server.detail, "none reachable");
        assert!(server.concern.is_some());
    }
}
