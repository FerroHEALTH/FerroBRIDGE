// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Results that belong together, such as an organism and what it resists.
//!
//! HL7 v2.5.1 §7.4.2.4 has the sub-id (OBX-4) "group related components", and
//! §7.4.1.26 the parent result (OBR-26) tie an order to the result it is
//! about. The record has no place for such a group yet (#3228), and a list of
//! results does not say which belong together. Where that changes the meaning,
//! the message is refused; where no result can be taken for another one's, it
//! is not. No specification governs which is which: our own design.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Field, Location, Message};

/// The results of one order.
#[derive(Debug, Default)]
struct Order<'m> {
    /// The parent result it names, as the sender wrote it.
    parent: &'m str,
    /// The code of the test that parent is a result of.
    parent_test: Option<&'m str>,
    /// The code of each of its results, one for each.
    codes: Vec<&'m str>,
    /// Its place among the orders of the message, from 1.
    sequence: usize,
    /// The tests of each group, by its sub-id.
    groups: BTreeMap<&'m str, BTreeSet<&'m str>>,
    /// The tests outside a group.
    alone: BTreeSet<&'m str>,
}

impl<'m> Order<'m> {
    /// Returns every test of the order.
    fn tests(&self) -> BTreeSet<&'m str> {
        let grouped = self.groups.values().flatten();
        grouped.chain(&self.alone).copied().collect()
    }

    /// Whether the order has more than one result of the test `code`.
    fn repeats(&self, code: &str) -> bool {
        self.codes.iter().filter(|held| **held == code).count() > 1
    }

    /// Whether `test` stands in two groups of the order, one of which holds
    /// another test beside it.
    ///
    /// Numbered lines of one text are groups of one test each, and no other
    /// result hangs on them.
    fn is_ambiguous(&self, test: &str) -> bool {
        let of: Vec<_> = self
            .groups
            .values()
            .filter(|tests| tests.contains(test))
            .collect();
        of.len() > 1 && of.iter().any(|tests| tests.len() > 1)
    }
}

/// Returns the group the sub-id `id` is of: what stands before its first point or
/// letter, so that `1.1`, `1.2` and `1a` are of the group `1`.
fn group_of(id: &str) -> &str {
    let end = id.find(|one: char| one == '.' || one.is_alphabetic());
    match end.and_then(|end| id.get(..end)) {
        Some(group) if !group.is_empty() => group,
        _ => id,
    }
}

