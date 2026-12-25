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

/// Returns where `message` first has a result that could be taken for that of
/// another group: the sub-id of an OBX, or the parent result of an OBR.
#[must_use]
pub fn ambiguous(message: &Message) -> Option<Location> {
    let mut orders: Vec<Order<'_>> = Vec::new();
    let mut results = Vec::new();
    for segment in message.segments() {
        match segment.id() {
            "OBR" => orders.push(Order {
                parent: segment.field(26).map_or_default(Field::written),
                sequence: orders.len().saturating_add(1),
                ..Order::default()
            }),
            "OBX" => {
                let test = segment.field(3).map_or_default(Field::written);
                results.push((orders.len(), test));
                if let Some(order) = orders.last_mut() {
                    match segment.text(4) {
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
            let tests = order.tests();
            children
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
