// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The texts a sender writes with one OBX for each line.
//!
//! HL7 v2.5.1 §7.4.2.4 tells results of one test apart by their sub-ID (OBX-4), such as
//! the three impressions of one chest image, so another sub-ID begins another text. It has
//! no rule for OBX segments that share both. Here they are the lines of one text when they
//! follow one another, are `TX` or `FT`, and differ in nothing but their number (OBX-1) and
//! their words (OBX-5). Any doubt keeps them apart, and [`Lines::apart`] names them, as it
//! does lines that each have a sub-ID of their own, which can be a sender's line numbers.
//! No specification governs this: our own design.

use std::collections::BTreeMap;

use crate::parse::{Field, Message, Segment};

/// The fields in which two lines of one text differ: their number and their words.
const OWN: [usize; 2] = [1, 5];

/// The fields only a measured value has: its unit, its range and its flags.
const MEASURED: [usize; 3] = [6, 7, 8];

/// The statuses (OBX-11) of a result that holds its value. Any other says that a result
/// is to come, is absent or is taken back.
const HELD: [&str; 6] = ["A", "C", "F", "P", "R", "S"];

/// A value that says to delete what stands (HL7 v2.5.1 §2.5.3).
const NULL: &str = "\"\"";

/// Which OBX segments of a message are lines of one text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lines {
    texts: Vec<Vec<usize>>,
    apart: Vec<usize>,
}

/// What an OBX that can be a line follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    /// A line with its test (OBX-3) and its sub-ID (OBX-4).
    Line,
    /// A line with its test and another sub-ID.
    OtherSubId,
    /// A text with its test and its sub-ID that says to delete its value.
    Deleted,
    /// Anything else.
    Other,
}

impl After {
    /// Returns what `line` follows, where `before` is the OBX before it in its group.
    fn of(before: Option<&Segment>, line: &Segment) -> Self {
        let Some(before) = before.filter(|before| written(before, 3) == written(line, 3)) else {
            return Self::Other;
        };
        let has_its_sub_id = written(before, 4) == written(line, 4);
        if is_line(before) {
            return if has_its_sub_id {
                Self::Line
            } else {
                Self::OtherSubId
            };
        }
        if has_its_sub_id && is_text(before) && written(before, 5) == NULL {
            Self::Deleted
        } else {
            Self::Other
        }
    }
}

/// OBX segments of one test and one sub-ID that follow one another, each a line.
struct Run<'m> {
    after: After,
    lines: Vec<Line<'m>>,
}

/// One OBX that can be a line, with its place among the OBX segments, from one.
struct Line<'m> {
    sequence: usize,
    segment: &'m Segment,
    is_noted: bool,
}

impl Lines {
    /// Reads the lines of `message`. A document (TXA) has none: its parts are no results.
    #[must_use]
    pub fn of(message: &Message) -> Self {
        let mut found = Self::default();
        let segments = message.segments();
        if segments.iter().any(|segment| segment.id() == "TXA") {
            return found;
        }
        let mut runs: Vec<Run<'_>> = Vec::new();
        let mut last: Option<&Segment> = None;
        let mut sequence = 0_usize;
        for segment in segments {
            match segment.id() {
                "NTE" => {
                    let line = runs.last_mut().and_then(|run| run.lines.last_mut());
                    if let Some(line) = line.filter(|_| last.is_some_and(is_line)) {
                        line.is_noted = true;
                    }
                }
                "OBX" => {
                    sequence = sequence.saturating_add(1);
                    let before = last.replace(segment);
                    if !is_line(segment) {
                        continue;
                    }
                    let line = Line {
                        sequence,
                        segment,
                        is_noted: false,
                    };
                    let after = After::of(before, segment);
                    match runs.last_mut() {
                        Some(run) if after == After::Line => run.lines.push(line),
                        _ => runs.push(Run {
                            after,
                            lines: vec![line],
                        }),
                    }
                }
                _ => last = None,
            }
        }
        let mut is_single = false;
        for run in &runs {
            let was_single = std::mem::replace(&mut is_single, run.lines.len() == 1);
            let is_numbered = run.after == After::OtherSubId && was_single && is_single;
            if (is_numbered || run.after == After::Deleted)
                && let Some(first) = run.lines.iter().find(|line| !is_blank(line.segment))
            {
                found.apart.push(first.sequence);
            }
            found.settle(&run.lines);
        }
        found
    }

