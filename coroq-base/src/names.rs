// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::{Path, PathBuf};

pub const VARIABLES: &str = "COROQ_";
pub const MANIFEST: &str = "cqm";

pub fn folder() -> &'static str {
    if cfg!(windows) { "Coroq" } else { "coroq" }
}

pub fn variable_rest(name: &str) -> Option<&str> {
    name.get(..VARIABLES.len()).filter(|head| head.eq_ignore_ascii_case(VARIABLES)).map(|_| &name[VARIABLES.len()..])
}

pub fn cached_image(local: &Path, console: &str, hash: &str) -> Option<PathBuf> {
    let path = local.join(folder()).join("cache").join(console).join("images").join(format!("coroq-image-{hash}.dll"));
    path.is_file().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_start_with_the_product_name() {
        assert_eq!(variable_rest("COROQ_GAME_DIR"), Some("GAME_DIR"));
        assert_eq!(variable_rest("coroq_game_dir"), Some("game_dir"));
        assert_eq!(variable_rest("COROQ_"), Some(""));
        assert_eq!(variable_rest("GAME_DIR"), None);
        assert_eq!(variable_rest("CORO"), None);
    }
}
