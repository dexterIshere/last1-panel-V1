//! Valve's text KeyValues format (libraryfolders.vdf, appmanifest_*.acf,
//! localconfig.vdf). Read into an ordered tree and written back the way Steam
//! writes it, so the file only differs by what we changed.

use crate::i18n::t;
use std::fmt::Write;

/// Blocks inside one another, at most (Steam's files stop around ten): copying, writing or
/// dropping the tree goes one call deeper per block. Past that the file is a broken one.
const MAX_DEPTH: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Block(Block),
}

/// A `{ ... }` block. Keys stay in file order (Steam is fine with duplicates).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Block {
    pub entries: Vec<(String, Value)>,
}

impl Block {
    /// Value of `key`, case-insensitive (Steam writes "apps" or "Apps", depends).
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.iter().find(|(name, _)| name.eq_ignore_ascii_case(key)).map(|(_, value)| value)
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::Text(text) => Some(text),
            Value::Block(_) => None,
        }
    }

    pub fn block(&self, key: &str) -> Option<&Block> {
        match self.get(key)? {
            Value::Block(block) => Some(block),
            Value::Text(_) => None,
        }
    }

    /// Block at the end of a key path.
    pub fn path(&self, keys: &[&str]) -> Option<&Block> {
        keys.iter().try_fold(self, |block, key| block.block(key))
    }

    /// Block `key`, created at the end if missing or if it was text.
    pub fn block_mut(&mut self, key: &str) -> &mut Block {
        let index = match self.entries.iter().position(|(name, _)| name.eq_ignore_ascii_case(key)) {
            Some(index) => {
                if !matches!(self.entries[index].1, Value::Block(_)) {
                    self.entries[index].1 = Value::Block(Block::default());
                }
                index
            }
            None => {
                self.entries.push((key.to_string(), Value::Block(Block::default())));
                self.entries.len() - 1
            }
        };
        match &mut self.entries[index].1 {
            Value::Block(block) => block,
            Value::Text(_) => unreachable!("replaced by a block just above"),
        }
    }

    pub fn path_mut(&mut self, keys: &[&str]) -> &mut Block {
        keys.iter().fold(self, |block, key| block.block_mut(key))
    }

    /// Sets `key` to the text `value`, in place if it already exists.
    pub fn set_text(&mut self, key: &str, value: &str) {
        match self.entries.iter_mut().find(|(name, _)| name.eq_ignore_ascii_case(key)) {
            Some((_, slot)) => *slot = Value::Text(value.to_string()),
            None => self.entries.push((key.to_string(), Value::Text(value.to_string()))),
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.entries.retain(|(name, _)| !name.eq_ignore_ascii_case(key));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VdfError {
    #[error("{}", t("VDF : guillemet non fermé", "VDF: unclosed quote"))]
    UnclosedQuote,
    #[error("{}", t("VDF : bloc sans clé", "VDF: block without a key"))]
    BlockWithoutKey,
    #[error("{}", t("VDF : accolade fermante en trop", "VDF: one closing brace too many"))]
    UnexpectedClose,
    #[error("{}", t("VDF : accolade non fermée", "VDF: unclosed brace"))]
    UnclosedBlock,
    #[error("{}", t("VDF : trop de blocs imbriqués", "VDF: too many nested blocks"))]
    TooDeep,
    #[error("{}", key_alone(.0))]
    KeyWithoutValue(String),
}

fn key_alone(key: &str) -> String {
    t(&format!("VDF : clé « {key} » sans valeur"), &format!("VDF: key “{key}” without a value"))
}

enum Token {
    Text(String),
    Open,
    Close,
}

fn tokens(text: &str) -> Result<Vec<Token>, VdfError> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '{' => out.push(Token::Open),
            '}' => out.push(Token::Close),
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '"' => {
                let mut value = String::new();
                loop {
                    match chars.next().ok_or(VdfError::UnclosedQuote)? {
                        '"' => break,
                        '\\' => match chars.next().ok_or(VdfError::UnclosedQuote)? {
                            'n' => value.push('\n'),
                            't' => value.push('\t'),
                            other => value.push(other),
                        },
                        other => value.push(other),
                    }
                }
                out.push(Token::Text(value));
            }
            _ => {
                let mut value = String::from(c);
                while let Some(&next) = chars.peek() {
                    if next.is_whitespace() || next == '{' || next == '}' || next == '"' {
                        break;
                    }
                    value.push(next);
                    chars.next();
                }
                // platform conditions ([$WIN32]...) are skipped, same as Steam on Linux
                if !(value.starts_with('[') && value.ends_with(']')) {
                    out.push(Token::Text(value));
                }
            }
        }
    }
    Ok(out)
}

pub fn parse(text: &str) -> Result<Block, VdfError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut stack: Vec<(String, Block)> = Vec::new();
    let mut current = Block::default();
    let mut pending: Option<String> = None;
    for token in tokens(text)? {
        match token {
            Token::Text(text) => match pending.take() {
                None => pending = Some(text),
                Some(key) => current.entries.push((key, Value::Text(text))),
            },
            Token::Open => {
                let key = pending.take().ok_or(VdfError::BlockWithoutKey)?;
                if stack.len() >= MAX_DEPTH {
                    return Err(VdfError::TooDeep);
                }
                stack.push((key, std::mem::take(&mut current)));
            }
            Token::Close => {
                if let Some(key) = pending.take() {
                    return Err(VdfError::KeyWithoutValue(key));
                }
                let (key, mut parent) = stack.pop().ok_or(VdfError::UnexpectedClose)?;
                parent.entries.push((key, Value::Block(std::mem::take(&mut current))));
                current = parent;
            }
        }
    }
    if !stack.is_empty() {
        return Err(VdfError::UnclosedBlock);
    }
    if let Some(key) = pending {
        return Err(VdfError::KeyWithoutValue(key));
    }
    Ok(current)
}

