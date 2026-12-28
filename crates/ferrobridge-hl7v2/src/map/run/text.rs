// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The text of a result (OBX-5 of type `ST`, `TX` or `FT`), whole and with
//! its lines.
//!
//! HL7 v2 writes the lines of one text in three ways, and each becomes a line
//! break, which an R4 `string` may hold
//! (<https://hl7.org/fhir/R4/datatypes.html#string>):
//!
//! - a repetition of a `TX`, whose delimiter is regarded as a "hard carriage
//!   return" (HL7 v2.5.1 §2.A, `TX`);
//! - the formatting commands of an `FT`, such as `\.br\` (v2.4 §2.10.6);
//! - the component separator of an `FT`, "that marks each line" (the same).
//!
//! The commands that set an indent, a wrap or a highlight carry no text and
//! are left out. No specification says how a receiver without a layout reads
//! them: our own design.

use fhir_types::codec::Value;

use crate::map::MapError;
use crate::map::RowRef;
use crate::map::maps::Row;
use crate::map::run::datum::Datum;
use crate::map::run::{Base, Pending, Run, Scope};
use crate::parse::{Component, Delimiters, Field, Repetition, Segment};

/// The types whose repetitions are the lines of one text.
const LINED: [&str; 2] = ["TX", "FT"];

/// The position of the unit of a result, OBX-6.
const UNITS: usize = 6;

/// The type that carries formatting commands.
const FORMATTED: &str = "FT";

/// Whether `field`, an OBX-5 of the type `kind`, is one text: a `TX` or an
/// `FT`, or an `ST` that does not repeat.
pub(super) fn is_text(kind: &str, field: &Field) -> bool {
    LINED.contains(&kind) || (kind == "ST" && field.repetitions().len() == 1)
}

/// Whether the repetitions of an OBX-5 of the type `kind` are lines.
pub(super) fn is_lined(kind: &str) -> bool {
    LINED.contains(&kind)
}

impl<'a> Run<'a> {
    /// Writes `field`, the text of a result, through `row` as one value that
    /// stands for each of its repetitions.
    ///
    /// # Errors
    ///
    /// Returns what the row's condition returns.
    pub(super) fn text(
        &mut self,
        scope: &Scope<'a>,
        row: &Row,
        reference: &RowRef,
        (kind, field): (&str, &Field),
        base: &Base,
    ) -> Result<(), MapError> {
        if !self.gate(scope, row, reference)? {
            return Ok(());
        }
        let Some(leaf) = self
            .target(scope, row, reference)
            .and_then(|target| self.leaf(base, target, &scope.at, reference))
        else {
            return Ok(());
        };
        let delimiters = self.parsed.message().delimiters();
        let lines: Vec<String> = field
            .repetitions()
            .iter()
            .map(|line| {
                if line.is_valued() {
                    line_of(kind, line, delimiters)
                } else {
                    String::new()
                }
            })
            .collect();
        // NOTE: R4 `Observation.valueString` has no unit beside it, so the unit stands with the text.
        let mut text = lines.join("\n");
        if let Some(segment) = scope.segment() {
            text = with_unit(text, segment, delimiters);
        }
        let text = Pending::Ready(Value::String(text));
        self.write(&leaf, text, &scope.at, reference, false);
        Ok(())
    }
}

/// Returns `text`, a value of the result `segment`, with the unit the sender
/// wrote (OBX-6) behind it, since a number without its unit is another finding.
/// A text that ends in the unit stays as it is.
pub(super) fn with_unit(text: String, segment: &Segment, delimiters: &Delimiters) -> String {
    let unit = segment
        .field(UNITS)
        .and_then(|field| name_of(field.repetitions().first()?, delimiters));
    match unit {
        Some(unit) if !ends_in(&text, &unit) => format!("{} {unit}", text.trim_end()),
        _ => text,
    }
}

/// Returns the name of `unit`, an OBX-6: its text (`CE.2`), since a site's own
/// code says nothing to a reader, or its code when it has no text.
fn name_of(unit: &Repetition, delimiters: &Delimiters) -> Option<String> {
    [2, 1]
        .iter()
        .filter_map(|position| unit.component(*position))
        .find(|part| part.is_valued())
        .map(|part| joined(part, delimiters))
}

