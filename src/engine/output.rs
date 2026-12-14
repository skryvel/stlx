//! What the game says while it runs.
//!
//! **A tee, never a capture.** Putting a pipe on the game's stdout takes that
//! output away from wherever it was going — which for a Steam launch is
//! Steam's own console log, the place every existing bug report tells people
//! to look. So every line is written straight back out as well as kept, and
//! the launch's output is exactly what it was with one more reader.
//!
//! **And it must never stop reading.** A pipe holds 64KB; a process whose
//! output nobody drains blocks on `write` and stops dead. That failure would
//! be stlx hanging a game, which is the one thing spec §9 exists to prevent —
//! so the reader threads run to EOF and are not conditional on a window being
//! open, or on anybody looking.
//!
//! Only on the watched path. `exec` replaces this process and the game
//! inherits Steam's own descriptors, untouched.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

/// One line, and which stream it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub err: bool,
    pub text: String,
}

/// The last so many lines, and how many there have been.
///
/// Bounded because a game can talk for hours: wine logs every unimplemented
/// stub, and a session's worth of that is hundreds of megabytes. Keeping the
/// tail is what a person reads anyway — and the count says how much went past,
/// so a window showing two hundred lines does not look like the whole story.
pub struct Tail {
    lines: Mutex<VecDeque<Line>>,
    kept: usize,
    seen: Mutex<(usize, usize)>,
}

impl Tail {
    pub fn new(kept: usize) -> Arc<Self> {
        Arc::new(Tail {
            lines: Mutex::new(VecDeque::new()),
            kept,
            seen: Mutex::new((0, 0)),
        })
    }