    /// Returns each text as the places of its OBX segments, from one, two at least.
    #[must_use]
    pub fn texts(&self) -> &[Vec<usize>] {
        &self.texts
    }

    /// Returns the places of the OBX segments that have the test of the text before them
    /// and are no line of it for certain.
    #[must_use]
    pub fn apart(&self) -> &[usize] {
        &self.apart
    }

    /// Returns each line that is not the first of its text, with the place of that first.
    #[must_use]
    pub fn further(&self) -> BTreeMap<usize, usize> {
        let texts = self.texts.iter().filter_map(|text| text.split_first());
        texts
            .flat_map(|(first, rest)| rest.iter().map(|line| (*line, *first)))
            .collect()
    }

    /// Takes in `run`, the lines of a [`Run`]: one text, or as many as there are.
    fn settle(&mut self, run: &[Line<'_>]) {
        let Some((first, rest)) = run.split_first() else {
            return;
        };
        if rest.is_empty() || run.iter().all(|line| is_blank(line.segment)) {
            return;
        }
        let is_plain = |line: &Line<'_>| !line.is_noted && !is_measured(line.segment);
        // A number stands in a text of sentences, and is a value beside a word or two.
        let sentences = run.iter().filter(|line| is_sentence(line.segment));
        let is_text = sentences.count() > 1 || !run.iter().any(|line| is_number(line.segment));
        let is_one = is_text
            && run.iter().all(is_plain)
            && rest
                .iter()
                .all(|line| is_alike(first.segment, line.segment));
        if is_one {
            self.texts
                .push(run.iter().map(|line| line.sequence).collect());
        } else {
            self.apart.extend(rest.iter().map(|line| line.sequence));
        }
    }
}

/// Whether `segment`, an OBX, is one of a text.
fn is_text(segment: &Segment) -> bool {
    matches!(segment.text(2), Some("TX" | "FT"))
}

/// Whether `segment`, an OBX, holds a text or an empty line of one.
fn is_line(segment: &Segment) -> bool {
    is_text(segment)
        && segment.field(3).is_some_and(Field::is_valued)
        && segment
            .text(11)
            .is_some_and(|status| HELD.contains(&status))
        && written(segment, 5) != NULL
}

/// Whether `segment` holds no words.
fn is_blank(segment: &Segment) -> bool {
    written(segment, 5).trim().is_empty()
}

/// Whether `segment` holds a number and nothing else.
fn is_number(segment: &Segment) -> bool {
    let words = written(segment, 5).trim();
    words.contains(|one: char| one.is_ascii_digit()) && words.parse::<f64>().is_ok()
}

/// Whether `segment` holds more than one word.
fn is_sentence(segment: &Segment) -> bool {
    written(segment, 5).split_whitespace().nth(1).is_some()
}

/// Whether `segment` says of its value what is said of a measured one.
fn is_measured(segment: &Segment) -> bool {
    MEASURED
        .iter()
        .any(|position| segment.field(*position).is_some_and(Field::is_valued))
}

/// Whether two OBX segments differ in nothing but what is a line's own.
fn is_alike(one: &Segment, other: &Segment) -> bool {
    let last = one.fields().len().max(other.fields().len());
    (1..=last)
        .filter(|position| !OWN.contains(position))
        .all(|position| written(one, position) == written(other, position))
}

/// What the message wrote in the field of `segment` at `position`.
fn written(segment: &Segment, position: usize) -> &str {
    segment.field(position).map_or("", Field::written)
}

#[cfg(test)]
mod tests {
    use super::Lines;
    use crate::decode::Charset;
    use crate::parse::lex::lex;

    /// The lines of a report of `segments`.
    fn read(segments: &[&str]) -> Lines {
        let head = "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925||ORU^R01|M1|P|2.5.1\rOBR|1\r";
        let text = format!("{head}{}\r", segments.join("\r"));
        let lexed = lex(&text, Charset::Ascii).expect("the message lexes");
        Lines::of(&lexed.message)
    }

