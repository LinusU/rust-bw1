//! Dialogue text from `Scripts/InfoScript2.txt`.
//!
//! The file is UTF-16 and lists one `ADD_TEXT(flags, narrator, "NAME",
//! "text")` entry per string. Scripts refer to an entry by its position.

use std::{io, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEntry {
    pub name: String,
    pub narrator: String,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct TextTable {
    entries: Vec<TextEntry>,
}

impl TextTable {
    pub fn read(install: &Path) -> io::Result<Self> {
        let bytes = std::fs::read(install.join("Scripts/InfoScript2.txt"))?;
        Ok(Self::parse(&decode_utf16(&bytes)))
    }

    pub fn parse(source: &str) -> Self {
        let mut entries = Vec::new();
        let mut rest = source;
        while let Some(start) = rest.find("ADD_TEXT(") {
            rest = &rest[start + "ADD_TEXT(".len()..];
            let mut fields = Vec::new();
            let mut chars = rest.char_indices();
            let mut current = String::new();
            let mut quoted = false;
            let mut end = rest.len();
            while let Some((at, ch)) = chars.next() {
                match ch {
                    '"' => quoted = !quoted,
                    ',' if !quoted => fields.push(std::mem::take(&mut current)),
                    ')' if !quoted => {
                        fields.push(std::mem::take(&mut current));
                        end = at + 1;
                        break;
                    }
                    '\r' => {}
                    '\n' if quoted => current.push(' '),
                    _ => current.push(ch),
                }
            }
            rest = &rest[end..];
            if let [_, narrator, name, text] = fields.as_slice() {
                entries.push(TextEntry {
                    name: name.trim().to_owned(),
                    narrator: narrator
                        .trim()
                        .trim_start_matches("HELP_TEXT_NARRATOR_")
                        .to_owned(),
                    text: text.trim().to_owned(),
                });
            }
        }
        Self { entries }
    }

    pub fn get(&self, id: i32) -> Option<&TextEntry> {
        self.entries.get(usize::try_from(id).ok()?)
    }

    /// The position of the entry with this name.
    pub fn find(&self, name: &str) -> Option<i32> {
        let at = self.entries.iter().position(|entry| entry.name == name)?;
        i32::try_from(at).ok()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

pub fn decode_utf16(bytes: &[u8]) -> String {
    let units = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    char::decode_utf16(units)
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .filter(|&ch| ch != '\u{feff}')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_entries_in_order() {
        let table = TextTable::parse(
            "NUM_ENTRIES( HELP_TEXT_LAST )\r\n\
             ADD_TEXT( 0, HELP_TEXT_NARRATOR_NONE, \"HELP_TEXT_NONE\", \"Invalid, text.\")\r\n\
             ADD_TEXT( 1, HELP_TEXT_NARRATOR_GOOD_SPIRIT, \"HELP_TEXT_HELLO\", \"Two\r\nlines\")\r\n",
        );
        assert_eq!(table.len(), 2);
        assert_eq!(table.get(0).unwrap().text, "Invalid, text.");
        let hello = table.get(1).unwrap();
        assert_eq!(hello.narrator, "GOOD_SPIRIT");
        assert_eq!(hello.text, "Two lines");
    }
}