    pub fn push(&self, line: Line) {
        if let Ok(mut seen) = self.seen.lock() {
            if line.err {
                seen.1 += 1;
            } else {
                seen.0 += 1;
            }
        }
        let Ok(mut lines) = self.lines.lock() else { return };
        if lines.len() == self.kept {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    /// Put one of stlx's own lines in, without counting it as the game's.
    ///
    /// `seen` answers "how much has the game said", and the window shows it
    /// beside the log — so a line stlx wrote itself must not move that number,
    /// or a silent game looks like a talkative one. Filed on stderr, which is
    /// where it goes in Steam's log too.
    pub fn note(&self, text: String) {
        let Ok(mut lines) = self.lines.lock() else { return };
        if lines.len() == self.kept {
            lines.pop_front();
        }
        lines.push_back(Line { err: true, text });
    }

    /// Oldest first, which is the order somebody reads them in.
    pub fn lines(&self) -> Vec<Line> {
        self.lines.lock().map(|l| l.iter().cloned().collect()).unwrap_or_default()
    }

    /// Lines on stdout and on stderr, since the launch began.
    pub fn seen(&self) -> (usize, usize) {
        self.seen.lock().map(|s| *s).unwrap_or((0, 0))
    }

    /// How many lines have EVER arrived, as a number that only goes up.
    ///
    /// So a reader can ask "has anything changed" without copying two hundred
    /// strings to find out. The window repaints twice a second at rest and
    /// every frame while something moves; rebuilding the whole list each time
    /// was twelve thousand string clones a second to display the same text,
    /// and it is literally the "list being redone" somebody described watching.
    pub fn version(&self) -> usize {
        let (out, err) = self.seen();
        out + err
    }
}

/// Read to EOF, keeping every line and passing it straight on.
///
/// Bytes rather than `str`: a game's output is not required to be UTF-8 and a
/// decoder that gives up mid-stream would stop draining the pipe, which is the
/// failure this module is most careful about. What goes back OUT is the
/// original bytes; only the copy kept for the window is lossily converted.
pub fn tee(from: impl Read, err: bool, to: &mut impl Write, tail: &Tail) {
    let mut reader = BufReader::new(from);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        // Straight back out first, and flushed: this is somebody's log and it
        // should not arrive late because a window is busy.
        let _ = to.write_all(&buffer);
        let _ = to.flush();

        let text = String::from_utf8_lossy(&buffer).trim_end().to_string();
        if !text.is_empty() {
            tail.push(Line { err, text });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_goes_both_ways() {
        // The whole point: Steam's log is where existing bug reports send
        // people, and a pipe that swallowed it would make this tool the reason
        // the answer went missing.
        let tail = Tail::new(100);
        let mut passed: Vec<u8> = Vec::new();
        tee(&b"first\nsecond\n"[..], false, &mut passed, &tail);

        assert_eq!(passed, b"first\nsecond\n", "out exactly as it came in");
        assert_eq!(
            tail.lines(),
            [
                Line { err: false, text: "first".into() },
                Line { err: false, text: "second".into() },
            ]
        );
    }

    #[test]
    fn output_that_is_not_utf8_does_not_stop_the_reader() {
        // A decoder giving up mid-stream would stop draining the pipe, and a
        // full pipe stops the game — the one failure mode this must not have.
        let tail = Tail::new(100);
        let mut passed: Vec<u8> = Vec::new();
        tee(&b"before\n\xff\xfe bad\nafter\n"[..], true, &mut passed, &tail);

        assert_eq!(passed, b"before\n\xff\xfe bad\nafter\n", "the bytes are untouched");
        assert_eq!(tail.lines().len(), 3, "and reading carried on");
        assert!(tail.lines()[2].text == "after");
    }

    #[test]
    fn a_line_with_no_newline_at_the_end_is_still_a_line() {
        // How a crash usually ends.
        let tail = Tail::new(100);
        let mut passed: Vec<u8> = Vec::new();
        tee(&b"segfault"[..], true, &mut passed, &tail);

        assert_eq!(passed, b"segfault");
        assert_eq!(tail.lines()[0].text, "segfault");
    }

    #[test]
    fn the_tail_is_bounded_and_says_how_much_went_past() {
        // Wine logs every unimplemented stub. A session of that is hundreds of
        // megabytes, and a window showing the last two hundred lines without
        // saying so would look like the whole story.
        let tail = Tail::new(3);
        let mut sink: Vec<u8> = Vec::new();
        tee(&b"1\n2\n3\n4\n5\n"[..], false, &mut sink, &tail);

        let lines = tail.lines();
        let kept: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(kept, ["3", "4", "5"], "the tail, oldest first");
        assert_eq!(tail.seen(), (5, 0), "and all five are counted");
    }

    #[test]
    fn the_version_changes_only_when_something_arrives() {
        // So a window can ask "has anything changed" without copying two
        // hundred strings to find out. It repaints twice a second at rest, and
        // rebuilding the list each time to show the same text is literally the
        // "list being redone" somebody described watching.
        let tail = Tail::new(10);
        let before = tail.version();
        assert_eq!(tail.version(), before, "asking twice changes nothing");

        let mut sink: Vec<u8> = Vec::new();
        tee(&b"one\n"[..], false, &mut sink, &tail);
        let after = tail.version();
        assert!(after > before);

        // And it keeps going up once the tail starts dropping the oldest,
        // which is exactly when a length would stop changing and the window
        // would stop noticing.
        for _ in 0..20 {
            tee(&b"more\n"[..], false, &mut sink, &tail);
        }
        assert_eq!(tail.lines().len(), 10, "the tail is full");
        assert!(tail.version() > after + 10, "and the version still moves");
    }

    #[test]
    fn the_two_streams_are_counted_apart() {
        let tail = Tail::new(10);
        let mut sink: Vec<u8> = Vec::new();
        tee(&b"out\n"[..], false, &mut sink, &tail);
        tee(&b"err\nerr\n"[..], true, &mut sink, &tail);

        assert_eq!(tail.seen(), (1, 2));
        assert!(tail.lines()[1].err);
    }
}
