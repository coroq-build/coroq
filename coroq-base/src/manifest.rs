// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;
use std::path::{Path, PathBuf};

pub const CONFIG: &str = "MicrosoftGame.config";
pub const TEXT: &str = "MicrosoftGame.Config.txt";

pub fn find_title_manifest(title_dir: &Path) -> Option<PathBuf> {
    let primary = title_dir.join(CONFIG);
    if primary.is_file() {
        return Some(primary);
    }
    let text = title_dir.join(TEXT);
    let mut fallback = text.is_file().then_some(text);
    if let Ok(entries) = fs::read_dir(title_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.eq_ignore_ascii_case(CONFIG) && entry.path().is_file() {
                return Some(entry.path());
            }
            if fallback.is_none() && name.eq_ignore_ascii_case(TEXT) && entry.path().is_file() {
                fallback = Some(entry.path());
            }
        }
    }
    fallback
}

pub fn is_fallback(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("coroq-manifest-{tag}-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn named(found: Option<PathBuf>) -> Option<String> {
        found.and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
    }

    #[test]
    fn nothing_beside_the_game_finds_nothing() {
        let d = Dir::new("none");
        assert_eq!(find_title_manifest(&d.0), None);
    }

    #[test]
    fn config_wins_over_the_text_copy_whatever_the_case() {
        let d = Dir::new("both");
        for text in ["MicrosoftGame.Config.txt", "MICROSOFTGAME.CONFIG.TXT"] {
            fs::write(d.0.join(text), "<Game/>").unwrap();
            let found = find_title_manifest(&d.0);
            assert_eq!(named(found.clone()).as_deref(), Some("microsoftgame.config.txt"));
            assert!(found.as_deref().is_some_and(is_fallback));
            for config in ["MicrosoftGame.config", "MicrosoftGame.Config", "mICROSOFTgame.CONFIG"] {
                fs::write(d.0.join(config), "<Game/>").unwrap();
                let found = find_title_manifest(&d.0);
                assert_eq!(named(found.clone()).as_deref(), Some("microsoftgame.config"));
                assert!(!found.as_deref().is_some_and(is_fallback));
                fs::remove_file(d.0.join(config)).unwrap();
            }
            fs::remove_file(d.0.join(text)).unwrap();
        }
    }

    #[test]
    fn a_folder_is_not_a_manifest() {
        let d = Dir::new("folder");
        fs::create_dir(d.0.join(CONFIG)).unwrap();
        assert_eq!(find_title_manifest(&d.0), None);
        fs::write(d.0.join(TEXT), "<Game/>").unwrap();
        assert_eq!(named(find_title_manifest(&d.0)).as_deref(), Some("microsoftgame.config.txt"));
    }
}