/// Whether `text` ends in `unit` as a word of its own: after a space, or right
/// after a number, as in `4.85mmol/L`.
///
/// `1.07` does not end in the unit `07`, and `Neg` not in `g`.
fn ends_in(text: &str, unit: &str) -> bool {
    let Some(before) = text.trim_end().strip_suffix(unit) else {
        return false;
    };
    before.ends_with(char::is_whitespace)
        || (before.ends_with(|one: char| one.is_ascii_digit())
            && !unit.starts_with(|one: char| one.is_ascii_digit()))
}

/// Returns the text of `line`, of the type `kind`.
pub(in crate::map) fn line_of(kind: &str, line: &Repetition, delimiters: &Delimiters) -> String {
    if kind == FORMATTED {
        formatted(line, delimiters.subcomponent, delimiters.escape)
    } else {
        whole(line, delimiters)
    }
}

/// Returns the text of `line` as the message has it. A text has no
/// components, so a separator in it is a character the sender did not escape.
fn whole(line: &Repetition, delimiters: &Delimiters) -> String {
    let parts: Vec<String> = line
        .components()
        .iter()
        .map(|part| joined(part, delimiters))
        .collect();
    parts.join(&delimiters.component.to_string())
}

/// Returns the text of `part` as the message has it.
fn joined(part: &Component, delimiters: &Delimiters) -> String {
    part.subcomponents()
        .join(&delimiters.subcomponent.to_string())
}

/// Whether a row copies a text of the type `kind` into a `target` that holds
/// one.
pub(super) fn is_copied((kind, target): (&str, &str)) -> bool {
    (kind == "ST" || LINED.contains(&kind)) && matches!(target, "string" | "markdown")
}

/// Returns the whole text of `datum`, of the type `kind`, when a row writes it
/// into a `target` that holds a text; `None` for any other type and target.
///
/// A text has no parts, so a separator in it is a character the sender did not
/// escape, and a text of which a part is dropped says something else
/// (`No growth & see note`).
pub(super) fn whole_of(
    (kind, target): (&str, &str),
    datum: Datum<'_>,
    delimiters: &Delimiters,
) -> Option<String> {
    if !is_copied((kind, target)) || !datum.valued() {
        return None;
    }
    match datum {
        Datum::Repetition(line) => Some(line_of(kind, line, delimiters)),
        Datum::Component(part) => Some(joined(part, delimiters)),
        Datum::Segment | Datum::Text(_) | Datum::Absent => None,
    }
}

/// Whether `held` has every word of `line`, a repetition of an OBX-5 of the
/// type `kind`; true for a type that is no text.
///
/// The check asks what the Bundle holds and never how it got there, so it
/// also holds for a text a later change cuts.
pub(super) fn holds_all(kind: &str, line: &Repetition, escape: char, held: &str) -> bool {
    let is_text = kind == "ST" || LINED.contains(&kind);
    !is_text || has_all(&words_of(kind, Datum::Repetition(line), escape), held)
}

/// Returns the words of `datum`, a text of the type `kind`, in their order,
/// each part of it read on its own.
pub(super) fn words_of(kind: &str, datum: Datum<'_>, escape: char) -> Vec<String> {
    let parts: Vec<&str> = match datum {
        Datum::Repetition(line) => line
            .components()
            .iter()
            .flat_map(Component::subcomponents)
            .map(String::as_str)
            .collect(),
        Datum::Component(part) => part.subcomponents().iter().map(String::as_str).collect(),
        Datum::Text(text) => vec![text],
        Datum::Segment | Datum::Absent => Vec::new(),
    };
    parts
        .into_iter()
        .flat_map(|part| {
            let read = match kind {
                FORMATTED => commands(part, escape),
                _ => String::from(part),
            };
            let words: Vec<String> = read.split_whitespace().map(String::from).collect();
            words
        })
        .collect()
}

/// Whether `held` has all of `words`, in their order.
pub(super) fn has_all(words: &[String], held: &str) -> bool {
    let mut rest = held;
    words.iter().all(|word| {
        rest.split_once(word.as_str()).is_some_and(|(_, after)| {
            rest = after;
            true
        })
    })
}

