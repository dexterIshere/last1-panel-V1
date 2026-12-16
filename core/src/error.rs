//! Errors are plain sentences in the UI language, shown as is.

use crate::i18n::is_english;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// Tool isn't installed (missing package).
    #[error("{}", missing_tool(.0))]
    MissingTool(String),
    /// Tool ran but failed, we keep its stderr.
    #[error("{}", tool_failed(.program, .detail))]
    ToolFailed { program: String, detail: String },
    /// Output we can't parse (newer tool version?).
    #[error("{}", unreadable(.0, .1))]
    Unreadable(String, String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Message(String),
}

impl CoreError {
    pub fn message(text: impl Into<String>) -> Self {
        Self::Message(text.into())
    }
}

fn missing_tool(program: &str) -> String {
    if is_english() { format!("{program} is not installed.") } else { format!("{program} n'est pas installé.") }
}

fn tool_failed(program: &str, detail: &str) -> String {
    let detail = detail.trim();
    match (is_english(), detail.is_empty()) {
        (true, true) => format!("{program} failed."),
        (true, false) => format!("{program} failed: {detail}"),
        (false, true) => format!("{program} a échoué."),
        (false, false) => format!("{program} a échoué : {detail}"),
    }
}

fn unreadable(program: &str, detail: &str) -> String {
    if is_english() {
        format!("Unexpected answer from {program} ({detail}).")
    } else {
        format!("Réponse inattendue de {program} ({detail}).")
    }
}

pub type CoreResult<T> = Result<T, CoreError>;
