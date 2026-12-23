// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs::File;
use std::sync::Arc;

use tracing_subscriber::filter::{EnvFilter, LevelFilter, filter_fn};
use tracing_subscriber::fmt;
use tracing_subscriber::layer::{Layer as _, SubscriberExt as _};
use tracing_subscriber::util::SubscriberInitExt as _;

use super::PRECOMPILE;
use super::line::{self, Line};
use super::precompile::Stream;
use super::session;
use super::writer::{self, AsyncMakeWriter};

pub(super) enum Output {
    Stderr,
    Session,
    Precompile(File),
}

const CEILING: LevelFilter = if cfg!(feature = "diagnostics") { LevelFilter::TRACE } else { LevelFilter::INFO };

const DEFAULT_FILTER: &str = if cfg!(feature = "diagnostics") { "info,coroq=debug" } else { "info" };

fn chosen_filter() -> Option<EnvFilter> {
    let directives = std::env::var("COROQ_LOG").or_else(|_| std::env::var("RUST_LOG")).ok()?;
    EnvFilter::try_new(directives).ok()
}

pub(super) fn install(output: Output) {
    let chosen = chosen_filter();
    let session_level = if chosen.is_some() { LevelFilter::TRACE } else { LevelFilter::INFO };
    let filter = chosen.unwrap_or_else(|| EnvFilter::new(DEFAULT_FILTER));
    let (session, precompile) = match output {
        Output::Stderr => (None, None),
        Output::Session => (session::file(), None),
        Output::Precompile(file) => (None, Some(Arc::new(file))),
    };
    let lines = AsyncMakeWriter::new(session, session_level);
    let queue = lines.queue();
    let report = precompile.clone().map(|file| {
        let wanted = filter_fn(|meta| meta.target() == PRECOMPILE && *meta.level() <= LevelFilter::INFO);
        fmt::layer()
            .event_format(Line)
            .with_ansi(false)
            .with_writer(Stream::report(file))
            .with_filter(wanted.with_max_level_hint(LevelFilter::INFO))
    });
    let warnings = precompile.map(|file| {
        let wanted = filter_fn(|meta| meta.target() != PRECOMPILE && *meta.level() <= LevelFilter::WARN);
        fmt::layer()
            .event_format(Line)
            .with_ansi(false)
            .with_writer(Stream::warnings(file))
            .with_filter(wanted.with_max_level_hint(LevelFilter::WARN))
    });
    let installed = tracing_subscriber::registry()
        .with(CEILING)
        .with(filter)
        .with(fmt::layer().event_format(Line).with_ansi(line::colour()).with_writer(lines))
        .with(report)
        .with(warnings)
        .try_init()
        .is_ok();
    if installed {
        writer::activate(queue);
    }
}
