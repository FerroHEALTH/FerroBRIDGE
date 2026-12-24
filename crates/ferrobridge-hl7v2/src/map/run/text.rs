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
use crate::map::run::{Base, Pending, Run, Scope};
use crate::parse::{Field, Repetition};

/// The types whose repetitions are the lines of one text.
const LINED: [&str; 2] = ["TX", "FT"];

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
        let Some((instance, steps)) = self.target(scope, row, reference) else {
            return Ok(());
        };
        let Some(base) = self.instance(base, instance, &scope.at, reference) else {
            return Ok(());
        };
        let Some(slots) = self.slots(&base, steps, 0, &scope.at, reference) else {
            return Ok(());
        };
        let leaf = Base {
            resource: base.resource,
            slots,
        };
        let escape = self.parsed.message().delimiters().escape;
        let delimiters = self.parsed.message().delimiters();
        let separators = (delimiters.component, delimiters.subcomponent);
        let lines: Vec<String> = field
            .repetitions()
            .iter()
            .map(|line| {
                if !line.is_valued() {
                    String::new()
                } else if kind == FORMATTED {
                    formatted(line, separators.1, escape)
                } else {
                    whole(line, separators)
                }
            })
            .collect();
        let text = Value::String(lines.join("\n"));
        self.write(&leaf, Pending::Ready(text), &scope.at, reference, false);
        Ok(())
    }
}

/// Returns the text of `line` as the message has it. A text has no
/// components, so a separator in it is a character the sender did not escape.
fn whole(line: &Repetition, (component, subcomponent): (char, char)) -> String {
    let parts: Vec<String> = line
        .components()
        .iter()
        .map(|part| part.subcomponents().join(&subcomponent.to_string()))
        .collect();
    parts.join(&component.to_string())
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
    use super::commands;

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
