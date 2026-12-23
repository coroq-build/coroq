// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cell::RefCell;
use std::io::{self, Write};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, mpsc};

const BACKLOG: usize = 8;

#[derive(Default)]
struct Batch {
    stderr: Vec<u8>,
    session: Vec<u8>,
}

thread_local! {
    static REPORT: RefCell<Option<Batch>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy)]
pub(super) enum Sink {
    Stderr,
    Session,
}

pub(super) fn defer(sink: Sink, bytes: &[u8]) -> bool {
    REPORT
        .try_with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(batch) = slot.as_mut() else {
                return false;
            };
            match sink {
                Sink::Stderr => batch.stderr.extend_from_slice(bytes),
                Sink::Session => batch.session.extend_from_slice(bytes),
            }
            true
        })
        .unwrap_or(false)
}

#[must_use]
pub fn frame_report() -> impl Drop {
    struct Guard(bool, PhantomData<Rc<()>>);
    impl Drop for Guard {
        fn drop(&mut self) {
            if self.0
                && let Some(batch) = REPORT.take()
                && !(batch.stderr.is_empty() && batch.session.is_empty())
            {
                submit(batch);
            }
        }
    }
    let outer = !super::writer::queued()
        && REPORT.with_borrow_mut(|slot| {
            if slot.is_some() {
                return false;
            }
            *slot = Some(Batch::default());
            true
        });
    Guard(outer, PhantomData)
}

fn write_out(batch: &Batch) {
    if !batch.stderr.is_empty() {
        let _ = io::stderr().write_all(&batch.stderr);
    }
    if !batch.session.is_empty() {
        super::session::record(&batch.session);
    }
}

fn submit(batch: Batch) {
    static OMITTED: AtomicU64 = AtomicU64::new(0);
    static QUEUE: OnceLock<Option<mpsc::SyncSender<Batch>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Batch>(BACKLOG);
        std::thread::Builder::new()
            .name("coroq-frame-reports".into())
            .spawn(move || {
                for batch in rx {
                    write_out(&batch);
                    let missed = OMITTED.swap(0, Ordering::Relaxed);
                    if missed != 0 {
                        let line = format!("frame reports: {missed} skipped while the log was busy\n");
                        let _ = io::stderr().write_all(line.as_bytes());
                        super::session::record(line.as_bytes());
                    }
                }
            })
            .ok()
            .map(|_| tx)
    });
    match queue {
        Some(queue) => {
            if queue.try_send(batch).is_err() {
                OMITTED.fetch_add(1, Ordering::Relaxed);
            }
        }
        None => write_out(&batch),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_reports_keep_one_batch_until_the_outer_scope_ends() {
        let report = frame_report();
        assert!(defer(Sink::Stderr, b"first"));
        {
            let _nested = frame_report();
            assert!(defer(Sink::Stderr, b"second"));
            assert!(defer(Sink::Session, b"line"));
        }
        let batch = REPORT.take().expect("the outer scope is still open");
        drop(report);
        assert_eq!(batch.stderr, b"firstsecond");
        assert_eq!(batch.session, b"line");
        assert!(!defer(Sink::Stderr, b"after"));
    }
}
