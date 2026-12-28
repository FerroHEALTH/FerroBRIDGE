// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Orders that can hold the results of several organisms and do not say which is of which.
//!
//! HL7 v2.5.1 §7.4.2.4 and §7.5.5.1 have a laboratory give each organism and its
//! antibiotics one sub-ID (OBX-4). Without it nothing in the message ties them, and
//! neither does the order of the segments. Such an order is stored as the list it is,
//! and the sender is told (#3228).
//!
//! No specification says when a receiver takes an order for one of several organisms:
//! our own design. The sure sign is a test that stands twice, and no code is looked up.

use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};

use super::absent;
use super::blocks::Blocks;
use super::correction::answer::Aside;
use super::correction::read::{identifier, written};
use super::groups::{has_code, has_words, is_answer};

/// What the sender is told of such an order.
pub(super) const UNSAID: &str = "this order may hold results of more than one organism, and nothing in the message ties a result to its organism for certain: they are stored, and the record says beside each of them that nobody named its organism";

/// What the sender is told of an order about a parent result.
const APART: &str = "these results are stored as a report of their own, which says beside each result which parent result the message names (OBR-26, OBR-29): the record does not show them under that organism";

/// Whether the OBX `segment` says how an organism answers an antibiotic, by its value or its
/// flag.
// NOTE: HL7 v2.5.1 §7.4.2.8: OBX-8 of a susceptibility is a value of table 0078 as well.
pub(super) fn answers(segment: &Segment) -> bool {
    [5, 8].into_iter().any(|field| {
        let values = segment.field(field).map_or_default(Field::repetitions);
        let mut names = values.iter().filter_map(absent::name_of);
        names.any(|name| is_answer(&name))
    })
}

/// One OBX of an order.
struct Line<'m> {
    /// Its place among the OBX of the message, from one.
    sequence: usize,
    /// The segment.
    segment: &'m Segment,
    /// Its test (OBX-3).
    test: String,
}

impl Line<'_> {
    /// Whether it says how an organism answers an antibiotic ([`answers`]).
    fn is_answer(&self) -> bool {
        answers(self.segment)
    }

    /// Whether its value is a code, such as the name of an organism.
    fn is_coded(&self) -> bool {
        has_code(self.segment) && self.segment.field(5).is_some_and(Field::is_valued)
    }

    /// Whether its value is a number.
    fn is_number(&self) -> bool {
        matches!(self.segment.text(2), Some("NM" | "SN"))
    }

    /// Whether it is taken back or gives no result.
    fn is_gone(&self) -> bool {
        matches!(self.segment.text(11), Some("D" | "W" | "X"))
    }

    /// Whether `other` is another result of its test with the same unit, time and device.
    fn is_beside(&self, other: &Self) -> bool {
        self.sequence != other.sequence
            && self.test == other.test
            && [6, 14, 18]
                .into_iter()
                .all(|field| written(self.segment, field) == written(other.segment, field))
    }
}

/// Whether two of `lines` that are `like` each other are of one test.
fn is_twice<'m>(lines: &[Line<'m>], like: impl Fn(&Line<'m>) -> bool) -> bool {
    let lines: Vec<&Line<'m>> = lines.iter().filter(|line| like(line)).collect();
    lines
        .iter()
        .any(|one| lines.iter().any(|other| one.is_beside(other)))
}

/// Whether `lines`, the OBX of one order that hold a result, have two codes of one test
/// that the others can be about, such as two organisms.
///
/// The two are of something else, such as a stain, when a code or words of a test that
/// stands once come after them and before the first answer to an antibiotic.
fn are_two(lines: &[Line<'_>]) -> bool {
    let first = lines.iter().find(|line| line.is_answer());
    let first = first.map_or(usize::MAX, |line| line.sequence);
    let is_named_after = |test: &str| {
        let of_it = lines.iter().filter(|line| line.test == test);
        let last = of_it.map(|line| line.sequence).max().unwrap_or(0);
        lines.iter().any(|line| {
            let mut same = lines.iter().filter(|other| other.test == line.test);
            (last..first).contains(&line.sequence)
                && line.test != test
                && (line.is_coded() || has_words(line.segment))
                && same.nth(1).is_none()
        })
    };
    let coded = || lines.iter().filter(|line| line.is_coded());
    coded().any(|one| {
        let is_other = |other: &Line<'_>| {
            one.is_beside(other) && written(one.segment, 5) != written(other.segment, 5)
        };
        coded().any(is_other) && !is_named_after(&one.test)
    })
}

