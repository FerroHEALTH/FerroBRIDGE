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

/// The extension of an `Observation` that holds the file of its result.
// NOTE: FHIR R4 has no `Observation.valueAttachment`, and https://hl7.org/fhir/R4/versions.html#extensions
// names the extension for an element of another release: `http://hl7.org/fhir/[version]/StructureDefinition/extension-[Path]`.
pub const FILE_OF_RESULT: &str =
    "http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value";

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
    /// ED.5 does not decode as ED.4 says, or a separator parts it.
    #[error("ED.5 does not decode in the encoding ED.4 names, or holds a separator")]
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
        // NOTE: HL7 v2.5.1 §2.7.1: a separator within a value is escaped, so one that is not
        // parts the data, and what stands before it is a piece of the file.
        let is_parted = value
            .component(5)
            .is_some_and(|data| data.subcomponents().len() > 1)
            || (value.components().iter().skip(5)).any(|component| {
                component
                    .subcomponents()
                    .iter()
                    .any(|part| !part.is_empty())
            });
        let data = part(5)
            .filter(|_| !is_parted)
            .ok_or(EncapsulatedError::Data)?;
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    use super::{Encapsulated, EncapsulatedError, MediaTypes, media_type, unhex};
    use crate::decode::Charset;
    use crate::parse::lex::lex;

    /// The file an OBX-5 of `value` holds.
    fn read(value: &str) -> Result<Encapsulated, EncapsulatedError> {
        let text = format!(
            "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925||ORU^R01|M1|P|2.5.1\rOBX|1|ED|1^Report^L||{value}\r"
        );
        let lexed = lex(&text, Charset::Ascii).expect("the message lexes");
        let segment = lexed.message.segments().last().expect("an OBX");
        let field = segment.field(5).expect("an OBX-5");
        let first = field.repetitions().first().expect("a value");
        Encapsulated::read(first, &MediaTypes::default())
    }

    #[test]
    fn a_text_that_a_bare_separator_parts_is_no_whole_file() {
        for data in [
            "<p>Potassium&nbsp;5.4 mmol/L</p>",
            "10^9 cells",
            "Potassium 5.4&",
        ] {
            assert_eq!(
                Err(EncapsulatedError::Data),
                read(&format!("^text^html^A^{data}")),
                "{data}"
            );
        }
    }

    #[test]
    fn a_text_with_escaped_separators_is_whole() {
        let file = read(r"^text^html^A^<p>Potassium\T\nbsp;5.4, 10\S\9</p>").expect("a file");
        assert_eq!(
            STANDARD.encode("<p>Potassium&nbsp;5.4, 10^9</p>"),
            file.base64()
        );
    }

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
}