/// Returns where `message` first has a result that could be taken for that of
/// another group: the sub-id of an OBX, or the parent result of an OBR.
#[must_use]
pub fn ambiguous(message: &Message) -> Option<Location> {
    let mut orders: Vec<Order<'_>> = Vec::new();
    let mut results = Vec::new();
    let mut open = false;
    for segment in message.segments() {
        match segment.id() {
            "OBR" => {
                open = true;
                orders.push(Order {
                    parent: segment.field(26).map_or_default(Field::written),
                    parent_test: segment.text(26),
                    sequence: orders.len().saturating_add(1),
                    ..Order::default()
                });
            }
            // NOTE: HL7 v2.5.1 §9.5.2 has the order a document is about before its header, and
            // the parts of the document after it, which are no results of that order.
            "TXA" => open = false,
            "OBX" => {
                let test = segment.field(3).map_or_default(Field::written);
                results.push((if open { orders.len() } else { 0 }, test));
                if let Some(order) = orders.last_mut().filter(|_| open) {
                    order.codes.extend(segment.text(3));
                    match segment.text(4).map(group_of) {
                        Some(group) => {
                            order.groups.entry(group).or_default().insert(test);
                        }
                        None => {
                            order.alone.insert(test);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let of_a_group = (1_usize..).zip(&results).find(|(_, (order, test))| {
        order
            .checked_sub(1)
            .and_then(|index| orders.get(index))
            .is_some_and(|order| order.is_ambiguous(test))
    });
    if let Some((sequence, _)) = of_a_group {
        return Some(Location::segment("OBX", sequence).with_field(4));
    }
    let children: Vec<&Order<'_>> = orders
        .iter()
        .filter(|order| !order.parent.is_empty())
        .collect();
    children
        .iter()
        .enumerate()
        .find(|(index, order)| {
            // The parent is one of several, such as one of two organisms.
            let one_of_several = order.parent_test.is_some_and(|test| {
                orders
                    .iter()
                    .any(|other| other.sequence != order.sequence && other.repeats(test))
            });
            let tests = order.tests();
            one_of_several
                || children
                    .iter()
                    .take(*index)
                    .any(|other| other.parent != order.parent && !other.tests().is_disjoint(&tests))
        })
        .map(|(_, order)| Location::segment("OBR", order.sequence).with_field(26))
}

/// The types of a value that is a code (OBX-2).
const CODES: [&str; 4] = ["CE", "CWE", "CNE", "CF"];

/// Whether one of the OBX of `message` at `results`, from one, has a code as its value.
///
/// A code can be what the other results of its order are about, such as the organism of a
/// culture. No specification says so: our own design.
pub(super) fn is_code(message: &Message, results: &BTreeSet<usize>) -> bool {
    let lines = message.segments().iter().filter(|one| one.id() == "OBX");
    let mut held = (1_usize..).zip(lines);
    held.any(|(sequence, line)| {
        results.contains(&sequence)
            && line.text(2).is_some_and(|kind| CODES.contains(&kind))
            && line.field(5).is_some_and(Field::is_valued)
    })
}

/// One OBX as [`with`] reads it.
struct Line<'m> {
    /// Its place among those of the message, from one.
    sequence: usize,
    /// The place of its order among those of the message, from one.
    order: usize,
    /// The code of its test.
    code: Option<&'m str>,
    /// Its sub-ID.
    id: Option<&'m str>,
    /// The code and the sub-ID of the parent result its order names (OBR-26).
    parent: (Option<&'m str>, Option<&'m str>),
}

impl Line<'_> {
    /// Whether this one means something only with `other`: the two are of one group, or its
    /// order is about that result.
    fn hangs_on(&self, other: &Self) -> bool {
        let is_one = |one: Option<&str>, its: Option<&str>| match (one, its) {
            (Some(one), Some(its)) => group_of(one) == group_of(its),
            _ => false,
        };
        if self.order == other.order {
            return is_one(self.id, other.id);
        }
        let (code, id) = self.parent;
        let is_named = code.is_some() && code == other.code;
        let is_same = id.is_none() || other.id.is_none() || is_one(id, other.id);
        (is_named && is_same) || (code.is_none() && is_one(id, other.id))
    }
}

/// Returns the place of each other OBX of `message`, from one, that would read as about
/// another result without those at `held`: the ones of their group (OBX-4), and the orders
/// whose parent result (OBR-26) is one of them. When the message ties nothing to them and
/// `is_subject` says that the others can be about them, it is their whole order.
// NOTE: HL7 v2.5.1 §7.4.2.4 (OBX-4) and §7.4.1.26 (OBR-26) say what belongs together; what a
// receiver does with the rest of a group is our own design.
pub(super) fn with(message: &Message, held: &BTreeSet<usize>, is_subject: bool) -> BTreeSet<usize> {
    let mut lines: Vec<Line<'_>> = Vec::new();
    let (mut order, mut sequence) = (0_usize, 0_usize);
    let mut parent = (None, None);
    for segment in message.segments() {
        match segment.id() {
            "OBR" => {
                order = order.saturating_add(1);
                let named = segment.field(26).and_then(|one| one.repetitions().first());
                let part = |position| {
                    let part = named?.component(position)?.subcomponent(1);
                    part.filter(|part| !part.is_empty())
                };
                parent = (part(1), part(2));
            }
            "OBX" => {
                sequence = sequence.saturating_add(1);
                lines.push(Line {
                    sequence,
                    order,
                    code: segment.text(3),
                    id: segment.text(4),
                    parent,
                });
            }
            _ => {}
        }
    }
    let hanging = |from: &BTreeSet<usize>| {
        let mut all = from.clone();
        loop {
            let of: Vec<&Line<'_>> = (lines.iter())
                .filter(|line| all.contains(&line.sequence))
                .collect();
            let more: Vec<usize> = (lines.iter())
                .filter(|line| !all.contains(&line.sequence))
                .filter(|line| of.iter().any(|other| line.hangs_on(other)))
                .map(|line| line.sequence)
                .collect();
            if more.is_empty() {
                return all;
            }
            all.extend(more);
        }
    };
    let mut all = hanging(held);
    let own = || lines.iter().filter(|line| held.contains(&line.sequence));
    if is_subject && all == *held && own().all(|line| line.id.is_none()) {
        let orders: BTreeSet<usize> = own().map(|line| line.order).collect();
        let of_order = lines.iter().filter(|line| orders.contains(&line.order));
        all.extend(of_order.map(|line| line.sequence));
        all = hanging(&all);
    }
    all.difference(held).copied().collect()
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{ambiguous, with};

    /// What is held back with the first OBX of `segments`, which can be what the others are
    /// about.
    fn beside_the_first(segments: &[&str]) -> Vec<usize> {
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\r{}\r", segments.join("\r"));
        let lexed = lex(&text, Charset::Ascii).expect("the message lexes");
        let held = std::collections::BTreeSet::from([1]);
        with(&lexed.message, &held, true).into_iter().collect()
    }

    #[test]
    fn an_antibiogram_goes_with_its_organism() {
        let organism = |id: &str| format!("OBX|1|CWE|600-7^Organism^LN|{id}|A^Synthetic^L||||||F");
        let oxacillin = |id: &str| format!("OBX|2|ST|6932-8^Oxacillin^LN|{id}|R||||||F");
        let count = "OBX|3|NM|6690-2^Count^LN||9||||||F";
        let order = "OBR|1|P|F|600-7^Culture^LN";
        let child = |parent: &str| format!("OBR|2|P|F2|18769-0^Panel^LN{}{parent}", "|".repeat(22));
        assert_eq!(
            vec![2],
            beside_the_first(&[order, &organism("1"), &oxacillin("1.1"), count]),
            "one group"
        );
        for parent in ["600-7^1", "600-7", "^1"] {
            assert_eq!(
                vec![3],
                beside_the_first(&[order, &organism("1"), count, &child(parent), &oxacillin("")]),
                "the order of {parent}"
            );
        }
        assert_eq!(
            Vec::<usize>::new(),
            beside_the_first(&[order, &organism("1"), &child("600-7^2"), &oxacillin("")]),
            "another parent"
        );
        assert_eq!(
            vec![2, 3],
            beside_the_first(&[order, &organism(""), &oxacillin(""), count]),
            "nothing says what is about it"
        );
    }

    /// Where a report of `segments` is ambiguous.
    fn place(segments: &[&str]) -> Option<String> {
        let mut text = String::from("MSH|^~\\&|LAB|NORTHLAB|||20260925||ORU^R01|1|P|2.5.1\r");
        for segment in segments {
            text.push_str(segment);
            text.push('\r');
        }
        let lexed = lex(&text, Charset::Ascii).expect("the message lexes");
        ambiguous(&lexed.message).map(|at| at.erl('^'))
    }

    // Two organisms, and one antibiotic with opposite results.
    #[test]
    fn one_antibiotic_under_two_organisms_is_ambiguous() {
        assert_eq!(
            Some(String::from("OBX^1^4")),
            place(&[
                "OBR|1|P|F|600-7^Culture^LN",
                "OBX|1|CWE|600-7^Organism^LN|1|A^Synthetic organism A^L||||||F",
                "OBX|2|ST|185-9^Ciprofloxacin^LN|1|S||||||F",
                "OBX|3|CWE|600-7^Organism^LN|2|B^Synthetic organism B^L||||||F",
                "OBX|4|ST|185-9^Ciprofloxacin^LN|2|R||||||F",
            ])
        );
    }

    #[test]
    fn one_antibiotic_in_the_orders_of_two_parents_is_ambiguous() {
        let order = |number: usize, parent: &str| {
            format!(
                "OBR|{number}|P|F|18769-0^Susceptibility^LN{}{parent}",
                "|".repeat(22)
            )
        };
        let (first, second) = (order(1, "600-7^1^A"), order(2, "600-7^2^B"));
        let result = "OBX|1|ST|185-9^Ciprofloxacin^LN||S||||||F";
        assert_eq!(
            Some(String::from("OBR^2^26")),
            place(&[&first, result, &second, result])
        );
        assert_eq!(None, place(&[&first, result]), "one parent alone");
    }

    // The parts of a group behind a point or a letter, as some laboratories number them.
    #[test]
    fn the_parts_of_one_group_are_one_group() {
        let culture = |ids: [&str; 4]| {
            let [first, its, second, other] = ids;
            place(&[
                "OBR|1|P|F|600-7^Culture^LN",
                &format!("OBX|1|CWE|600-7^Organism^LN|{first}|A^Synthetic organism A^L||||||F"),
                &format!("OBX|2|ST|185-9^Ciprofloxacin^LN|{its}|S||||||F"),
                &format!("OBX|3|CWE|600-7^Organism^LN|{second}|B^Synthetic organism B^L||||||F"),
                &format!("OBX|4|ST|185-9^Ciprofloxacin^LN|{other}|R||||||F"),
            ])
        };
        for ids in [
            ["1.1", "1.2", "2.1", "2.2"],
            ["1a", "1b", "2a", "2b"],
            ["1", "1.1", "2", "2.1"],
        ] {
            assert_eq!(Some(String::from("OBX^1^4")), culture(ids), "{ids:?}");
        }
    }

    // A letter about an order, whose blocks take turns under two sub-ids.
    #[test]
    fn the_parts_of_a_document_are_no_results_of_its_order() {
        let parts = [
            "OBR|1|P|F|24627-2^Chest^LN",
            "OBX|1|TX|1^Findings^L|1|One||||||F",
            "OBX|2|TX|2^Plan^L|1|Two||||||F",
            "OBX|3|TX|1^Findings^L|2|Three||||||F",
        ];
        assert_eq!(Some(String::from("OBX^1^4")), place(&parts), "a report");
        let [order, first, second, third] = parts;
        let header = "TXA|1|DS|TX|20260925095000+0200||||||||DOC-0087|||||LA";
        assert_eq!(None, place(&[order, header, first, second, third]));
    }

    // A TXA is none of a report's segments, and the results before it are judged all the same.
    #[test]
    fn the_results_before_a_document_header_are_judged() {
        assert_eq!(
            Some(String::from("OBX^1^4")),
            place(&[
                "OBR|1|P|F|600-7^Culture^LN",
                "OBX|1|CWE|600-7^Organism^LN|1|A^Synthetic organism A^L||||||F",
                "OBX|2|ST|185-9^Ciprofloxacin^LN|1|S||||||F",
                "OBX|3|CWE|600-7^Organism^LN|2|B^Synthetic organism B^L||||||F",
                "OBX|4|ST|185-9^Ciprofloxacin^LN|2|R||||||F",
                "TXA|1|DS|TX",
            ])
        );
    }

    // One organism of two was tested, and the order of its susceptibilities names it.
    #[test]
    fn an_order_about_one_result_of_several_is_ambiguous() {
        let child = format!(
            "OBR|2|P|F|18769-0^Susceptibility^LN{}600-7&Organism&LN^1^A",
            "|".repeat(22)
        );
        let result = "OBX|1|ST|185-9^Ciprofloxacin^LN||S||||||F";
        let organism = |number: usize| {
            format!("OBX|{number}|CWE|600-7^Organism^LN|{number}|A^Synthetic organism^L||||||F")
        };
        let (first, second) = (organism(1), organism(2));
        let culture = "OBR|1|P|F|600-7^Culture^LN";
        assert_eq!(
            Some(String::from("OBR^2^26")),
            place(&[culture, &first, &second, &child, result])
        );
        assert_eq!(
            None,
            place(&[culture, &first, &child, result]),
            "one organism"
        );
    }

    #[test]
    fn numbered_lines_and_one_group_are_not_ambiguous() {
        assert_eq!(
            None,
            place(&[
                "OBR|1|P|F|24627-2^Chest^LN",
                "OBX|1|TX|24627-2&IMP^Impression^LN|1|One||||||F",
                "OBX|2|TX|24627-2&IMP^Impression^LN|2|Two||||||F",
            ])
        );
        assert_eq!(
            None,
            place(&[
                "OBR|1|P|F|600-7^Culture^LN",
                "OBX|1|CWE|600-7^Organism^LN|1|A^Synthetic organism A^L||||||F",
                "OBX|2|ST|185-9^Ciprofloxacin^LN|1|S||||||F",
            ])
        );
    }
}