/// Whether `lines`, the OBX of one order that hold a result, can be of several organisms
/// and do not say which.
///
/// One antibiotic that is answered twice is, and so are two codes of one test beside an
/// answer or beside a number that stands twice. Lines of text alone are not.
fn is_unsaid(lines: &[Line<'_>]) -> bool {
    let has_more = || {
        let mut answers = lines.iter().filter(|line| line.is_answer());
        answers.next().is_some() || is_twice(lines, Line::is_number)
    };
    is_twice(lines, Line::is_answer) || (are_two(lines) && has_more())
}

/// Whether `lines`, the OBX of one order with their places in the message, can be of several
/// organisms and do not say which ([`is_unsaid`]).
pub(super) fn is_of_several<'m>(lines: impl Iterator<Item = (usize, &'m Segment)>) -> bool {
    let lines = lines.map(|(sequence, segment)| Line {
        sequence,
        segment,
        test: identifier(segment, 3),
    });
    let lines: Vec<Line<'_>> = lines.filter(|line| !line.is_gone()).collect();
    is_unsaid(&lines)
}

/// Returns what the sender is told of each order of `message` whose results do not say
/// which organism they are of.
///
/// An order about a parent result is told at the field that names it (OBR-26).
pub(super) fn told(message: &Message) -> Vec<Aside> {
    let blocks = Blocks::of(message);
    let orders = blocks.unsaid.iter();
    orders
        .map(|order| {
            let at = Location::segment("OBR", *order);
            if blocks.children.contains(order) {
                (vec![at.with_field(26)], APART)
            } else {
                (vec![at], UNSAID)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{UNSAID, told};

    /// The place of each order of `segments` of which the sender is told that its results do
    /// not say which organism they are of.
    fn found(segments: &[&str]) -> Vec<String> {
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\r{}\r", segments.join("\r"));
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let orders = told(&message).into_iter();
        orders
            .flat_map(|(places, why)| {
                assert_eq!(UNSAID, why);
                places.into_iter().map(|at| at.erl('^'))
            })
            .collect()
    }

    /// No order.
    const NONE: [&str; 0] = [];

    /// The order of a culture.
    const ORDER: &str = "OBR|1|P|F|600-7^Culture^LN";

    /// The organism `name` as a code with the sub-ID `id`.
    fn organism(id: &str, name: &str) -> String {
        format!("OBX|1|CWE|600-7^Organism^LN|{id}|{name}^Synthetic {name}^L||||||F")
    }

    /// The `answer` to the antibiotic `code` with the sub-ID `id`.
    fn antibiotic(id: &str, code: &str, answer: &str) -> String {
        format!("OBX|1|ST|{code}^Synthetic^LN|{id}|{answer}||||||F")
    }

    // HL7 v2.5.1 §7.5.5.1 gives each organism a sub-ID of its own.
    #[test]
    fn two_organisms_without_a_tie_are_found() {
        for (case, ids) in [
            ("no sub-ID", ["", "", "", ""]),
            ("numbered organisms alone", ["1", "", "2", ""]),
            ("a counter of the lines", ["1", "2", "3", "4"]),
            ("a dash", ["1-1", "1-2", "2-1", "2-2"]),
        ] {
            let [one, its, other, second] = ids;
            assert_eq!(
                vec!["OBR^1"],
                found(&[
                    ORDER,
                    &organism(one, "A"),
                    &antibiotic(its, "185-9", "S"),
                    &organism(other, "B"),
                    &antibiotic(second, "185-9", "R"),
                ]),
                "{case}"
            );
        }
    }

    #[test]
    fn two_organisms_with_different_antibiotics_are_found() {
        assert_eq!(
            vec!["OBR^1"],
            found(&[
                ORDER,
                &organism("", "A"),
                &antibiotic("", "185-9", "S"),
                &organism("", "B"),
                &antibiotic("", "6932-8", "R"),
            ])
        );
    }

    #[test]
    fn two_organisms_with_a_number_each_are_found() {
        let count = |value: &str| format!("OBX|1|NM|6690-2^Count^LN||{value}||||||F");
        assert_eq!(
            vec!["OBR^1"],
            found(&[
                ORDER,
                &organism("", "A"),
                &count("10"),
                &organism("", "B"),
                &count("90")
            ])
        );
    }

    #[test]
    fn organisms_in_words_are_found_by_an_antibiotic_that_stands_twice() {
        let named = |name: &str| format!("OBX|1|ST|600-7^Organism^LN||{name}||||||F");
        let flagged =
            |flag: &str| format!("OBX|1|NM|185-9^Ciprofloxacin^LN||0.5|ug/mL||{flag}|||F");
        assert_eq!(
            vec!["OBR^1"],
            found(&[
                ORDER,
                &named("Synthetic one"),
                &flagged("S"),
                &named("Synthetic other"),
                &flagged("R"),
            ])
        );
    }

    #[test]
    fn one_organism_with_its_antibiotics_is_not_found() {
        for id in ["", "1"] {
            assert!(
                found(&[
                    ORDER,
                    "OBX|1|ST|664-3^Gram stain^LN||cocci||||||F",
                    &organism(id, "A"),
                    &antibiotic(id, "185-9", "S"),
                    &antibiotic(id, "6932-8", "R"),
                ])
                .is_empty(),
                "{id}"
            );
        }
    }

    #[test]
    fn lines_of_text_beside_antibiotics_are_not_found() {
        let line = |text: &str| format!("OBX|1|TX|600-7^Culture^LN||{text}||||||F");
        assert_eq!(
            NONE,
            found(&[
                ORDER,
                &line("Synthetic organism"),
                &line("heavy growth"),
                &antibiotic("", "185-9", "S"),
                &antibiotic("", "6932-8", "R"),
            ])
            .as_slice()
        );
    }

    #[test]
    fn what_differs_in_time_or_device_or_is_taken_back_is_not_found() {
        let answer = |end: &str| format!("OBX|1|ST|185-9^Ciprofloxacin^LN||S||||||{end}");
        for (one, other) in [
            ("F|||202609250900+0000", "F|||202609251000+0000"),
            ("F|||||||BACTEC", "F|||||||VITEK"),
            ("W", "F"),
        ] {
            let message = [ORDER, &organism("", "A"), &answer(one), &answer(other)];
            assert!(found(&message).is_empty(), "{one} and {other}");
        }
    }

    #[test]
    fn a_curve_and_two_orders_are_not_found() {
        let glucose = |value: &str| format!("OBX|1|NM|GLU^Glucose^L||{value}|mmol/L|||||F");
        assert_eq!(
            NONE,
            found(&[ORDER, &glucose("5.4"), &glucose("7.8")]).as_slice()
        );
        let (one, other) = (organism("", "A"), organism("", "B"));
        let (its, second) = (antibiotic("", "185-9", "S"), antibiotic("", "185-9", "R"));
        assert_eq!(
            NONE,
            found(&[ORDER, &one, &its, ORDER, &other, &second]).as_slice()
        );
    }

    #[test]
    fn two_ways_to_write_a_concentration_are_two_answers() {
        let named = |name: &str| format!("OBX|1|ST|600-7^Organism^LN||{name}||||||F");
        let low = "OBX|1|SN|185-9^Ciprofloxacin^LN||<=^0.25|ug/mL||S|||F";
        let high = "OBX|1|NM|185-9^Ciprofloxacin^LN||4|ug/mL||R|||F";
        let message = [ORDER, &named("One"), low, &named("Other"), high];
        assert_eq!(vec!["OBR^1"], found(&message));
        let zone = antibiotic("", "185-9", "S");
        assert!(
            found(&[ORDER, &named("One"), low, &zone]).is_empty(),
            "a concentration and the answer in words"
        );
    }

    #[test]
    fn a_stain_with_two_findings_beside_one_organism_is_not_found() {
        let stain =
            |finding: &str| format!("OBX|1|CWE|664-3^Gram stain^LN||{finding}^Synthetic^L||||||F");
        for id in ["", "1"] {
            let worded = format!("OBX|1|ST|600-7^Organism^LN|{id}|Synthetic organism||||||F");
            for organism in [organism(id, "A"), worded] {
                let message = [
                    ORDER,
                    &stain("COCCI"),
                    &stain("LEUCOCYTES"),
                    &organism,
                    &antibiotic(id, "185-9", "S"),
                    &antibiotic(id, "6932-8", "R"),
                ];
                assert!(found(&message).is_empty(), "{organism}");
            }
        }
    }

    #[test]
    fn two_organisms_after_a_stain_are_found() {
        assert_eq!(
            vec!["OBR^1"],
            found(&[
                ORDER,
                "OBX|1|CWE|664-3^Gram stain^LN||COCCI^Synthetic^L||||||F",
                &organism("", "A"),
                &organism("", "B"),
                &antibiotic("", "185-9", "S"),
                &antibiotic("", "6932-8", "R"),
            ])
        );
    }
}