/// Text in Steam's layout: tabs, two tabs between key and value, braces on
/// their own line.
pub fn serialize(root: &Block) -> String {
    let mut out = String::new();
    write_block(&mut out, root, 0);
    out
}

fn write_block(out: &mut String, block: &Block, depth: usize) {
    let indent = "\t".repeat(depth);
    for (key, value) in &block.entries {
        match value {
            Value::Text(text) => {
                let _ = writeln!(out, "{indent}\"{}\"\t\t\"{}\"", escape(key), escape(text));
            }
            Value::Block(child) => {
                let _ = writeln!(out, "{indent}\"{}\"", escape(key));
                let _ = writeln!(out, "{indent}{{");
                write_block(out, child, depth + 1);
                let _ = writeln!(out, "{indent}}}");
            }
        }
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARIES: &str = r#""libraryfolders"
{
	"0"
	{
		"path"		"/home/joueur/.local/share/Steam"
		"label"		""
		"apps"
		{
			"228980"		"233052342"
		}
	}
	"1"
	{
		"path"		"/mnt/windows-d/SteamLibrary"
		"label"		"Jeux"
		"apps"
		{
			"1091500"		"70523498135"
		}
	}
}
"#;

    #[test]
    fn reads_nested_blocks() {
        let root = parse(LIBRARIES).unwrap();
        let folders = root.block("LibraryFolders").unwrap();
        assert_eq!(folders.path(&["1"]).unwrap().text("path"), Some("/mnt/windows-d/SteamLibrary"));
        assert_eq!(folders.path(&["1", "apps"]).unwrap().text("1091500"), Some("70523498135"));
    }

    #[test]
    fn writes_back_identically() {
        assert_eq!(serialize(&parse(LIBRARIES).unwrap()), LIBRARIES);
    }

    #[test]
    fn escapes_survive_a_round_trip() {
        let text = "\"apps\"\n{\n\t\"570\"\n\t{\n\t\t\"LaunchOptions\"\t\t\"PROTON_LOG=1 \\\"%command%\\\" -path C:\\\\Jeux\"\n\t}\n}\n";
        let root = parse(text).unwrap();
        assert_eq!(
            root.path(&["apps", "570"]).unwrap().text("LaunchOptions"),
            Some(r#"PROTON_LOG=1 "%command%" -path C:\Jeux"#)
        );
        assert_eq!(serialize(&root), text);
    }

    #[test]
    fn comments_conditions_and_bare_words() {
        let root = parse("// commentaire\n\"a\" { \"b\" \"1\" [$WIN32] c 2 }").unwrap();
        let a = root.block("a").unwrap();
        assert_eq!(a.text("b"), Some("1"));
        assert_eq!(a.text("c"), Some("2"));
    }

    #[test]
    fn edits_keep_other_entries() {
        let mut root = parse(LIBRARIES).unwrap();
        root.path_mut(&["libraryfolders", "1"]).set_text("label", "Disque D");
        root.path_mut(&["libraryfolders", "2"]).set_text("path", "/nouveau");
        let again = parse(&serialize(&root)).unwrap();
        let folders = again.block("libraryfolders").unwrap();
        assert_eq!(folders.path(&["1"]).unwrap().text("label"), Some("Disque D"));
        assert_eq!(folders.path(&["1"]).unwrap().text("path"), Some("/mnt/windows-d/SteamLibrary"));
        assert_eq!(folders.path(&["2"]).unwrap().text("path"), Some("/nouveau"));
        assert_eq!(folders.entries.len(), 3);
    }

    #[test]
    fn invalid_files_are_refused() {
        assert_eq!(parse("\"a\" { \"b\" \"1\"").unwrap_err(), VdfError::UnclosedBlock);
        assert_eq!(parse("\"a\" }").unwrap_err(), VdfError::KeyWithoutValue("a".into()));
        assert_eq!(parse("}").unwrap_err(), VdfError::UnexpectedClose);
        assert_eq!(parse("{ }").unwrap_err(), VdfError::BlockWithoutKey);
        assert_eq!(parse("\"a").unwrap_err(), VdfError::UnclosedQuote);
    }

    #[test]
    fn too_many_nested_blocks_are_refused() {
        let nested = |blocks: usize| parse(&("a{".repeat(blocks) + &"}".repeat(blocks)));
        assert_eq!(serialize(&nested(MAX_DEPTH).unwrap()).matches('{').count(), MAX_DEPTH);
        assert_eq!(nested(MAX_DEPTH + 1).unwrap_err(), VdfError::TooDeep);
        assert_eq!(nested(200_000).unwrap_err(), VdfError::TooDeep);
    }

    #[test]
    fn byte_order_mark_is_ignored() {
        assert!(parse("\u{feff}\"a\" \"b\"").unwrap().text("a").is_some());
    }
}
