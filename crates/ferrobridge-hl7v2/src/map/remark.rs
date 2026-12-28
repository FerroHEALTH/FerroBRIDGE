// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The lines of a remark (NTE-3).

use crate::map::run::text::line_of;
use crate::parse::{Delimiters, Field};

/// The type of NTE-3.
const FORMATTED: &str = "FT";

/// Returns the lines of `field`, a comment (NTE-3), one for each repetition.
///
/// The formatting commands of a line are its line breaks. A repetition that holds
/// nothing, or the explicit null, is an empty line.
// NOTE: HL7 v2.5.1 §2.15.10.3: NTE-3 is an `FT` that repeats, and an `FT` without commands is a
// `TX`, whose repetitions are lines (§2.A, `TX`).
#[must_use]
pub fn lines(field: &Field, delimiters: &Delimiters) -> Vec<String> {
    field
        .repetitions()
        .iter()
        .map(|line| {
            if line.is_valued() {
                line_of(FORMATTED, line, delimiters)
            } else {
                String::new()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::lines;
    use crate::decode::Charset;
    use crate::parse::lex::lex;

    #[test]
    fn a_comment_keeps_its_lines_and_its_empty_ones() {
        for (sent, read) in [
            ("One & two", vec!["One & two"]),
            ("One~~\\H\\Two\\N\\", vec!["One", "", "Two"]),
            ("One\\.br\\Two~\"\"", vec!["One\nTwo", ""]),
        ] {
            let text = format!("MSH|^~\\&|LAB|NORTHLAB\rNTE|1|L|{sent}\r");
            let message = lex(&text, Charset::Ascii)
                .expect("the message lexes")
                .message;
            let comment = message.segments().get(1).and_then(|note| note.field(3));
            let comment = comment.expect("a comment");
            assert_eq!(read, lines(comment, message.delimiters()), "{sent}");
        }
    }
}
