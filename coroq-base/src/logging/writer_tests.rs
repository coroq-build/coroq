// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Barrier, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use tracing_subscriber::layer::SubscriberExt as _;

const PLAIN: Kind = Kind { urgent: false, info: false, file: true };
const URGENT: Kind = Kind { urgent: true, info: false, file: true };

fn serial() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("coroq-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open_log(path: &Path) -> File {
    File::options().create(true).append(true).open(path).unwrap()
}

struct BlockOnce(Option<Arc<Barrier>>);

impl Write for BlockOnce {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(gate) = self.0.take() {
            gate.wait();
            gate.wait();
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn stalled(path: &Path) -> (AsyncMakeWriter, Arc<Barrier>) {
    let gate = Arc::new(Barrier::new(2));
    let file = Some(Arc::new(open_log(path)));
    let queue = Queue::start(BlockOnce(Some(gate.clone())), file.clone()).unwrap();
    let writer = AsyncMakeWriter { queue: Some(Arc::new(queue)), file, file_level: LevelFilter::TRACE };
    writer.submit(b"stall\n".to_vec(), PLAIN);
    gate.wait();
    (writer, gate)
}

#[test]
fn bounded_queue_drops_info_without_blocking_and_reports_count() {
    let _turn = serial();
    let dir = Scratch::new("log-overflow");
    let path = dir.0.join("log");
    let (writer, gate) = stalled(&path);
    let queue = writer.queue.clone().unwrap();
    let (done, elapsed) = mpsc::channel();
    let producer = thread::spawn(move || {
        let start = Instant::now();
        for _ in 0..QUEUE_CAP + 50 {
            writer.make_writer().write_all(b"info\n").unwrap();
        }
        let _ = done.send(start.elapsed());
    });
    let duration = elapsed.recv_timeout(Duration::from_secs(2));
    let count = queue.dropped.load(Ordering::Relaxed);
    gate.wait();
    producer.join().unwrap();
    assert!(duration.unwrap() < Duration::from_millis(100));
    assert_eq!(count, 50);
    assert!(queue.flush(FLUSH_TIMEOUT));
    let log = fs::read_to_string(&path).unwrap();
    assert_eq!(log.matches("info\n").count(), QUEUE_CAP);
    assert_eq!(log.matches("logging: dropped 50 log events while the output was slow\n").count(), 1);
}

#[test]
fn warnings_and_errors_are_never_dropped_when_the_queue_is_full() {
    let _turn = serial();
    let dir = Scratch::new("log-urgent");
    let path = dir.0.join("log");
    let (writer, gate) = stalled(&path);
    let queue = writer.queue.clone().unwrap();
    let sub = tracing_subscriber::registry().with(tracing_subscriber::fmt::layer().with_ansi(true).with_writer(writer));
    let (done, ready) = mpsc::channel();
    let stderr = io::stderr().lock();
    let producer = thread::spawn(move || {
        tracing::subscriber::with_default(sub, || {
            for _ in 0..QUEUE_CAP {
                tracing::info!("queued");
            }
            let start = Instant::now();
            for _ in 0..2 {
                tracing::warn!("urgent warning");
                tracing::error!("urgent failure");
            }
            let _ = done.send(start.elapsed());
        });
    });
    let result = ready.recv_timeout(Duration::from_secs(2));
    drop(stderr);
    let before_drain = fs::read_to_string(&path).unwrap();
    gate.wait();
    producer.join().unwrap();
    assert!(result.unwrap() < URGENT_TIMEOUT);
    assert_eq!(before_drain.matches("urgent warning").count(), 2);
    assert_eq!(before_drain.matches("urgent failure").count(), 2);
    assert!(queue.flush(FLUSH_TIMEOUT));
    assert!(queue.wait_drained(Duration::ZERO));
    let log = fs::read_to_string(path).unwrap();
    assert_eq!(log.matches("urgent warning").count(), 2);
    assert_eq!(log.matches("urgent failure").count(), 2);
    assert_eq!(log.matches("queued").count(), QUEUE_CAP);
    assert!(!log.contains('\x1b'));
}

#[test]
fn timed_out_warning_is_delivered_once_when_the_worker_resumes() {
    let _turn = serial();
    let dir = Scratch::new("log-timeout");
    let path = dir.0.join("log");
    let (writer, gate) = stalled(&path);
    let queue = writer.queue.clone().unwrap();
    let (done, ready) = mpsc::channel();
    let stderr = io::stderr().lock();
    let producer = thread::spawn(move || {
        writer.submit(b"\x1b[33mpending warning\x1b[0m\n".to_vec(), URGENT);
        let _ = done.send(());
    });
    let result = ready.recv_timeout(Duration::from_secs(2));
    drop(stderr);
    let before_drain = fs::read_to_string(&path).unwrap();
    gate.wait();
    producer.join().unwrap();
    result.unwrap();
    assert!(before_drain.contains("\npending warning\n"));
    assert!(queue.flush(FLUSH_TIMEOUT));
    assert!(queue.wait_drained(Duration::ZERO));
    assert_eq!(fs::read_to_string(path).unwrap().matches("pending warning").count(), 1);
}

#[test]
fn shutdown_counts_in_flight_reservations_and_rejects_new_ones() {
    let queue = Queue::start(io::sink(), None).unwrap();
    assert!(queue.reserve());
    queue.shutdown(Duration::ZERO);
    assert!(!DIRECT_STDERR.get());
    assert!(!queue.reserve());
    queue.enqueue_line(b"reserved\n".to_vec(), false);
    assert!(queue.wait_drained(FLUSH_TIMEOUT));
    queue.shutdown(FLUSH_TIMEOUT);
    assert!(!DIRECT_STDERR.get());
}

#[test]
fn stalled_shutdown_is_bounded_and_bypasses_stderr_and_queue() {
    let _turn = serial();
    let dir = Scratch::new("log-shutdown");
    let path = dir.0.join("log");
    let (writer, gate) = stalled(&path);
    let queue = writer.queue.clone().unwrap();
    let (done, ready) = mpsc::channel();
    let stderr = io::stderr().lock();
    let producer = thread::spawn(move || {
        let queue = writer.queue.as_ref().unwrap();
        let drained = queue.wait_drained(Duration::from_millis(10));
        queue.shutdown(FLUSH_TIMEOUT);
        queue.shutdown(FLUSH_TIMEOUT);
        writer.submit(b"after shutdown\n".to_vec(), PLAIN);
        writer.submit(b"urgent after shutdown\n".to_vec(), URGENT);
        let _ = done.send(drained);
    });
    let result = ready.recv_timeout(Duration::from_secs(2));
    drop(stderr);
    let before_drain = fs::read_to_string(&path).unwrap();
    gate.wait();
    producer.join().unwrap();
    assert!(!result.unwrap());
    assert_eq!(queue.submitted.load(Ordering::Relaxed), DIRECT_MODE | 1);
    assert_eq!(before_drain, "stall\nafter shutdown\nurgent after shutdown\n");
    assert!(queue.wait_drained(FLUSH_TIMEOUT));
}

#[test]
fn ansi_strip_preserves_plain_text_file() {
    let dir = Scratch::new("log-ansi");
    let path = dir.0.join("log");
    let queue = Queue::start(io::sink(), Some(Arc::new(open_log(&path)))).unwrap();
    for line in ["\x1b[1;31mcaf\u{e9}\x1b[m\n", "\x1b[38:5:4m\u{4e16}\u{754c}\x1b[0m\n", "plain\n"] {
        assert!(queue.reserve());
        queue.enqueue_line(line.as_bytes().to_vec(), true);
    }
    assert!(queue.reserve());
    queue.enqueue_line(b"stderr only\n".to_vec(), false);
    drop(queue);
    assert_eq!(fs::read_to_string(path).unwrap(), "caf\u{e9}\n\u{4e16}\u{754c}\nplain\n");
}

#[test]
fn only_complete_colour_sequences_are_stripped() {
    let mut scratch = Vec::new();
    assert_eq!(plain_text(b"a\x1b[1;31mb\x1b[0m\x1b[zc\x1b", &mut scratch), b"ab\x1b[zc\x1b");
    assert_eq!(plain_text(b"no escape", &mut scratch), b"no escape");
}

#[test]
fn crash_tail_holds_lines_still_waiting_in_the_queue() {
    let _turn = serial();
    let dir = Scratch::new("log-tail");
    let path = dir.0.join("log");
    let (writer, gate) = stalled(&path);
    let queue = writer.queue.clone().unwrap();
    writer.make_writer().write_all(b"\x1b[2mtail\x1b[0m marker 7f3a\n").unwrap();
    let mut seen = Vec::new();
    assert!(crate::logging::recent_lines(&mut |line| seen.push(line.to_owned())));
    assert_eq!(seen.last().map(String::as_str), Some("tail marker 7f3a"));
    assert!(!fs::read_to_string(&path).unwrap().contains("marker 7f3a"));
    gate.wait();
    assert!(queue.flush(FLUSH_TIMEOUT));
    assert!(fs::read_to_string(&path).unwrap().contains("tail marker 7f3a\n"));
}

#[test]
fn flush_and_shutdown_write_out_the_session_log() {
    const CHILD: &str = "COROQ_TEST_LOG_FLUSH";
    if std::env::var_os(CHILD).is_some() {
        assert!(flush());
        wait_drained_lockfree(150);
        shutdown();
        let path = crate::logging::init_session().unwrap();
        assert_eq!(ACTIVE.get().is_none(), sync_log());
        let log = || fs::read_to_string(&path).unwrap();
        tracing::info!("before warning");
        tracing::warn!("urgent");
        assert!(log().contains("before warning"));
        assert!(log().contains("urgent"));
        tracing::info!("before flush");
        assert!(crate::logging::flush());
        assert!(log().contains("before flush"));
        tracing::info!("before native crash");
        wait_drained_lockfree(150);
        assert!(log().contains("before native crash"));
        tracing::info!("before shutdown");
        shutdown();
        shutdown();
        assert!(log().contains("before shutdown"));
        let submitted = ACTIVE.get().map(|queue| {
            assert!(DIRECT_STDERR.get());
            #[cfg(windows)]
            assert_ne!(worker_thread_id().unwrap(), 0);
            queue.submitted.load(Ordering::Relaxed)
        });
        tracing::warn!("after shutdown");
        assert!(log().contains("after shutdown"));
        assert_eq!(submitted, ACTIVE.get().map(|queue| queue.submitted.load(Ordering::Relaxed)));
        let mut tail = String::new();
        assert!(crate::logging::recent_lines(&mut |line| {
            tail.push_str(line);
            tail.push('\n');
        }));
        assert!(tail.contains("after shutdown"));
        return;
    }
    for sync in ["0", "1"] {
        let dir = Scratch::new("log-flush");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "logging::writer::tests::flush_and_shutdown_write_out_the_session_log"])
            .env(CHILD, "1")
            .env("COROQ_LOG_DIR", &dir.0)
            .env("COROQ_LOG", "info")
            .env("COROQ_SYNC_LOG", sync)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "COROQ_SYNC_LOG={sync}:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(fs::read_to_string(dir.0.join("engine.log")).unwrap().contains("before flush"));
    }
}

#[test]
fn a_flush_behind_an_urgent_line_is_answered_in_the_same_pass() {
    struct FlushProbe<'a> {
        ack: Receiver<()>,
        ack_seen: &'a mut Vec<bool>,
        output: &'a mut Vec<u8>,
    }

    impl Write for FlushProbe<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.output.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.ack_seen.push(self.ack.try_recv().is_ok());
            Ok(())
        }
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let (ack, done) = std::sync::mpsc::sync_channel(1);
    tx.send(LogMsg::Urgent(Arc::new(Mutex::new(Some(b"urgent error\n".to_vec()))), false)).unwrap();
    tx.send(LogMsg::Line(b"tail\n".to_vec(), false)).unwrap();
    tx.send(LogMsg::Flush(ack)).unwrap();
    drop(tx);

    let mut ack_seen = Vec::new();
    let mut output = Vec::new();
    let written = AtomicU64::new(0);
    drain(rx, &AtomicU64::new(0), &written, FlushProbe { ack: done, ack_seen: &mut ack_seen, output: &mut output }, None);
    assert_eq!(ack_seen, [false, true]);
    assert_eq!(output, b"urgent error\ntail\n");
    assert_eq!(written.load(Ordering::Relaxed), 2);
}
