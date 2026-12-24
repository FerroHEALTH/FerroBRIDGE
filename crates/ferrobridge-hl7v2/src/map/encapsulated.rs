// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The data an `ED` carries in the message itself, and the plain text of a
//! formatted one.
//!
//! HL7 v2.5.1 §2.A.24 gives `ED` the type of its data (ED.2), its subtype
//! (ED.3), its encoding (ED.4, table 0299) and the data (ED.5). The media type is
//! what the message writes as `type/subtype`: no table here turns another name
//! into one, so `PDF` alone is refused unless the site names its type ([`MediaTypes`]).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use std::collections::BTreeMap;

use crate::parse::Repetition;

/// The media types a site gives the names its sender writes in ED.2 and ED.3.
///
/// Many senders write a code of HL7 tables 0191 and 0291, such as `AP^PDF`, which is
/// no media type. Which one it means is the site's to say, by the two components as
/// the sender writes them, joined by `^`. No specification governs this: our own
/// design.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaTypes(BTreeMap<String, String>);

impl MediaTypes {
    /// Creates the media types of `named`, each by the name a sender writes.
    ///
    /// # Errors
    ///
    /// Returns the first name whose value is no media type written `type/subtype`.
    pub fn new(named: BTreeMap<String, String>) -> Result<Self, String> {
        match named
            .iter()
            .find(|(_, value)| media_type(None, Some(value)).as_ref() != Some(value))
        {
            Some((name, _)) => Err(name.clone()),
            None => Ok(Self(named)),
        }
    }

    /// Returns the media type the site gives ED.2 `kind` and ED.3 `subtype`.
    fn of(&self, kind: Option<&str>, subtype: Option<&str>) -> Option<String> {
        let name = format!(
            "{}^{}",
            kind.unwrap_or_default(),
            subtype.unwrap_or_default()
        );
        self.0.get(&name).cloned()
    }
}

/// The top-level media types IANA registers (RFC 6838 §4.2), which ED.2 has to
/// name for ED.2 and ED.3 to spell a media type.
const TOP_LEVEL: [&str; 9] = [
    "application",
    "audio",
    "font",
    "image",
    "message",
    "model",
    "multipart",
    "text",
    "video",
];

/// Why the data of an `ED` cannot be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EncapsulatedError {
    /// ED.2 and ED.3 spell no media type.
    #[error("ED.2 and ED.3 name no media type as type/subtype")]
    MediaType,
    /// ED.4 is no encoding of table 0299.
    #[error("ED.4 names no encoding of HL7 table 0299")]
    Encoding,
    /// ED.5 does not decode as ED.4 says.
    #[error("ED.5 does not decode in the encoding ED.4 names")]
    Data,
}

/// The data of one `ED`.
#[derive(Clone, PartialEq, Eq)]
pub struct Encapsulated {
    media_type: String,
    base64: String,
}

impl core::fmt::Debug for Encapsulated {
    /// Renders the media type and the length alone, never the document.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Encapsulated")
            .field("media_type", &self.media_type)
            .field("base64_length", &self.base64.len())
            .finish_non_exhaustive()
    }
}

impl Encapsulated {
    /// Reads the data of an `ED` value.
    ///
    /// The bytes are the ones the sender encoded. `A` is no encoding: the data are
    /// the text as it stands once its escape sequences are read.
    /// `types` holds what the site says of a name that is no media type.
    ///
    /// # Errors
    ///
    /// Returns an [`EncapsulatedError`] naming the component that cannot be read.
    pub fn read(value: &Repetition, types: &MediaTypes) -> Result<Self, EncapsulatedError> {
        let part = |position: usize| {
            value
                .component(position)
                .and_then(|component| component.subcomponent(1))
        };
        let media_type = media_type(part(2), part(3))
            .or_else(|| types.of(part(2), part(3)))
            .ok_or(EncapsulatedError::MediaType)?;
        let data = part(5).ok_or(EncapsulatedError::Data)?;
        let bytes = match part(4) {
            Some(name) if name.eq_ignore_ascii_case("Base64") => {
                let packed: String = data.split_whitespace().collect();
                STANDARD
                    .decode(packed)
                    .map_err(|_refused| EncapsulatedError::Data)?
            }
            Some(name) if name.eq_ignore_ascii_case("Hex") => {
                unhex(data).ok_or(EncapsulatedError::Data)?
            }
            Some("A") => data.as_bytes().to_vec(),
            _ => return Err(EncapsulatedError::Encoding),
        };
        Ok(Self {
            media_type,
            base64: STANDARD.encode(bytes),
        })
    }

    /// Returns a plain text as the data of a document.
    #[must_use]
    pub fn text(text: &str) -> Self {
        Self {
            media_type: String::from("text/plain"),
            base64: STANDARD.encode(text),
        }
    }

    /// Returns the media type, as the message writes it.
    #[must_use]
    pub fn media_type(&self) -> &str {
        &self.media_type
    }

    /// Returns the data as FHIR R4 `base64Binary` writes them.
    #[must_use]
    pub fn base64(&self) -> &str {
        &self.base64
    }
}

