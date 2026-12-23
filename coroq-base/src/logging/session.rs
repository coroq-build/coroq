// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs::File;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant};

const TAIL_LINES: usize = 200;

const RETRY_FOR: Duration = Duration::from_millis(100);

const RETRY_PAUSE: Duration = Duration::from_millis(2);

struct Tail {
    slots: Vec<String>,
    oldest: usize,
}

impl Tail {
    const fn new() -> Tail {
        Tail { slots: Vec::new(), oldest: 0 }
    }

    fn keep(&mut self, line: &str) {
        if self.slots.len() < TAIL_LINES {
            self.slots.push(line.to_owned());
            return;
        }
        let slot = &mut self.slots[self.oldest];
        slot.clear();
        slot.push_str(line);
        self.oldest = (self.oldest + 1) % TAIL_LINES;
    }

    fn give(&self, each: &mut dyn FnMut(&str)) {
        let (newer, older) = self.slots.split_at(self.oldest);
        for line in older.iter().chain(newer) {
            each(line);
        }
    }
}

static FILE: OnceLock<Arc<File>> = OnceLock::new();

static TAIL: Mutex<Tail> = Mutex::new(Tail::new());

static CRASH_MODE: AtomicBool = AtomicBool::new(false);

static ENDING: AtomicBool = AtomicBool::new(false);

fn try_tail() -> Option<MutexGuard<'static, Tail>> {
    match TAIL.try_lock() {
        Ok(tail) => Some(tail),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

pub(super) fn attach(file: File) {
    let _ = FILE.set(Arc::new(file));
}

pub(super) fn file() -> Option<Arc<File>> {
    FILE.get().cloned()
}

pub(super) fn keep(plain: &[u8]) {
    let text = String::from_utf8_lossy(plain);
    let tail = if CRASH_MODE.load(Ordering::Relaxed) || ENDING.load(Ordering::Relaxed) {
        try_tail()
    } else {
        Some(TAIL.lock().unwrap_or_else(PoisonError::into_inner))
    };
    let Some(mut tail) = tail else { return };
    for line in text.lines() {
        tail.keep(line);
    }
}

pub(super) fn write<W: Write + ?Sized>(out: &mut W, plain: &[u8]) -> io::Result<()> {
    let text = String::from_utf8_lossy(plain);
    out.write_all(crate::privacy::scrub(&text).as_bytes())
}

pub(super) fn record(plain: &[u8]) {
    keep(plain);
    if let Some(mut file) = FILE.get().map(Arc::as_ref) {
        let _ = write(&mut file, plain);
    }
}

pub(super) fn ending() {
    ENDING.store(true, Ordering::Relaxed);
}

pub fn append(line: &str) {
    let Some(mut file) = FILE.get().map(Arc::as_ref) else { return };
    let mut clean = crate::privacy::scrub(line).into_owned();
    clean.push('\n');
    let _ = file.write_all(clean.as_bytes());
}

pub fn flush() -> bool {
    let drained = super::writer::flush();
    let synced = FILE.get().is_some_and(|file| file.sync_data().is_ok());
    drained && synced
}

pub fn recent_lines(each: &mut dyn FnMut(&str)) -> bool {
    let began = Instant::now();
    loop {
        if let Some(tail) = try_tail() {
            tail.give(&mut |line| each(crate::privacy::scrub(line).as_ref()));
            return true;
        }
        if began.elapsed() >= RETRY_FOR {
            return false;
        }
        std::thread::sleep(RETRY_PAUSE);
    }
}

pub fn hold_back() {
    CRASH_MODE.store(true, Ordering::Relaxed);
}

pub fn go_on() {
    CRASH_MODE.store(false, Ordering::Relaxed);
}
