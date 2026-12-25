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

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::ambiguous;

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