/// The media type ED.2 and ED.3 spell: ED.3 alone when it is a whole one, or the
/// two joined when ED.2 is a top-level type.
fn media_type(kind: Option<&str>, subtype: Option<&str>) -> Option<String> {
    let subtype = subtype?;
    let (kind, subtype) = subtype
        .split_once('/')
        .or_else(|| kind.map(|kind| (kind, subtype)))?;
    let kind = kind.to_ascii_lowercase();
    // NOTE: RFC 6838 §4.2, `restricted-name-chars`.
    let named = !subtype.is_empty()
        && subtype
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&byte));
    (named && TOP_LEVEL.contains(&kind.as_str()))
        .then(|| format!("{kind}/{}", subtype.to_ascii_lowercase()))
}

/// The bytes a run of hexadecimal digits spells.
fn unhex(data: &str) -> Option<Vec<u8>> {
    let digits: Vec<u32> = data
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .map(|character| character.to_digit(16))
        .collect::<Option<_>>()?;
    digits
        .chunks(2)
        .map(|pair| match *pair {
            [high, low] => u8::try_from(high * 16 + low).ok(),
            _ => None,
        })
        .collect()
}

/// Returns the plain text of `text`, whose formatting commands stand between
/// `escape` characters.
///
/// HL7 v2.5.1 §2.7.6: `.br` begins a new line, `.sp` ends the line and skips
/// lines, `.sk` skips spaces and `.ce` ends the line and centres the next. The
/// commands that only say how a line looks have no form in a plain text.
#[must_use]
pub fn plain(text: &str, escape: char) -> String {
    let mut out = String::with_capacity(text.len());
    let mut parts = text.split(escape);
    out.push_str(parts.next().unwrap_or_default());
    while let Some(command) = parts.next() {
        let count = |name: &str| {
            let given = command.strip_prefix(name)?.trim();
            if given.is_empty() {
                return Some(1);
            }
            given.trim_start_matches('+').parse::<u16>().ok()
        };
        if command == ".br" || command == ".ce" {
            out.push('\n');
        } else if let Some(lines) = count(".sp") {
            out.extend(core::iter::repeat_n('\n', usize::from(lines).max(1)));
        } else if let Some(spaces) = count(".sk") {
            out.extend(core::iter::repeat_n(' ', usize::from(spaces)));
        } else if !formats(command) {
            // The character stands for itself: no command opens here.
            out.push(escape);
            out.push_str(command);
            continue;
        }
        out.push_str(parts.next().unwrap_or_default());
    }
    out
}

/// Whether `command` only says how a line looks.
fn formats(command: &str) -> bool {
    matches!(command, "H" | "N" | ".fi" | ".nf")
        || command.starts_with(".in")
        || command.starts_with(".ti")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{MediaTypes, media_type, plain, unhex};

    #[test]
    fn a_site_names_the_type_of_what_its_sender_writes() {
        let named = |name: &str, value: &str| {
            MediaTypes::new(BTreeMap::from([(name.to_owned(), value.to_owned())]))
        };
        let types = named("AP^PDF", "application/pdf").expect("a media type");
        assert_eq!(
            types.of(Some("AP"), Some("PDF")).as_deref(),
            Some("application/pdf")
        );
        assert_eq!(types.of(None, Some("PDF")), None);
        assert_eq!(named("AP^PDF", "PDF"), Err("AP^PDF".to_owned()));
    }

    #[test]
    fn a_media_type_is_what_the_message_writes() {
        assert_eq!(
            media_type(Some("application"), Some("pdf")).as_deref(),
            Some("application/pdf")
        );
        assert_eq!(
            media_type(Some("AP"), Some("application/pdf")).as_deref(),
            Some("application/pdf")
        );
        assert_eq!(
            media_type(Some("TEXT"), Some("XML")).as_deref(),
            Some("text/xml")
        );
        assert_eq!(media_type(Some("AP"), Some("PDF")), None);
        assert_eq!(media_type(None, Some("PDF")), None);
        assert_eq!(media_type(Some("application"), None), None);
        assert_eq!(media_type(Some("application"), Some("pdf\nX")), None);
    }

    #[test]
    fn hexadecimal_data_are_whole_bytes() {
        assert_eq!(unhex("25504446").as_deref(), Some(&b"%PDF"[..]));
        assert_eq!(unhex("2550 4446").as_deref(), Some(&b"%PDF"[..]));
        assert_eq!(unhex("255"), None);
        assert_eq!(unhex("25GG"), None);
    }

    #[test]
    fn a_formatted_text_keeps_its_lines_and_loses_its_looks() {
        // HL7 v2.5.1 §2.7.6.
        assert_eq!(
            plain("Seen today.\\.br\\No fever.", '\\'),
            "Seen today.\nNo fever."
        );
        assert_eq!(plain("One\\.sp2\\Two", '\\'), "One\n\nTwo");
        assert_eq!(plain("\\H\\Bold\\N\\ text", '\\'), "Bold text");
        assert_eq!(plain("a\\.sk3\\b", '\\'), "a   b");
        assert_eq!(plain("C:\\files", '\\'), "C:\\files");
    }
}
