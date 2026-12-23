// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fmt;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use tracing::{Event, Level, Subscriber};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::registry::LookupSpan;

const RED: &str = "\x1b[31m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";
const GREY: &str = "\x1b[90m";
const RESET: &str = "\x1b[0m";

pub const FAMILIES: [&str; 16] = [
    "start", "host", "crash", "gpu", "hang", "memory", "prepare", "update", "usage", "missing", "busy", "stopped", "refused",
    "consent", "quota", "failed",
];

pub(super) struct Line;

impl<S, N> FormatEvent<S, N> for Line
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(&self, ctx: &FmtContext<'_, S, N>, mut writer: Writer<'_>, event: &Event<'_>) -> fmt::Result {
        let level = *event.metadata().level();
        if !writer.has_ansi_escapes() {
            write!(writer, "{}  {:<5}  ", Stamp::now(), word(level))?;
            ctx.format_fields(writer.by_ref(), event)?;
            return writeln!(writer);
        }
        let mut text = String::with_capacity(128);
        ctx.format_fields(Writer::new(&mut text), event)?;
        let tint = tint(level);
        write!(writer, "{GREY}{}{RESET}  ", Stamp::now())?;
        if tint.is_empty() {
            write!(writer, "{:<5}  ", word(level))?;
        } else {
            write!(writer, "{tint}{:<5}{RESET}  ", word(level))?;
        }
        paint(&mut writer, &text)?;
        writeln!(writer)
    }
}

pub fn word(level: Level) -> &'static str {
    match level {
        Level::ERROR => "error",
        Level::WARN => "warn",
        Level::INFO => "info",
        Level::DEBUG => "debug",
        Level::TRACE => "trace",
    }
}

fn tint(level: Level) -> &'static str {
    match level {
        Level::ERROR => RED,
        Level::WARN => YELLOW,
        Level::INFO => "",
        Level::DEBUG | Level::TRACE => GREY,
    }
}

fn paint(out: &mut Writer<'_>, text: &str) -> fmt::Result {
    let mut rest = text;
    if let Some(end) = subject(text) {
        write!(out, "{CYAN}{}{RESET}", &text[..end])?;
        rest = &text[end..];
    }
    while let Some((open, close)) = code_in(rest) {
        out.write_str(&rest[..open])?;
        write!(out, "{RED}{}{RESET}", &rest[open..=close])?;
        rest = &rest[close + 1..];
    }
    out.write_str(rest)
}

pub fn subject(text: &str) -> Option<usize> {
    let cut = (0..=text.len().min(48)).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
    let end = text[..cut].find(": ")?;
    let words = &text[..end];
    let first = words.chars().next()?;
    (first.is_ascii_lowercase()
        && words.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, ' ' | '_' | '-' | '.')))
    .then_some(end)
}

pub fn code_in(text: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(at) = text[from..].find('[') {
        let open = from + at;
        let Some(len) = text[open + 1..].find(']') else { return None };
        let close = open + 1 + len;
        if is_code(&text[open + 1..close]) {
            return Some((open, close));
        }
        from = open + 1;
    }
    None
}

pub fn is_code(word: &str) -> bool {
    let Some((family, motif)) = word.split_once('.') else { return false };
    FAMILIES.contains(&family)
        && !motif.is_empty()
        && motif.starts_with(|c: char| c.is_ascii_lowercase())
        && motif.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub struct Stamp {
    seconds: u64,
    millis: u32,
}

impl Stamp {
    pub fn now() -> Stamp {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Stamp { seconds: since.as_secs(), millis: since.subsec_millis() }
    }

    pub fn at(seconds: u64, millis: u32) -> Stamp {
        Stamp { seconds, millis: millis.min(999) }
    }
}

impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = (self.seconds / 86_400) as i64;
        let of_day = self.seconds % 86_400;
        let (year, month, day) = civil(days);
        write!(
            f,
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
            of_day / 3600,
            of_day / 60 % 60,
            of_day % 60,
            self.millis
        )
    }
}

fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

pub fn plain(level: Level, message: &str) -> String {
    format!("{}  {:<5}  {message}", Stamp::now(), word(level))
}

pub fn colour() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
            return false;
        }
        use std::io::IsTerminal as _;
        std::io::stderr().is_terminal() && console::virtual_terminal()
    })
}

#[cfg(windows)]
mod console {
    use std::os::windows::io::AsRawHandle as _;

    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleMode(console: *mut core::ffi::c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(console: *mut core::ffi::c_void, mode: u32) -> i32;
    }

    pub(super) fn virtual_terminal() -> bool {
        let handle = std::io::stderr().as_raw_handle();
        let mut mode = 0u32;
        if unsafe { GetConsoleMode(handle, &mut mode) } == 0 {
            return false;
        }
        mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0
            || unsafe { SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) } != 0
    }
}

#[cfg(not(windows))]
mod console {
    pub(super) fn virtual_terminal() -> bool {
        std::env::var_os("TERM").is_some_and(|t| t != "dumb")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_reads_as_the_book_line() {
        assert_eq!(Stamp::at(1_797_688_927, 412).to_string(), "2026-12-19T14:02:07.412Z");
        assert_eq!(Stamp::at(0, 0).to_string(), "1970-01-01T00:00:00.000Z");
        assert_eq!(Stamp::at(951_782_400, 5).to_string(), "2000-02-29T00:00:00.005Z");
    }

    #[test]
    fn subjects_and_codes() {
        assert_eq!(subject("prepare: pass 1 of 2 started"), Some(7));
        assert_eq!(subject("frame interval: asked by the title"), Some(14));
        assert_eq!(subject("61.2 fps, 16.3 ms/frame"), None);
        assert_eq!(subject("Error: something"), None);
        assert_eq!(code_in("gpu: the graphics card stopped answering [gpu.device-lost]"), Some((41, 57)));
        assert_eq!(code_in("pipelines [3 of 4] made"), None);
        assert!(is_code("prepare.not-saved"));
        assert!(!is_code("prepare."));
        assert!(!is_code("other.thing"));
    }

    #[test]
    fn plain_line_has_the_columns() {
        let line = plain(Level::WARN, "graphics: frame_generation not applied");
        let (stamp, rest) = line.split_at(24);
        assert!(stamp.ends_with('Z'));
        assert_eq!(rest, "  warn   graphics: frame_generation not applied");
        assert!(plain(Level::ERROR, "x").ends_with("  error  x"));
    }
}
