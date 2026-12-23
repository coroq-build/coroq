// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fmt::Write as _;
use std::io::{IsTerminal as _, Write as _};

pub struct Problem<'a> {
    pub code: &'a str,
    pub said: &'a str,
    pub place: Option<&'a str>,
    pub fix: &'a str,
    pub exit: u32,
}

impl Problem<'_> {
    pub fn text(&self, colour: bool, terminal: bool) -> String {
        let (red, cyan, bold, grey, reset) =
            if colour { ("\x1b[31m", "\x1b[36m", "\x1b[1m", "\x1b[90m", "\x1b[0m") } else { ("", "", "", "", "") };
        let mut out = String::with_capacity(256);
        let _ = writeln!(out, "{red}error[{}]{reset}: {}", self.code, sentence(self.said).replace("\r\n", "\n").replace('\n', "\n  "));
        if let Some(place) = self.place.filter(|p| !p.is_empty()) {
            let _ = writeln!(out, "  {cyan}where{reset}  {place}");
        }
        if !self.fix.is_empty() {
            let _ = writeln!(out, "  {cyan}fix{reset}    {}", self.fix);
        }
        let _ = writeln!(out, "  {cyan}more{reset}   {bold}coroq-cli explain {}{reset}", self.code);
        if terminal {
            let family = self.code.split('.').next().unwrap_or(self.code);
            let _ = writeln!(out, "{grey}exit {} ({family}){reset}", self.exit);
        }
        out
    }

    pub fn say(&self) {
        let terminal = std::io::stderr().is_terminal();
        let text = self.text(terminal && crate::logging::colour(), terminal);
        let _ = std::io::stderr().lock().write_all(text.as_bytes());
    }
}

pub fn sentence(said: &str) -> String {
    let said = said.trim();
    let mut chars = said.chars();
    let Some(first) = chars.next() else { return String::new() };
    let mut out = String::with_capacity(said.len() + 1);
    if first.is_ascii_lowercase() && !said.starts_with("--") {
        out.push(first.to_ascii_uppercase());
        out.push_str(chars.as_str());
    } else {
        out.push_str(said);
    }
    if !out.ends_with(['.', '?', ')', ':']) {
        out.push('.');
    }
    out
}

pub fn usage(rendered: &str) -> String {
    let mut lines = rendered.lines();
    let first = lines.next().unwrap_or("").trim();
    let first = first.strip_prefix("error:").unwrap_or(first).trim();
    let mut said = first.to_owned();
    let more: Vec<&str> = lines.take_while(|l| !l.trim().is_empty()).map(str::trim).collect();
    if !more.is_empty() {
        if !said.ends_with(':') {
            said.push(':');
        }
        said.push(' ');
        said.push_str(&more.join(", "));
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_lines_on_a_terminal_four_in_a_log() {
        let p = Problem {
            code: "start.engine-missing",
            said: "The engine is missing.",
            place: Some("D:\\Coroq\\native\\coroq-engine.exe"),
            fix: "Extract the complete package into one folder.",
            exit: 1,
        };
        assert_eq!(
            p.text(false, true),
            "error[start.engine-missing]: The engine is missing.\n  where  D:\\Coroq\\native\\coroq-engine.exe\n  fix    \
             Extract the complete package into one folder.\n  more   coroq-cli explain start.engine-missing\nexit 1 (start)\n"
        );
        assert_eq!(p.text(false, false).lines().count(), 4);
        assert!(p.text(true, true).starts_with("\x1b[31merror[start.engine-missing]\x1b[0m: "));
    }

    #[test]
    fn sentences_and_usage() {
        assert_eq!(sentence("the game did not start"), "The game did not start.");
        assert_eq!(sentence("--signal-quit takes the engine's process number"), "--signal-quit takes the engine's process number.");
        assert_eq!(
            usage("error: the following required arguments were not provided:\n  <IMAGE>\n\nUsage: coroq-engine run <IMAGE>\n"),
            "the following required arguments were not provided: <IMAGE>"
        );
        assert_eq!(usage("error: unexpected argument '--x' found\n\n  tip: x\n"), "unexpected argument '--x' found");
    }
}
