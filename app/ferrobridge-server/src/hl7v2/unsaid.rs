// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Orders with the results of several organisms that do not say which is of which.
//!
//! HL7 v2.5.1 §7.4.2.4 and §7.5.5.1 have a laboratory give each organism and its
//! antibiotics one sub-ID (OBX-4). Without it nothing in the message ties them, and
//! neither does the order of the segments. Such an order is stored as the list it is,
//! and the sender and the reader of the record are told (#3228).
//!
//! No specification says when a receiver takes an order for one of several organisms:
//! our own design. The sure sign is a test that stands twice, and no code is looked up.

use std::collections::BTreeSet;

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use fhir_types::codec::Value;

use super::correction::answer::Aside;
use super::correction::read::{identifier, written};
use super::edit::{entries_of, resource_of};
use super::groups::{has_code, is_answer};
use super::{absent, origin, remarks};

/// What the sender is told of such an order.
const UNSAID: &str = "the results of this order do not say which organism they belong to, and the record does not show it: send every result with the sub-ID of its organism (OBX-4). The report is stored as one list, and a correction of a test that stands twice in it is not made";

/// What the report in the record says of it.
const NOT_SHOWN: &str = "FerroBRIDGE: the laboratory did not say which organism each of these results belongs to. Do not take an antibiotic result for that of one organism. Ask the laboratory.";

/// An order whose results do not say which organism they are of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unsaid {
    /// Its place among the OBR of the message, from one.
    pub(super) order: usize,
    /// The place of each OBX of it whose test stands in it more than once, from one.
    pub(super) repeated: BTreeSet<usize>,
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
    /// Whether it says how an organism answers an antibiotic, by its value or its flag.
    // NOTE: HL7 v2.5.1 §7.4.2.8: OBX-8 of a susceptibility is a value of table 0078 as well.
    fn is_answer(&self) -> bool {
        [5, 8].into_iter().any(|field| {
            let mut values = (self.segment.field(field))
                .map_or_default(Field::repetitions)
                .iter();
            values.any(|value| absent::name_of(value).is_some_and(|name| is_answer(&name)))
        })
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

    /// Whether `other` is another result of its test of the same type, time and device.
    fn is_beside(&self, other: &Self) -> bool {
        self.sequence != other.sequence
            && self.test == other.test
            && [2, 14, 18]
                .into_iter()
                .all(|field| written(self.segment, field) == written(other.segment, field))
    }
}

/// Whether two of `lines` that are `like` each other are of one test.
fn is_twice<'m>(lines: &[Line<'m>], like: impl Fn(&Line<'m>) -> bool) -> bool {
    let lines: Vec<&Line<'m>> = lines
        .iter()
        .filter(|line| !line.is_gone() && like(line))
        .collect();
    lines
        .iter()
        .any(|one| lines.iter().any(|other| one.is_beside(other)))
}

/// Whether `lines`, the OBX of one order, are of several organisms and do not say so.
///
/// One antibiotic that is answered twice is, and so are two codes of one test beside an
/// answer or beside a number that stands twice. Lines of text alone are not.
fn is_unsaid(lines: &[Line<'_>]) -> bool {
    let stand = || lines.iter().filter(|line| !line.is_gone());
    let are_two = stand().any(|one| {
        one.is_coded()
            && stand().any(|other| {
                other.is_coded()
                    && one.is_beside(other)
                    && written(one.segment, 5) != written(other.segment, 5)
            })
    });
    is_twice(lines, Line::is_answer)
        || (are_two && (stand().any(Line::is_answer) || is_twice(lines, Line::is_number)))
}

/// Returns each order of `message` whose results do not say which organism they are of.
///
/// One whose groups say it is refused before ([`super::groups::ambiguous`]), so what is
/// found here is stored.
pub(super) fn of(message: &Message) -> Vec<Unsaid> {
    let segments = message.segments();
    if !origin::carries_results(message) || segments.iter().any(|one| one.id() == "TXA") {
        return Vec::new();
    }
    let mut orders: Vec<Vec<Line<'_>>> = Vec::new();
    let mut sequence = 0_usize;
    for segment in segments {
        match segment.id() {
            "OBR" => orders.push(Vec::new()),
            "OBX" => {
                sequence = sequence.saturating_add(1);
                if let Some(order) = orders.last_mut() {
                    order.push(Line {
                        sequence,
                        segment,
                        test: identifier(segment, 3),
                    });
                }
            }
            _ => {}
        }
    }
    let unsaid = (1_usize..)
        .zip(&orders)
        .filter(|(_, lines)| is_unsaid(lines));
    unsaid
        .map(|(order, lines)| {
            let repeated = lines.iter().filter(|one| {
                let mut same = lines.iter().filter(|other| other.test == one.test);
                same.nth(1).is_some()
            });
            Unsaid {
                order,
                repeated: repeated.map(|line| line.sequence).collect(),
            }
        })
        .collect()
}

/// Writes on each report of `bundle` that is one of the orders `unsaid` that it does not
/// show which organism a result is of, and returns what the sender is told. The run
/// `carried` says which report is of which order.
pub(super) fn state(bundle: &mut Value, unsaid: &[Unsaid], carried: &[Carried]) -> Vec<Aside> {
    let urls: BTreeSet<&str> = carried
        .iter()
        .filter(|one| {
            one.segment == "OBR"
                && one.path.split('.').next() == Some("DiagnosticReport")
                && unsaid.iter().any(|order| order.order == one.sequence)
        })
        .map(|one| &*one.full_url)
        .collect();
    for entry in entries_of(bundle).into_iter().flatten() {
        let url = entry.get("fullUrl").and_then(Value::as_str);
        if url.is_some_and(|url| urls.contains(url))
            && let Some(report) = resource_of(entry)
        {
            remarks::add_to_report(report, NOT_SHOWN);
        }
    }
    let told = unsaid.iter().map(|order| {
        let at = Location::segment("OBR", order.order);
        (vec![at], UNSAID)
    });
    told.collect()
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::of;

    /// The OBX of each order of `segments` that stand more than once in an order which does
    /// not say which organism its results are of, with the place of that order.
    fn found(segments: &[&str]) -> Vec<(usize, Vec<usize>)> {
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\r{}\r", segments.join("\r"));
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let orders = of(&message).into_iter();
        orders
            .map(|one| (one.order, one.repeated.into_iter().collect()))
            .collect()
    }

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
                vec![(1, vec![1, 2, 3, 4])],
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
            vec![(1, vec![1, 3])],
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
            vec![(1, vec![1, 2, 3, 4])],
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
            vec![(1, vec![1, 2, 3, 4])],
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
        assert!(
            found(&[
                ORDER,
                &line("Synthetic organism"),
                &line("heavy growth"),
                &antibiotic("", "185-9", "S"),
                &antibiotic("", "6932-8", "R"),
            ])
            .is_empty()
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
        assert!(found(&[ORDER, &glucose("5.4"), &glucose("7.8")]).is_empty());
        let (one, other) = (organism("", "A"), organism("", "B"));
        let (its, second) = (antibiotic("", "185-9", "S"), antibiotic("", "185-9", "R"));
        assert!(found(&[ORDER, &one, &its, ORDER, &other, &second]).is_empty());
    }
}
