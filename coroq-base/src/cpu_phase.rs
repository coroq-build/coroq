// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::atomic::{AtomicU32, Ordering};

static PHASE: AtomicU32 = AtomicU32::new(0);

pub fn set(zone: Option<u32>) {
    PHASE.store(zone.unwrap_or(0), Ordering::Relaxed);
}

pub fn get() -> u32 {
    PHASE.load(Ordering::Relaxed)
}
