//! stlx — see what a Steam launch is actually about to do.
//!
//! THE CARDINAL RULE (spec §9): any failure still `exec`s the game. This
//! program sits inside `%command%`, so anything that can stop a game starting
//! gets uninstalled the first time it misbehaves.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;

fn main() {
    // args_os, never args: the String variant PANICS on non-UTF-8, and that
    // would abort the launch before catch_unwind is even reachable.
    let argv: Vec<OsString> = std::env::args_os().collect();

    let parsed = match stlx::cli::parse(&argv) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("stlx: {e}");
            usage();
            std::process::exit(2);
        }
    };

    match parsed.mode.as_str() {
        "snap" => snap(parsed),
        "last" => last(parsed),
        "inspect" | "diff" => {
            eprintln!("stlx: '{}' is not implemented in this build", parsed.mode);
            std::process::exit(2);
        }
        other => {
            eprintln!("stlx: unknown mode '{other}'");
            usage();
            std::process::exit(2);
        }
    }
}

fn snap(parsed: stlx::cli::Parsed) -> ! {
    if parsed.command.is_empty() {
        eprintln!("stlx: snap needs a command to run");
        usage();
        std::process::exit(2);
    }

    let command = parsed.command.clone();

    // Everything before the exec is best-effort and cannot abort it.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let input = stlx::engine::input::LaunchInput::from_process(
            command.clone(),
            parsed.options.redact,
        );
        let mut snap = stlx::engine::build_snapshot(&input);
        for w in &parsed.warnings {
            snap.errors.push(stlx::snapshot::EngineError::new("cli", w.clone()));
        }
        if let Err(e) = stlx::store::write(&input.state_root, &snap, parsed.options.keep) {
            // Nowhere else for this to go: there is no log file by design, and
            // a dialog would be worse than useless in a launch path. Steam
            // captures stderr, so this is discoverable without inventing a
            // logging subsystem.
            eprintln!("stlx: could not write snapshot: {e}");
        }
    }));

    exec(&parsed.command)
}

fn last(parsed: stlx::cli::Parsed) -> ! {
    let Some(appid) = parsed
        .command
        .first()
        .and_then(|a| a.to_string_lossy().parse::<u64>().ok())
    else {
        eprintln!("stlx: last needs an appid");
        usage();
        std::process::exit(2);
    };

    let json = parsed.command.iter().any(|a| a == "--json");

    match stlx::store::load_latest(&read_roots(), appid) {
        Some(snap) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&snap).unwrap_or_default());
            } else {
                print!("{}", stlx::render::text::render(&snap));
            }
            std::process::exit(0);
        }
        None => {
            eprintln!(
                "stlx: no snapshot for appid {appid} — it has never launched under stlx.\n\
                 Add this to its Steam launch options and start it once:\n\
                 \n    stlx snap %command%\n"
            );
            std::process::exit(1);
        }
    }
}

/// Host state root first, then the Flatpak sandbox's — a `snap` running inside
/// Flatpak Steam writes where an ordinary terminal would never look (spec §8).
/// Order matters: an earlier root wins an identical timestamp.
fn read_roots() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    let host = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/state"));

    vec![host, stlx::store::flatpak_state_root(&home)]
}

/// Replaces this process, so the game's exit status reaches Steam directly.
fn exec(command: &[OsString]) -> ! {
    let err = std::process::Command::new(&command[0]).args(&command[1..]).exec();
    // Only reachable if exec itself failed.
    eprintln!("stlx: exec failed: {err}");
    std::process::exit(127);
}

fn usage() {
    eprintln!(
        "usage:\n  \
         stlx snap [--no-redact] [--keep N] %command%   snapshot, then run the game\n  \
         stlx last <appid> [--json]                    show the newest snapshot"
    );
}
