//! UI language: French if the system is in French, English otherwise
//! (same as go-to-linux and last1.fun). The window can switch it.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// Picks the language from `LC_ALL`, `LC_MESSAGES`, then `LANG`.
pub fn init_from_env() {
    let lang = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    set_english(!lang.starts_with("fr"));
}

pub fn set_english(english: bool) {
    ENGLISH.store(english, Ordering::Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// The text in the current UI language.
pub fn t(fr: &str, en: &str) -> String {
    if is_english() { en } else { fr }.to_string()
}

/// Between a name and its value.
pub fn colon() -> &'static str {
    if is_english() { ": " } else { " : " }
}

/// Between two items of a list that already have commas.
pub fn semicolon() -> &'static str {
    if is_english() { "; " } else { " ; " }
}

/// `12 GB`.
pub fn gb(value: impl std::fmt::Display) -> String {
    t(&format!("{value} Go"), &format!("{value} GB"))
}
