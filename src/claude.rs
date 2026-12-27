//! Claude Code's plan limits: how much of the 5-hour and the weekly window is used.
//!
//! Claude Code hands these numbers to its status line command. `tools/claude-usage.sh` is such
//! a command: it writes them to `%LOCALAPPDATA%\Vitals\claude-<name>.txt`, one file per place
//! Claude Code runs in (Windows, WSL). No login or token is read, and nothing goes online.
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const FILES: [&str; 2] = ["claude-windows.txt", "claude-wsl.txt"];
/// Reset times closer together than this belong to the same window.
const SAME_WINDOW: u64 = 300;
/// No window is longer than a week; anything later is a damaged file.
const LONGEST: u64 = 8 * 24 * 3600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    pub used: f32,
    /// Unix time in seconds.
    pub resets: u64,
}

#[derive(Default)]
pub struct Claude {
    limits: [Option<Limit>; 2],
}

/// One limit, ready to show.
pub struct Usage {
    pub label: &'static str,
    pub used: f32,
    pub detail: String,
}

impl Claude {
    /// The 5-hour and the weekly limit, as far as Claude Code reports them.
    pub fn sample(&mut self) -> Vec<Usage> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs());
        let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Vitals");
        for file in FILES {
            let Ok(text) = std::fs::read_to_string(folder.join(file)) else { continue };
            for (known, new) in self.limits.iter_mut().zip(parse(&text)) {
                *known = newest(*known, new.filter(|l| l.resets < now + LONGEST));
            }
        }
        let named = ["Claude 5h", "Claude 7d"].into_iter().zip(self.limits);
        named.filter_map(|(label, limit)| Some(usage(label, limit?, now))).collect()
    }
}

/// "used reset used reset", the 5-hour limit first, "-" for a missing number.
fn parse(text: &str) -> [Option<Limit>; 2] {
    let words: Vec<&str> = text.split_whitespace().collect();
    [0, 2].map(|i| {
        let used: f32 = words.get(i)?.parse().ok()?;
        let resets = words.get(i + 1)?.parse().ok()?;
        used.is_finite().then_some(Limit { used, resets })
    })
}

/// An idle session keeps reporting the numbers of its last answer. Use only grows within a
/// window, so the later window wins, and within one window the higher number.
fn newest(known: Option<Limit>, new: Option<Limit>) -> Option<Limit> {
    let (Some(a), Some(b)) = (known, new) else { return known.or(new) };
    let same = a.resets.abs_diff(b.resets) <= SAME_WINDOW;
    let newer = if same { b.used > a.used } else { b.resets > a.resets };
    Some(if newer { b } else { a })
}

fn usage(label: &'static str, limit: Limit, now: u64) -> Usage {
    let (used, detail) = if limit.resets <= now {
        (0.0, "has reset".into())
    } else {
        (limit.used, format!("resets in {}", span(limit.resets - now)))
    };
    Usage { label, used, detail }
}

fn span(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    let (days, hours) = (minutes / 1440, minutes / 60 % 24);
    match (days, hours) {
        (0, 0) => format!("{minutes} min"),
        (0, _) => format!("{hours} h {} min", minutes % 60),
        _ => format!("{days} d {hours} h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(used: f32, resets: u64) -> Option<Limit> {
        Some(Limit { used, resets })
    }

    #[test]
    fn reads_the_file() {
        assert_eq!(parse("23.5 1000 41 2000\n"), [limit(23.5, 1000), limit(41.0, 2000)]);
        assert_eq!(parse("- - 41 2000"), [None, limit(41.0, 2000)]);
        assert_eq!(parse(""), [None, None]);
        assert_eq!(parse("NaN 5 x 7"), [None, None]);
    }

    #[test]
    fn idle_sessions_do_not_turn_it_back() {
        assert_eq!(newest(limit(50.0, 10_000), limit(20.0, 10_001)), limit(50.0, 10_000));
        assert_eq!(newest(limit(50.0, 10_000), limit(60.0, 10_001)), limit(60.0, 10_001));
        assert_eq!(newest(limit(50.0, 10_000), limit(2.0, 28_000)), limit(2.0, 28_000));
        assert_eq!(newest(limit(2.0, 28_000), limit(50.0, 10_000)), limit(2.0, 28_000));
        assert_eq!(newest(limit(50.0, 10_000), None), limit(50.0, 10_000));
    }

    #[test]
    fn a_finished_window_shows_zero() {
        assert_eq!(usage("", Limit { used: 80.0, resets: 100 }, 100).used, 0.0);
        assert_eq!(usage("", Limit { used: 80.0, resets: 160 }, 100).detail, "resets in 1 min");
    }

    #[test]
    fn spans() {
        assert_eq!(span(59 * 60), "59 min");
        assert_eq!(span(2 * 3600 + 60), "2 h 1 min");
        assert_eq!(span(3 * 86400 + 4 * 3600), "3 d 4 h");
    }
}
