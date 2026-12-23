// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::MakeWriter;

use super::report::{self, Sink};
use super::session;

const QUEUE_CAP: usize = 1024;
const BATCH_SIZE: usize = 64;
const FLUSH_TIMEOUT: Duration = Duration::from_millis(500);
const URGENT_TIMEOUT: Duration = Duration::from_millis(250);
const LOCKFREE_MOST: Duration = Duration::from_millis(150);

static ACTIVE: OnceLock<Arc<Queue>> = OnceLock::new();

pub(super) fn sync_log() -> bool {
    static SYNC: OnceLock<bool> = OnceLock::new();
    *SYNC.get_or_init(|| std::env::var_os("COROQ_SYNC_LOG").is_some_and(|v| v == "1"))
}

pub(super) fn activate(queue: Option<Arc<Queue>>) {
    match queue {
        Some(queue) => {
            let _ = ACTIVE.set(queue);
            tracing::info!(
                "logging: lines go through a queue of {QUEUE_CAP} to the coroq-log thread \
                 (COROQ_SYNC_LOG=1: written in place)"
            );
        }
        None if sync_log() => tracing::info!("logging: lines written in place (COROQ_SYNC_LOG=1)"),
        None => {}
    }
}

pub(super) fn queued() -> bool {
    ACTIVE.get().is_some()
}

pub(super) fn flush() -> bool {
    let Some(queue) = ACTIVE.get() else {
        return true;
    };
    if queue.submitted.load(Ordering::Relaxed) & DIRECT_MODE != 0 || queue.on_worker() {
        return queue.wait_drained(Duration::ZERO);
    }
    queue.flush(FLUSH_TIMEOUT)
}

pub fn shutdown() {
    if let Some(queue) = ACTIVE.get() {
        session::ending();
        queue.shutdown(FLUSH_TIMEOUT);
    }
}

pub fn wait_drained_lockfree(max_ms: u64) {
    if let Some(queue) = ACTIVE.get()
        && !queue.on_worker()
    {
        queue.wait_drained(Duration::from_millis(max_ms).min(LOCKFREE_MOST));
    }
}

pub fn worker_thread_id() -> Option<u32> {
    ACTIVE.get().map(|queue| queue.worker_id()).filter(|&id| id != 0)
}

#[cfg(windows)]
mod os {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    use std::thread::JoinHandle;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetThreadId(thread: RawHandle) -> u32;
        fn GetCurrentThreadId() -> u32;
    }

    pub(super) fn thread_id<T>(thread: &JoinHandle<T>) -> u32 {
        unsafe { GetThreadId(thread.as_raw_handle()) }
    }

    pub(super) fn current_thread_id() -> u32 {
        unsafe { GetCurrentThreadId() }
    }
}

#[cfg(not(windows))]
mod os {
    use std::thread::JoinHandle;

    pub(super) fn thread_id<T>(_: &JoinHandle<T>) -> u32 {
        0
    }

    pub(super) fn current_thread_id() -> u32 {
        0
    }
}

enum LogMsg {
    Line(Vec<u8>, bool),
    Urgent(Arc<Mutex<Option<Vec<u8>>>>, bool),
    Flush(SyncSender<()>),
}

const DIRECT_MODE: u64 = 1 << 63;

