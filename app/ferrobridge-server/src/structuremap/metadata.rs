// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The metadata header that opens a map: `/// name{.property}* = value`
//! lines naming the `StructureMap` elements (FHIR R5 §7.8.0.3).
//!
//! A value is a FHIRPath literal, empty for a complex element, or markdown
//! between `"""` marks that may span lines. The header SHALL give `url` and
//! `name`; the other elements are read for their form and not kept.

use super::parse::ParseError;

/// The header of one map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Header {
    /// The `url` element.
    pub(super) url: String,
    /// The `name` element.
    pub(super) name: String,
    /// The byte offset where the map's body starts.
    pub(super) end: usize,
}

/// Fails at `at`.
const fn fail<T>(at: usize, expected: &'static str) -> Result<T, ParseError> {
    Err(ParseError { at, expected })
}

/// Reads the metadata header at the start of `text`, past any whitespace
/// and comments around its lines.
///
/// # Errors
/// Returns [`ParseError`] when a line leaves the metadata syntax, an
/// element repeats that may not, or `url` or `name` is missing.
pub(super) fn header(text: &str) -> Result<Header, ParseError> {
    let mut at = 0;
    let mut url = None;
    let mut name = None;
    loop {
        let rest = text.get(at..).unwrap_or_default();
        let trimmed = rest.trim_start();
        at += rest.len() - trimmed.len();
        if let Some(line) = trimmed.strip_prefix("///") {
            at += 3;
            let (key, value, used) = element(line, at)?;
            at += used;
            match key {
                "url" => set(&mut url, value, at, "one `url` string")?,
                "name" => set(&mut name, value, at, "one `name` string")?,
                _ => {}
            }
        } else if let Some(after) = trimmed.strip_prefix("//") {
            at += 2 + after.find('\n').map_or(after.len(), |end| end + 1);
        } else if let Some(after) = trimmed.strip_prefix("/*") {
            at += 2 + after.find("*/").map_or(after.len(), |end| end + 2);
        } else {
            break;
        }
    }
    match (url, name) {
        (Some(url), Some(name)) => Ok(Header { url, name, end: at }),
        _ => fail(at, "`/// url = '...'` and `/// name = '...'`"),
    }
}

/// A metadata value.
enum Value {
    /// A FHIRPath string literal, unescaped.
    Text(String),
    /// Any other literal, a complex element's empty value or markdown.
    Other,
}

/// Keeps `value` as the one string of a single-valued element.
fn set(
    slot: &mut Option<String>,
    value: Value,
    at: usize,
    expected: &'static str,
) -> Result<(), ParseError> {
    match (slot.as_ref(), value) {
        (None, Value::Text(text)) => {
            *slot = Some(text);
            Ok(())
        }
        _ => fail(at, expected),
    }
}

/// Reads one element after its `///`: its name, its value and the bytes the
/// element used, up to and including its line end.
fn element(line: &str, at: usize) -> Result<(&str, Value, usize), ParseError> {
    let first_line = line
        .get(..line.find('\n').unwrap_or(line.len()))
        .unwrap_or_default();
    let Some(equals) = first_line.find('=') else {
        return fail(at, "`=` after the metadata name");
    };
    let key = line.get(..equals).unwrap_or_default().trim();
    let named = !key.is_empty()
        && key.split('.').all(|part| {
            part.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && part.chars().all(|c| c.is_ascii_alphanumeric())
        });
    if !named {
        return fail(at, "a metadata name, `name{.property}*`");
    }
    let after = line.get(equals + 1..).unwrap_or_default();
    let value_text = after.trim_start_matches([' ', '\t']);
    let value_at = equals + 1 + (after.len() - value_text.len());
    if let Some(markdown) = value_text.strip_prefix("\"\"\"") {
        let Some(close) = markdown.find("\"\"\"") else {
            return fail(at + value_at, "the closing `\"\"\"` of the markdown");
        };
        let tail = markdown.get(close + 3..).unwrap_or_default();
        let line_end = tail.find('\n').map_or(tail.len(), |end| end + 1);
        if !tail.get(..line_end).unwrap_or_default().trim().is_empty() {
            return fail(at + value_at + 6 + close, "the end of the line");
        }
        return Ok((key, Value::Other, value_at + 6 + close + line_end));
    }
    let line_end = value_text
        .find('\n')
        .map_or(value_text.len(), |end| end + 1);
    let literal = value_text.get(..line_end).unwrap_or_default().trim();
    let used = value_at + line_end;
    if literal.starts_with('\'') {
        return match string(literal) {
            Some(text) => Ok((key, Value::Text(text), used)),
            None => fail(at + value_at, "a FHIRPath string literal"),
        };
    }
    if literal.contains(char::is_whitespace) {
        return fail(at + value_at, "one FHIRPath literal");
    }
    Ok((key, Value::Other, used))
}

/// Unescapes a whole FHIRPath string literal (FHIRPath N1 §2.1.13 and
/// §6.5.4), `None` when `literal` is not exactly one.
fn string(literal: &str) -> Option<String> {
    let inner = literal.strip_prefix('\'')?.strip_suffix('\'')?;
    let mut text = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => return None,
            '\\' => text.push(match chars.next()? {
                '\'' => '\'',
                '"' => '"',
                '`' => '`',
                '\\' => '\\',
                '/' => '/',
                'f' => '\u{c}',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if hex.len() != 4 {
                        return None;
                    }
                    char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
                }
                _ => return None,
            }),
            other => text.push(other),
        }
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_gives_url_and_name_and_reads_past_the_other_elements() {
        let text = "/// url = 'http://example.org/StructureMap/a'\n\
                    /// name = 'A'\n\
                    // a comment\n\
                    /// status = 'active'\n\
                    /// experimental = true\n\
                    /// jurisdiction =\n\
                    /// jurisdiction.coding.code = 'AQ'\n\
                    /// description = \"\"\"\nmarkdown\n\"\"\"\n\
                    uses \"x\" as source";
        let header = header(text).expect("the header should parse");
        assert_eq!("http://example.org/StructureMap/a", header.url);
        assert_eq!("A", header.name);
        assert_eq!(Some("uses \"x\" as source"), text.get(header.end..));
    }

    #[test]
    fn a_header_without_url_or_name_is_refused() {
        assert!(header("/// name = 'A'\ngroup").is_err());
        assert!(header("/// url = 'u'\ngroup").is_err());
        assert!(header("map \"u\" = A\ngroup").is_err());
    }

    #[test]
    fn a_repeated_url_or_a_url_that_is_no_string_is_refused() {
        assert!(header("/// url = 'u'\n/// url = 'v'\n/// name = 'A'").is_err());
        assert!(header("/// url = true\n/// name = 'A'").is_err());
    }

    #[test]
    fn a_malformed_line_is_refused() {
        assert!(header("/// url 'u'\n/// name = 'A'").is_err());
        assert!(header("/// 1url = 'u'\n/// name = 'A'").is_err());
        assert!(header("/// url = 'u' 'v'\n/// name = 'A'").is_err());
        assert!(header("/// description = \"\"\"open\n/// url = 'u'").is_err());
    }

    #[test]
    fn a_string_value_is_unescaped() {
        let header = header("/// url = 'a\\'b\\u0041'\n/// name = 'N'").expect("parses");
        assert_eq!("a'bA", header.url);
    }
}
