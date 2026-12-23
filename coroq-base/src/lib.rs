// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

pub mod bounded;
pub mod code_only;
pub mod config;
pub mod cpu_phase;
pub mod hex;
pub mod last_state;
pub mod names;
pub mod logging;
pub mod manifest;
pub mod out;
pub mod overlays;
pub mod policy;
pub mod privacy;
pub mod problem;
pub mod store;

pub use code_only::code_only;
pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};

pub fn prefer_high_reserve() -> bool {
    static HIGH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HIGH.get_or_init(|| std::env::var_os("COROQ_HIGH_RESERVE").is_none_or(|v| v != "0"))
}