    #[test]
    fn lines_that_differ_in_their_words_alone_are_one_text() {
        let lines = read(&[
            "OBX|1|TX|1^Report^L||Heart normal.||||||F",
            "OBX|2|TX|1^Report^L||||||||F",
            "OBX|3|TX|1^Report^L||No infiltrate.||||||F",
            "OBX|4|TX|2^Plan^L||Rest.||||||F",
        ]);
        assert_eq!(lines.texts(), [vec![1, 2, 3]]);
        assert_eq!(lines.apart(), Vec::<usize>::new());
        assert_eq!(
            lines.further().into_iter().collect::<Vec<_>>(),
            [(2, 1), (3, 1)]
        );
    }

    #[test]
    fn what_can_be_a_result_of_its_own_stays_apart_and_is_named() {
        for (first, second) in [
            // HL7 v2.5.1 §7.4.2.4: a sub-ID of its own is a result of its own.
            ("|1|Heart normal.||||||F", "|2|No infiltrate.||||||F"),
            ("||Heart normal.||||||F", "||No infiltrate.||||||C"),
            ("||Positive||||||F", "||5.4||||||F"),
            ("||Positive||||||F", "||12|mmol/L|||||F"),
        ] {
            let lines = read(&[
                &format!("OBX|1|TX|1^Report^L{first}"),
                &format!("OBX|2|TX|1^Report^L{second}"),
            ]);
            assert!(lines.texts().is_empty(), "{second}");
            assert_eq!(lines.apart(), [2], "{second}");
        }
    }

    #[test]
    fn a_sub_id_of_several_lines_is_a_text_and_numbered_lines_stay_apart() {
        let words = [
            "Macroscopy: 3 cm.",
            "Grey.",
            "Microscopy:",
            "No malignancy.",
        ];
        for (subs, texts, apart) in [
            (["1", "1", "2", "2"], vec![vec![1, 2], vec![3, 4]], vec![]),
            (["1", "1", "1", "2"], vec![vec![1, 2, 3]], vec![]),
            (["1", "2", "3", "4"], vec![], vec![2, 3, 4]),
        ] {
            let written: Vec<String> = subs
                .iter()
                .zip(words)
                .map(|(sub, words)| format!("OBX||TX|22634-0^Pathology^LN|{sub}|{words}||||||F"))
                .collect();
            let written: Vec<&str> = written.iter().map(String::as_str).collect();
            let lines = read(&written);
            assert_eq!(lines.texts(), texts, "{subs:?}");
            assert_eq!(lines.apart(), apart, "{subs:?}");
        }
    }

    #[test]
    fn a_number_on_a_line_of_its_own_breaks_no_text_of_sentences() {
        for (words, is_text) in [
            (["Conclusion of the biopsy:", "1.", "No malignancy."], true),
            (["Result of the test:", "5.4", "Positive"], false),
        ] {
            let written = words.map(|words| format!("OBX||TX|1^Report^L||{words}||||||F"));
            let lines = read(&written.each_ref().map(String::as_str));
            assert_eq!(!lines.texts().is_empty(), is_text, "{words:?}");
            assert_eq!(lines.apart().is_empty(), is_text, "{words:?}");
        }
    }

    #[test]
    fn a_deleted_line_parts_a_text_and_the_rest_is_named() {
        let lines = read(&[
            "OBX|1|TX|1^Report^L||Heart normal.||||||F",
            "OBX|2|TX|1^Report^L||\"\"||||||F",
            "OBX|3|TX|1^Report^L||No infiltrate.||||||F",
            "OBX|4|TX|1^Report^L||No fluid.||||||F",
        ]);
        assert_eq!(lines.texts(), [vec![3, 4]]);
        assert_eq!(lines.apart(), [3]);
    }

    #[test]
    fn a_comment_on_a_line_keeps_the_lines_apart() {
        let lines = read(&[
            "OBX|1|TX|1^Report^L||Heart normal.||||||F",
            "NTE|1||Read twice.",
            "OBX|2|TX|1^Report^L||No infiltrate.||||||F",
        ]);
        assert_eq!(lines.texts(), Vec::<Vec<usize>>::new());
        assert_eq!(lines.apart(), [2]);
    }

    #[test]
    fn numbers_empty_results_and_results_to_come_are_no_lines() {
        for kind in [
            "NM|1^K^L||5.4||||||F",
            "TX|1^K^L||||||||F",
            "TX|1^K^L||Later||||||I",
            "TX|1^K^L||Gone||||||D",
        ] {
            let lines = read(&[&format!("OBX|1|{kind}"), &format!("OBX|2|{kind}")]);
            assert_eq!(lines, Lines::default(), "{kind}");
        }
    }
}
