//! Release notes, baked in at build time from commit messages
//! (tools/release-notes.sh, the `Joueurs:` and `Players:` lines).
//! After an update we show the notes of every commit newer than the old version:
//! three in the "up to date" notification, the latest ones in the window until dismissed.

use crate::i18n::t;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// This build's list (empty unless it's a release build).
pub const EMBEDDED: &str = include_str!(concat!(env!("OUT_DIR"), "/release-notes.tsv"));

/// A PC left off for months doesn't get a whole page to read.
const MOST: usize = 8;

/// One note, in both languages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub fr: String,
    pub en: String,
}

impl Note {
    pub fn text(&self) -> String {
        t(&self.fr, if self.en.is_empty() { &self.fr } else { &self.en })
    }
}

/// Commits in the list (newest first) with their notes.
pub fn parse(text: &str) -> Vec<(String, Vec<Note>)> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut fields = line.split('\t');
            let commit = fields.next().unwrap_or_default().trim().to_string();
            let split = |value: Option<&str>| -> Vec<String> {
                value
                    .unwrap_or_default()
                    .split('\u{1e}')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            };
            let (fr, en) = (split(fields.next()), split(fields.next()));
            let notes = (0..fr.len().max(en.len()))
                .map(|i| Note {
                    fr: fr.get(i).or(en.get(i)).cloned().unwrap_or_default(),
                    en: en.get(i).or(fr.get(i)).cloned().unwrap_or_default(),
                })
                .collect();
            (commit, notes)
        })
        .collect()
}

/// Notes from commits newer than `previous`, the latest ones. Nothing if `previous` isn't in the
/// list (too old, or a local build).
pub fn since(text: &str, previous: &str) -> Vec<Note> {
    let list = parse(text);

    let Some(index) = list.iter().position(|(commit, _)| previous.starts_with(commit.as_str())) else {
        return Vec::new();
    };
    list[..index].iter().flat_map(|(_, notes)| notes.clone()).take(MOST).collect()
}

/// What's new, for the window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct News {
    pub version: String,
    pub notes: Vec<Note>,
}

/// On service start: did the version change since last time? If so, keep its
/// notes for the window (`news.json` in `cache`). Current commit is saved for next time.
pub fn on_start(cache: &Path, text: &str, version: &str) -> Option<News> {
    let current = parse(text).first().map(|(commit, _)| commit.clone())?;
    let seen = cache.join("release-commit");
    let previous = fs::read_to_string(&seen).ok().map(|s| s.trim().to_string());

    let _ = fs::create_dir_all(cache);
    let _ = fs::write(&seen, &current);

    let notes = since(text, &previous.filter(|p| *p != current)?);
    if notes.is_empty() {
        return None;
    }

    let news = News { version: version.to_string(), notes };
    let _ = fs::write(cache.join("news.json"), serde_json::to_string(&news).unwrap_or_default());
    Some(news)
}

/// Notes the player hasn't dismissed yet.
pub fn pending(cache: &Path) -> Option<News> {
    serde_json::from_str(&fs::read_to_string(cache.join("news.json")).ok()?).ok()
}

pub fn dismiss(cache: &Path) {
    let _ = fs::remove_file(cache.join("news.json"));
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "c3c3c3c\tCarte libérée d'un clic\x1eTextes plus simples\tCard unlocked in one click\x1eSimpler texts\n\
                        b2b2b2b\n\
                        a1a1a1a\tCourbe de chaque partie\tA chart for each game\n\
                        9090909\tAncienne note\tOld note\n";

    #[test]
    fn notes_newer_than_the_previous_version() {
        let notes = since(LIST, "a1a1a1a4f00");
        assert_eq!(
            notes,
            [
                Note { fr: "Carte libérée d'un clic".into(), en: "Card unlocked in one click".into() },
                Note { fr: "Textes plus simples".into(), en: "Simpler texts".into() },
            ]
        );
        assert!(since(LIST, "c3c3c3c").is_empty(), "already up to date");
        assert!(since(LIST, "ffffff0").is_empty(), "unknown previous version: nothing");

        let long: String = (10..30).rev().map(|i| format!("abcde{i}\tNote {i}\tNote {i}\n")).collect();
        let notes = since(&long, "abcde10");
        assert_eq!(
            notes.iter().map(|note| note.fr.as_str()).collect::<Vec<_>>(),
            (22..30).rev().map(|i| format!("Note {i}")).collect::<Vec<_>>()
        );
    }

    #[test]
    fn news_are_kept_until_dismissed() {
        let dir = tempfile::tempdir().unwrap();
        // first run: commit gets saved, nothing to show
        assert_eq!(on_start(dir.path(), "a1a1a1a\tCourbe\tChart\n", "0.1.0.r90"), None);
        // update
        let news = on_start(dir.path(), LIST, "0.1.0.r95").unwrap();
        assert_eq!(news.version, "0.1.0.r95");
        assert_eq!(news.notes.len(), 2);
        assert_eq!(pending(dir.path()), Some(news));
        // restart, no update: nothing new, old notes stay
        assert_eq!(on_start(dir.path(), LIST, "0.1.0.r95"), None);
        assert!(pending(dir.path()).is_some());
        dismiss(dir.path());
        assert_eq!(pending(dir.path()), None);
        // local build (empty list): nothing
        assert_eq!(on_start(dir.path(), "", "0.1.0"), None);
    }
}