/// Returns the text of the formatted `line`, its commands and its component
/// separators as line breaks.
fn formatted(line: &Repetition, subcomponent: char, escape: char) -> String {
    let mut out = String::new();
    for (index, part) in line.components().iter().enumerate() {
        let part = part.subcomponents().join(&subcomponent.to_string());
        // `^\.sp\` is equivalent to `\.br\` (v2.4 §2.10.6), one break and not two.
        let breaks = [".sp", ".br", ".ce"]
            .iter()
            .any(|command| part.starts_with(&format!("{escape}{command}")));
        if index > 0 && !breaks {
            out.push('\n');
        }
        out.push_str(&commands(&part, escape));
    }
    out
}

/// Returns `text` with each formatting command between two `escape`
/// characters replaced by what it says of the text.
fn commands(text: &str, escape: char) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(escape) {
        out.push_str(before);
        let read = after
            .split_once(escape)
            .and_then(|(command, tail)| Some((command_text(command)?, tail)));
        if let Some((said, tail)) = read {
            out.push_str(&said);
            rest = tail;
        } else {
            out.push(escape);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Returns the text the formatting command `command` stands for, `None` for
/// what is no command of HL7 v2.4 §2.10.
fn command_text(command: &str) -> Option<String> {
    if matches!(command, "H" | "N" | ".fi" | ".nf") {
        return Some(String::new());
    }
    if matches!(command, ".br" | ".ce") {
        return Some(String::from("\n"));
    }
    let (name, number) = command.split_at_checked(3)?;
    let number = number.trim();
    let count = || number.parse::<usize>().ok().filter(|count| *count <= 100);
    match name {
        ".sp" if number.is_empty() => Some(String::from("\n")),
        ".sp" => Some("\n".repeat(count()?)),
        ".sk" => Some(" ".repeat(count()?)),
        ".in" | ".ti" => number.parse::<i32>().ok().map(|_| String::new()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{commands, holds_all};
    use crate::decode::Charset;
    use crate::parse::lex::lex;

    // NOTE: a text cut at a separator the sender did not escape reads as another finding.
    #[test]
    fn a_text_that_lost_a_word_is_not_whole() {
        let message = "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925||ORU^R01|M1|P|2.5.1\r\
                       OBX|1|TX|1^First^L||No growth^see the note\r";
        let lexed = lex(message, Charset::Ascii).expect("the message lexes");
        let line = lexed
            .message
            .segments()
            .get(1)
            .and_then(|obx| obx.field(5)?.repetitions().first())
            .expect("the text");
        for (held, whole) in [
            ("No growth^see the note", true),
            ("No growth\nsee the note", true),
            ("No growth", false),
            ("see the note", false),
            ("", false),
        ] {
            assert_eq!(holds_all("TX", line, '\\', held), whole, "{held:?}");
        }
        assert!(holds_all("NM", line, '\\', ""), "a number is no text");
    }

    #[test]
    fn a_formatted_text_keeps_its_lines_and_loses_its_looks() {
        // HL7 v2.5.1 §2.7.6.
        assert_eq!(
            commands("Seen today.\\.br\\No fever.", '\\'),
            "Seen today.\nNo fever."
        );
        assert_eq!(commands("One\\.sp2\\Two", '\\'), "One\n\nTwo");
        assert_eq!(commands("\\H\\Bold\\N\\ text", '\\'), "Bold text");
        assert_eq!(commands("a\\.sk3\\b", '\\'), "a   b");
        assert_eq!(commands("C:\\files", '\\'), "C:\\files");
    }

    #[test]
    fn a_command_is_what_it_says_of_the_text() {
        for (written, read) in [
            (r"one\.br\two", "one\ntwo"),
            (r"one\.sp\two", "one\ntwo"),
            (r"one\.sp2\two", "one\n\ntwo"),
            (r"one\.sk3\two", "one   two"),
            (r"\.in+4\\.ti-4\one", "one"),
            (r"\H\one\N\ two", "one two"),
            (r"one\.xx\two", r"one\.xx\two"),
            (r"C:\data", r"C:\data"),
        ] {
            assert_eq!(commands(written, '\\'), read, "{written}");
        }
    }
}
