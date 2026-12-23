use std::fmt::Arguments;
use std::io::Write;

pub fn line(to: &mut impl Write, line: Arguments<'_>) {
    let _ = to.write_fmt(format_args!("{line}\n"));
}

pub fn text(to: &mut impl Write, text: Arguments<'_>) {
    let _ = to.write_fmt(text);
}

pub fn stdout(line_: Arguments<'_>) {
    line(&mut std::io::stdout().lock(), line_);
}

pub fn stderr(line_: Arguments<'_>) {
    line(&mut std::io::stderr().lock(), line_);
}

pub fn stderr_text(text_: Arguments<'_>) {
    text(&mut std::io::stderr().lock(), text_);
}

#[cfg(test)]
mod tests {
    use super::{line, text};
    use std::io::{Error, ErrorKind, Write};

    struct Closed;

    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(Error::new(ErrorKind::BrokenPipe, "the pipe is being closed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(Error::new(ErrorKind::BrokenPipe, "the pipe is being closed"))
        }
    }

    #[test]
    fn a_line_that_cannot_be_written_is_dropped() {
        assert!(std::panic::catch_unwind(|| writeln!(Closed, "settings menu: {}", 1).unwrap()).is_err());
        line(&mut Closed, format_args!("settings menu: {}", 1));
        text(&mut Closed, format_args!("unhandled exception {:#x}", 0xc000_0005u32));
    }

    #[test]
    fn a_line_has_its_line_end_and_text_has_none() {
        let mut to = Vec::new();
        line(&mut to, format_args!("console        {}", "Series S"));
        line(&mut to, format_args!(""));
        text(&mut to, format_args!("  #{:<2} {}", 0, "engine.exe+0x10"));
        assert_eq!(String::from_utf8(to).unwrap(), "console        Series S\n\n  #0  engine.exe+0x10");
    }
}