thread_local! {
    static DIRECT_STDERR: Cell<bool> = const { Cell::new(false) };
    static SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

pub(super) struct Queue {
    tx: SyncSender<LogMsg>,
    dropped: Arc<AtomicU64>,
    submitted: AtomicU64,
    written: Arc<AtomicU64>,
    worker: ShutdownGuard,
}

struct ShutdownGuard(Option<JoinHandle<()>>);

impl Drop for ShutdownGuard {
    fn drop(&mut self) {
        if let Some(worker) = self.0.take() {
            let _ = worker.join();
        }
    }
}

impl Queue {
    fn start(stderr: impl Write + Send + 'static, file: Option<Arc<File>>) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(QUEUE_CAP);
        let dropped = Arc::new(AtomicU64::new(0));
        let count = dropped.clone();
        let written = Arc::new(AtomicU64::new(0));
        let completed = written.clone();
        let worker = thread::Builder::new()
            .name("coroq-log".into())
            .spawn(move || drain(rx, &count, &completed, stderr, file.as_deref()))?;
        Ok(Self {
            tx,
            dropped,
            submitted: AtomicU64::new(0),
            written,
            worker: ShutdownGuard(Some(worker)),
        })
    }

    fn worker_id(&self) -> u32 {
        self.worker.0.as_ref().map_or(0, os::thread_id)
    }

    fn on_worker(&self) -> bool {
        let worker = self.worker_id();
        worker != 0 && os::current_thread_id() == worker
    }

    fn reserve(&self) -> bool {
        self.submitted
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n & DIRECT_MODE == 0).then_some(n + 1))
            .is_ok()
    }

    fn enqueue_line(&self, line: Vec<u8>, file: bool) {
        if self.tx.try_send(LogMsg::Line(line, file)).is_err() {
            self.submitted.fetch_sub(1, Ordering::Relaxed);
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn wait_drained(&self, timeout: Duration) -> bool {
        let mut target = self.submitted.load(Ordering::Relaxed) & !DIRECT_MODE;
        let start = Instant::now();
        while self.written.load(Ordering::Relaxed) < target {
            if start.elapsed() >= timeout {
                return false;
            }
            thread::yield_now();
            target = target.min(self.submitted.load(Ordering::Relaxed) & !DIRECT_MODE);
        }
        true
    }

    fn shutdown(&self, timeout: Duration) {
        if self.submitted.fetch_or(DIRECT_MODE, Ordering::Relaxed) & DIRECT_MODE == 0 {
            DIRECT_STDERR.set(self.wait_drained(timeout));
        }
    }

    fn flush(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (ack, done) = mpsc::sync_channel(1);
        let mut msg = LogMsg::Flush(ack);
        loop {
            match self.tx.try_send(msg) {
                Ok(()) => return done.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_ok(),
                Err(TrySendError::Full(retry)) if Instant::now() < deadline => {
                    msg = retry;
                    thread::sleep(Duration::from_millis(1));
                }
                Err(_) => return false,
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Kind {
    urgent: bool,
    info: bool,
    file: bool,
}

pub(super) struct AsyncMakeWriter {
    queue: Option<Arc<Queue>>,
    file: Option<Arc<File>>,
    file_level: LevelFilter,
}

impl AsyncMakeWriter {
    pub(super) fn new(file: Option<Arc<File>>, file_level: LevelFilter) -> Self {
        let queue = if sync_log() {
            None
        } else {
            match Queue::start(io::stderr(), file.clone()) {
                Ok(queue) => Some(Arc::new(queue)),
                Err(error) => {
                    eprintln!("logging: the writer thread did not start ({error}); lines are written in place");
                    None
                }
            }
        };
        Self { queue, file, file_level }
    }

    pub(super) fn queue(&self) -> Option<Arc<Queue>> {
        self.queue.clone()
    }

    fn write_file(&self, line: &[u8], file: bool) {
        if file && let Some(mut out) = self.file.as_deref() {
            let _ = session::write(&mut out, plain_text(line, &mut Vec::new()));
        }
    }

    fn direct(&self, line: &[u8], file: bool) {
        self.write_file(line, file);
        let _ = io::stderr().write_all(line);
    }

    fn in_place(&self, line: &[u8], kind: Kind) {
        let mut scratch = Vec::new();
        if kind.info && report::defer(Sink::Stderr, line) {
            if kind.file {
                report::defer(Sink::Session, plain_text(line, &mut scratch));
            }
            return;
        }
        if kind.file {
            let plain = plain_text(line, &mut scratch);
            session::keep(plain);
            if let Some(mut out) = self.file.as_deref() {
                let _ = session::write(&mut out, plain);
            }
        }
        let _ = io::stderr().write_all(line);
    }

    fn submit(&self, line: Vec<u8>, kind: Kind) {
        let Some(queue) = &self.queue else {
            return self.in_place(&line, kind);
        };
        if kind.file {
            keep_plain(&line);
        }
        if !queue.reserve() {
            return if DIRECT_STDERR.get() { self.direct(&line, kind.file) } else { self.write_file(&line, kind.file) };
        }
        if !kind.urgent {
            queue.enqueue_line(line, kind.file);
            return;
        }

        let pending = Arc::new(Mutex::new(Some(line)));
        let queued = queue.tx.try_send(LogMsg::Urgent(pending.clone(), kind.file)).is_ok();
        if !queued || !queue.flush(URGENT_TIMEOUT) {
            let line = pending.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(line) = line {
                self.write_file(&line, kind.file);
                queue.submitted.fetch_sub(1, Ordering::Relaxed);
            }
        }
    }
}

impl<'a> MakeWriter<'a> for AsyncMakeWriter {
    type Writer = LineWriter<'a>;

    fn make_writer(&'a self) -> LineWriter<'a> {
        LineWriter {
            output: self,
            buf: Vec::with_capacity(256),
            kind: Kind { urgent: false, info: false, file: self.file.is_some() },
        }
    }

    fn make_writer_for(&'a self, meta: &tracing::Metadata<'_>) -> LineWriter<'a> {
        let mut writer = self.make_writer();
        let level = *meta.level();
        writer.kind = Kind {
            urgent: level <= tracing::Level::WARN,
            info: level == tracing::Level::INFO,
            file: self.file.is_some() && level <= self.file_level,
        };
        writer
    }
}

pub(super) struct LineWriter<'a> {
    output: &'a AsyncMakeWriter,
    buf: Vec<u8>,
    kind: Kind,
}

impl Write for LineWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buf.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for LineWriter<'_> {
    fn drop(&mut self) {
        self.output.submit(std::mem::take(&mut self.buf), self.kind);
    }
}

fn keep_plain(line: &[u8]) {
    let kept = SCRATCH
        .try_with(|scratch| match scratch.try_borrow_mut() {
            Ok(mut scratch) => {
                session::keep(plain_text(line, &mut scratch));
                true
            }
            Err(_) => false,
        })
        .unwrap_or(false);
    if !kept {
        session::keep(plain_text(line, &mut Vec::new()));
    }
}

fn plain_text<'a>(mut line: &'a [u8], scratch: &'a mut Vec<u8>) -> &'a [u8] {
    if !line.contains(&0x1b) {
        return line;
    }
    scratch.clear();
    while let Some(at) = line.iter().position(|&b| b == 0x1b) {
        scratch.extend_from_slice(&line[..at]);
        line = &line[at + 1..];
        if let Some(params) = line.strip_prefix(b"[") {
            let n = params.iter().take_while(|&&b| b.is_ascii_digit() || matches!(b, b';' | b':')).count();
            if params.get(n) == Some(&b'm') {
                line = &params[n + 1..];
                continue;
            }
        }
        scratch.push(0x1b);
    }
    scratch.extend_from_slice(line);
    scratch
}

fn drain(rx: Receiver<LogMsg>, dropped: &AtomicU64, written: &AtomicU64, stderr: impl Write, file: Option<&File>) {
    let mut stderr = BufWriter::new(stderr);
    let mut file = file.map(BufWriter::new);
    let mut scratch = Vec::new();
    loop {
        let first = rx.recv().ok();
        let closed = first.is_none();
        let mut ack = None;
        let mut events = 0;
        for msg in first.into_iter().chain(rx.try_iter()).take(BATCH_SIZE) {
            let (line, to_file) = match msg {
                LogMsg::Line(line, to_file) => {
                    events += 1;
                    (line, to_file)
                }
                LogMsg::Urgent(pending, to_file) => {
                    let Some(line) = pending.lock().unwrap_or_else(PoisonError::into_inner).take() else {
                        continue;
                    };
                    events += 1;
                    if to_file && let Some(file) = &mut file {
                        let _ = session::write(file, plain_text(&line, &mut scratch));
                        let _ = file.flush();
                    }
                    let _ = stderr.write_all(&line);
                    continue;
                }
                LogMsg::Flush(done) => {
                    ack = Some(done);
                    break;
                }
            };
            if to_file && let Some(file) = &mut file {
                let _ = session::write(file, plain_text(&line, &mut scratch));
            }
            let _ = stderr.write_all(&line);
        }
        let count = dropped.swap(0, Ordering::Relaxed);
        if count != 0 {
            let notice = format!("logging: dropped {count} log events while the output was slow\n");
            if let Some(file) = &mut file {
                session::keep(notice.as_bytes());
                let _ = file.write_all(notice.as_bytes());
            }
            let _ = stderr.write_all(notice.as_bytes());
        }
        if let Some(file) = &mut file {
            let _ = file.flush();
        }
        let _ = stderr.flush();
        written.fetch_add(events, Ordering::Relaxed);
        if let Some(done) = ack {
            let _ = done.send(());
        }
        if closed {
            return;
        }
    }
}

#[cfg(test)]
#[path = "writer_tests.rs"]
mod tests;
