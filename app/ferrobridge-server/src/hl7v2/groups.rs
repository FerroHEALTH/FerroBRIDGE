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

use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};

use super::absent;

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

/// The types of a value that is a text (OBX-2).
const TEXTS: [&str; 3] = ["ST", "TX", "FT"];

/// The values that say how an organism answers an antibiotic, which no other result is about.
// NOTE: HL7 table 0078, the values for microbiology susceptibilities, and the names of the first
// three.
const ANSWERS: [&str; 12] = [
    "S",
    "I",
    "R",
    "MS",
    "VS",
    "NS",
    "SDD",
    "SYN-S",
    "SYN-R",
    "SUSCEPTIBLE",
    "INTERMEDIATE",
    "RESISTANT",
];

/// Whether `value` is one of [`ANSWERS`].
fn is_answer(value: &str) -> bool {
    let value = value.trim();
    ANSWERS.iter().any(|one| one.eq_ignore_ascii_case(value))
}

/// Whether the value of the OBX `line` is of a type that is a code, and none of
/// [`ANSWERS`].
fn has_code(line: &Segment) -> bool {
    let mut values = line.field(5).map_or_default(Field::repetitions).iter();
    line.text(2).is_some_and(|kind| CODES.contains(&kind))
        && !values.any(|value| absent::name_of(value).is_some_and(|name| is_answer(&name)))
}

/// Whether the OBX `line` has a text as its value that is no number and none of
/// [`ANSWERS`].
fn has_words(line: &Segment) -> bool {
    let mut values = line.field(5).map_or_default(Field::repetitions).iter();
    let is_word = |text: String| !absent::is_number(&text) && !is_answer(&text);
    line.text(2).is_some_and(|kind| TEXTS.contains(&kind))
        && values.any(|value| absent::text_of(value).is_some_and(is_word))
}

/// Returns the OBX of `message` at `results`, from one.
fn at<'m>(message: &'m Message, results: &BTreeSet<usize>) -> impl Iterator<Item = &'m Segment> {
    let lines = message.segments().iter().filter(|one| one.id() == "OBX");
    let held = (1_usize..).zip(lines);
    held.filter_map(|(sequence, line)| results.contains(&sequence).then_some(line))
}

/// Whether one of the OBX of `message` at `results`, from one, has a code as its value.
///
/// A code can be what the other results of its order are about, such as the organism of a
/// culture. No specification says so: our own design.
pub(super) fn is_code(message: &Message, results: &BTreeSet<usize>) -> bool {
    at(message, results).any(|line| has_code(line) && line.field(5).is_some_and(Field::is_valued))
}

/// Whether one of the OBX of `message` at `results`, from one, has a text as its value that
/// is no number and says nothing of how an organism answers an antibiotic.
pub(super) fn is_text(message: &Message, results: &BTreeSet<usize>) -> bool {
    at(message, results).any(has_words)
}

/// The placer and the filler number of an order.
type Numbers<'m> = [Option<&'m str>; 2];

/// What an order says it is about.
#[derive(Debug, Default, Clone, Copy)]
struct Parent<'m> {
    /// The code of the parent result (OBR-26).
    code: Option<&'m str>,
    /// The sub-ID of it.
    id: Option<&'m str>,
    /// The numbers of the parent order (OBR-29).
    order: Numbers<'m>,
}

impl<'m> Parent<'m> {
    /// Reads what the OBR `order` says of its parent.
    fn of(order: &'m Segment) -> Self {
        let part = |field, position| {
            let named = order.field(field)?.repetitions().first()?;
            let part = named.component(position)?.subcomponent(1);
            part.filter(|part| !part.is_empty())
        };
        Self {
            code: part(26, 1),
            id: part(26, 2),
            order: [part(29, 1), part(29, 2)],
        }
    }

    /// Whether OBR-29 has one of the `numbers` of an order, in whichever of its two parts.
    fn is_order(&self, numbers: &Numbers<'_>) -> bool {
        let mut named = self.order.iter().flatten();
        named.any(|named| numbers.iter().flatten().any(|number| number == named))
    }
}

/// One OBX as [`with`] reads it.
struct Line<'m> {
    /// Its place among those of the message, from one.
    sequence: usize,
    /// The place of its order among those of the message, from one.
    order: usize,
    /// The code of its test.
    code: Option<&'m str>,
    /// The group its sub-ID is of.
    group: Option<&'m str>,
    /// Whether its value is a code or a text that the others of its group can be about.
    is_word: bool,
    /// What its order is about.
    parent: Parent<'m>,
    /// The other orders of the message that OBR-29 of its order names.
    parents: BTreeSet<usize>,
}

impl Line<'_> {
    /// Whether the order of this one names `other` as its parent result (OBR-26), and no
    /// other order of the message than that of `other` as its parent (OBR-29).
    fn is_about(&self, other: &Self) -> bool {
        let Parent { code, id, .. } = self.parent;
        let group = id.map(group_of);
        let is_named = match (code, group) {
            (Some(_), None) => code == other.code,
            (Some(_), Some(_)) => {
                code == other.code && (other.group.is_none() || group == other.group)
            }
            (None, Some(_)) => other.is_word && group == other.group,
            (None, None) => false,
        };
        // An OBR-29 that names no order of the message says nothing against OBR-26.
        let is_free = self.parents.is_empty() || self.parents.contains(&other.order);
        self.order != other.order && is_named && is_free
    }

    /// Whether this one means something only with `head`: its order is about that, or it
    /// comes after it in its group. When `is_subject` says that the others can be about
    /// `head`, that holds for each one whose place in the message ties it to nothing else
    /// as well.
    fn hangs_on(&self, head: &Self, is_subject: bool) -> bool {
        if self.is_about(head) {
            return true;
        }
        if self.order == head.order {
            let is_after = self.sequence > head.sequence && self.group == head.group;
            let is_grouped = head.is_word && self.group.is_some() && is_after;
            let is_loose = self.group.is_none() || head.group.is_none();
            return is_grouped || (is_subject && is_loose);
        }
        let Parent { code, id, .. } = self.parent;
        let names_none = code.is_none() && id.is_none();
        is_subject && names_none && self.parents.contains(&head.order)
    }
}

/// Returns each OBX of `message`.
fn lines_of(message: &Message) -> Vec<Line<'_>> {
    let orders = message.segments().iter().filter(|one| one.id() == "OBR");
    let orders: Vec<Numbers<'_>> = orders.map(|one| [one.text(2), one.text(3)]).collect();
    let mut lines: Vec<Line<'_>> = Vec::new();
    let (mut order, mut parent, mut parents) = (0_usize, Parent::default(), BTreeSet::new());
    for segment in message.segments() {
        match segment.id() {
            "OBR" => {
                order = order.saturating_add(1);
                parent = Parent::of(segment);
                let named = (1_usize..)
                    .zip(&orders)
                    .filter(|(place, numbers)| *place != order && parent.is_order(numbers));
                parents = named.map(|(place, _)| place).collect();
            }
            "OBX" => lines.push(Line {
                sequence: lines.len().saturating_add(1),
                order,
                code: segment.text(3),
                group: segment.text(4).map(group_of),
                is_word: has_code(segment) || has_words(segment),
                parent,
                parents: parents.clone(),
            }),
            _ => {}
        }
    }
    lines
}

/// Returns the place of each other OBX of `message`, from one, that would read as about
/// another result without the one at `held`.
///
/// These are the orders about it (OBR-26, unless OBR-29 names another order of the message),
/// and those that come after it in its group (OBX-4), when it is a code or a text that they
/// can be about. When `is_subject` says that the others can be about it, they are also the
/// results of its order without a sub-ID, the whole order when it has none itself, and the
/// orders that name its order alone as their parent.
// NOTE: HL7 v2.5.1 §7.4.1.26: "the first OBX with subID N will contain a value identifying the Nth
// microorganism, and each additional OBX with subID N will contain susceptibility values"; §7.4.2.4
// is OBX-4 and §7.4.1.29 OBR-29. What a receiver does with the rest of a group is our own design.
pub(super) fn with(message: &Message, held: &BTreeSet<usize>, is_subject: bool) -> BTreeSet<usize> {
    let lines = lines_of(message);
    let own: Vec<&Line<'_>> = (lines.iter())
        .filter(|line| held.contains(&line.sequence))
        .collect();
    let mut all = held.clone();
    let hanging = lines
        .iter()
        .filter(|line| own.iter().any(|head| line.hangs_on(head, is_subject)));
    all.extend(hanging.map(|line| line.sequence));
    loop {
        let of: Vec<&Line<'_>> = (lines.iter())
            .filter(|line| all.contains(&line.sequence))
            .collect();
        let more: Vec<usize> = (lines.iter())
            .filter(|line| !all.contains(&line.sequence))
            .filter(|line| of.iter().any(|other| line.is_about(other)))
            .map(|line| line.sequence)
            .collect();
        if more.is_empty() {
            break;
        }
        all.extend(more);
    }
    all.difference(held).copied().collect()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::Message;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{ambiguous, is_code, is_text, with};

    /// What is held back with the OBX `held` of `segments`, which can be what the others are
    /// about when it `is_subject`.
    fn beside(held: usize, is_subject: bool, segments: &[&str]) -> Vec<usize> {
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\r{}\r", segments.join("\r"));
        let lexed = lex(&text, Charset::Ascii).expect("the message lexes");
        let held = BTreeSet::from([held]);
        let beside = with(&lexed.message, &held, is_subject);
        beside.into_iter().collect()
    }

    /// What is held back with the first OBX of `segments`, which can be what the others are
    /// about.
    fn beside_the_first(segments: &[&str]) -> Vec<usize> {
        beside(1, true, segments)
    }

    #[test]
    fn an_antibiogram_goes_with_its_organism() {
        let organism = |id: &str| format!("OBX|1|CWE|600-7^Organism^LN|{id}|A^Synthetic^L||||||F");
        let oxacillin = |id: &str| format!("OBX|2|ST|6932-8^Oxacillin^LN|{id}|R||||||F");
        let count = "OBX|3|NM|6690-2^Count^LN|2|9||||||F";
        let loose = "OBX|3|NM|6690-2^Count^LN||9||||||F";
        let order = "OBR|1|P|F|600-7^Culture^LN";
        let child = |parent: &str| format!("OBR|2|P|F2|18769-0^Panel^LN{}{parent}", "|".repeat(22));
        assert_eq!(
            vec![2],
            beside_the_first(&[order, &organism("1"), &oxacillin("1.1"), count]),
            "one group"
        );
        assert_eq!(
            vec![2, 3],
            beside_the_first(&[order, &organism("1"), &oxacillin(""), loose, count]),
            "those of its order that name no group, and none of another"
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

    // HL7 v2.5.1 §7.4.1.29 has a child order name its parent order, and §7.4.1.26 has the parent
    // result identified by that number together with OBR-26.
    #[test]
    fn an_order_about_an_order_goes_with_the_organism_of_that_one() {
        let bottle = |place: usize, number: &str| format!("OBR|{place}||{number}|600-7^Culture^LN");
        let (one, other) = (bottle(1, "A-1"), bottle(2, "B-1"));
        let organism = "OBX|1|CWE|600-7^Organism^LN|1|A^Synthetic^L||||||F";
        let oxacillin = "OBX|1|ST|6932-8^Oxacillin^LN||R||||||F";
        for (parent, order, expected) in [
            ("", "^A-1", vec![3]),
            ("", "A-1", vec![3]),
            ("", "^B-1", Vec::new()),
            ("", "", Vec::new()),
            ("600-7^1", "^A-1&LAB", vec![3]),
            ("600-7^1", "^B-1", Vec::new()),
        ] {
            let child = format!(
                "OBR|3||C-1|18769-0^Panel^LN{}{parent}|||{order}",
                "|".repeat(22)
            );
            let message = [&one, organism, &other, organism, &child, oxacillin];
            assert_eq!(expected, beside_the_first(&message), "{parent} of {order}");
        }
        let child = format!("OBR|3||C-1|18769-0^Panel^LN{}|||^A-1", "|".repeat(22));
        let message = [&one, organism, &child, oxacillin];
        assert_eq!(
            Vec::<usize>::new(),
            beside(1, false, &message),
            "a text over nothing"
        );
    }

    // The numbers of a de-identified sample: OBR-29 is not that of the culture as OBR-3 has it.
    #[test]
    fn a_parent_order_that_is_not_in_the_message_frees_no_antibiogram() {
        let parent = "600-7&&LN^1^ENTRAFVRE|||^21:AA:B0029251Sm12776123&RML";
        let child = format!("OBR|2||C-1|18769-0^Panel^LN{}{parent}", "|".repeat(22));
        let message = [
            "OBR|1||21:AA:B0029251S.1^M12776123.1|600-7^Culture^LN",
            "OBX|1||600-7^Organism^LN|1.1|||||||F",
            "OBX|2|CWE|600-7^Organism^LN|1|A^Synthetic organism^L||||||F",
            &child,
            "OBX|1|ST|6932-8^Oxacillin^LN|1|R||||||F",
        ];
        assert_eq!(vec![3], beside(2, true, &message));
    }

    #[test]
    fn an_organism_takes_what_comes_after_it_in_its_group() {
        let line = |kind: &str, code: &str, value: &str| {
            format!("OBX|1|{kind}|{code}^Synthetic^L|1|{value}||||||F")
        };
        let (stain, organism) = (
            line("ST", "GRAM", "cocci"),
            line("CWE", "ORG", "A^Synthetic^L"),
        );
        let (oxacillin, order) = (line("ST", "OXA", "R"), "OBR|1||F-1|600-7^Culture^LN");
        let child = format!("OBR|2||C-1|18769-0^Panel^LN{}^1", "|".repeat(22));
        let other = "OBX|1|ST|VAN^Synthetic^L||S||||||F";
        let message = [order, &stain, &organism, &oxacillin, &child, other];
        for (held, is_subject, expected) in [
            (1, true, vec![2, 3, 4]),
            (2, true, vec![3, 4]),
            (3, false, Vec::new()),
        ] {
            assert_eq!(expected, beside(held, is_subject, &message), "OBX {held}");
        }
    }

    // HL7 v2.5.1 §7.4.1.26: the first of a group is what the others of it are about.
    #[test]
    fn a_number_and_the_answer_to_an_antibiotic_take_nobody_along() {
        let line = |kind: &str, code: &str, value: &str| {
            format!("OBX|1|{kind}|{code}^Synthetic^L|1|{value}||||||F")
        };
        let order = "OBR|1||F-1|PANEL^Panel^L";
        let results = |first: &str| {
            let (second, third) = (line("ST", "OXA", "R"), line("ST", "VAN", "S"));
            [2, 1].map(|held| beside(held, held == 1, &[order, first, &second, &third]))
        };
        for (kind, value) in [("CWE", "A^Synthetic^L"), ("ST", "Synthetic organism")] {
            let of = results(&line(kind, "ORG", value));
            assert_eq!([vec![], vec![2, 3]], of, "{kind}");
        }
        for (kind, value) in [
            ("NM", "5.4"),
            ("ST", "< 5.4 mmol/L"),
            ("ST", "SYN-S"),
            ("CWE", "R^Resistant^HL70078"),
        ] {
            let of = results(&line(kind, "K", value));
            assert_eq!(
                [Vec::<usize>::new(), Vec::new()],
                of,
                "{kind}: one sub-ID on every result of an order"
            );
        }
    }

    /// Every message under `directory`, in no order.
    fn samples(directory: &Path) -> Vec<PathBuf> {
        let (mut found, mut pending) = (Vec::new(), vec![directory.to_path_buf()]);
        while let Some(next) = pending.pop() {
            for entry in std::fs::read_dir(&next).expect("the directory is read") {
                let path = entry.expect("the entry is read").path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|end| end == "hl7") {
                    found.push(path);
                }
            }
        }
        found
    }

    /// What goes along with each OBX of `message` that has a code or words.
    fn along(message: &Message) -> BTreeMap<usize, BTreeSet<usize>> {
        let results = message.segments().iter().filter(|one| one.id() == "OBX");
        let held = (1..=results.count()).map(|place| BTreeSet::from([place]));
        let held = held.filter(|held| is_code(message, held) || is_text(message, held));
        let with = held.map(|held| {
            (
                held.first().copied().unwrap_or(0),
                with(message, &held, true),
            )
        });
        with.filter(|(_, with)| !with.is_empty()).collect()
    }

    /// Reads one line of the list of what goes along: `2:21-26,28` for each result.
    fn listed(line: &str) -> (String, BTreeMap<usize, BTreeSet<usize>>) {
        let place = |text: &str| text.parse::<usize>().expect("a place");
        let mut parts = line.split('\t');
        let name = parts.next().unwrap_or_default().to_owned();
        let results = parts.map(|part| {
            let (held, with) = part.split_once(':').expect("a result and the others");
            let with = with.split(',').flat_map(|range| {
                let (first, last) = range.split_once('-').unwrap_or((range, range));
                place(first)..=place(last)
            });
            (place(held), with.collect())
        });
        (name, results.collect())
    }

    #[test]
    fn the_sample_messages_hold_back_what_the_list_says() {
        let list = include_str!("../../tests/fixtures/hl7v2/goes-along.tsv").lines();
        let expected: BTreeMap<_, _> = (list.filter(|line| !line.starts_with('#')))
            .map(listed)
            .collect();
        let root = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/ferrobridge-hl7v2/vendor"
        );
        let mut found = BTreeMap::new();
        for path in samples(Path::new(root)) {
            let bytes = std::fs::read(&path).expect("the message is read");
            let text = String::from_utf8_lossy(&bytes).replace('\n', "\r");
            let lines: Vec<&str> = text.split('\r').filter(|line| !line.is_empty()).collect();
            // What is no message, such as a batch, is not of this list.
            let Ok(lexed) = lex(&lines.join("\r"), Charset::Utf8) else {
                continue;
            };
            let with = along(&lexed.message);
            if !with.is_empty() {
                let name = path.strip_prefix(root).expect("it is under the root");
                found.insert(name.to_string_lossy().into_owned(), with);
            }
        }
        let names = |of: &BTreeMap<String, _>| of.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(&expected), names(&found));
        for (name, with) in &expected {
            assert_eq!(Some(with), found.get(name), "{name}");
        }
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
/// Returns the place of each other OBX of `message`, from one, that would read as about
/// another result without the one at `held`.
///
/// These are the orders about it (OBR-26, with OBR-29 when it is filled), and its group
/// (OBX-4) when it is the first of that and a code or a text that is no number. When
/// `is_subject` says that the others can be about it, they are also the results of its
/// order without a sub-ID, the whole order when it has none itself, and the orders that
/// name its order alone as their parent.
// NOTE: HL7 v2.5.1 §7.4.1.26: "the first OBX with subID N will contain a value identifying the Nth
// microorganism, and each additional OBX with subID N will contain susceptibility values"; §7.4.2.4
// is OBX-4 and §7.4.1.29 OBR-29. What a receiver does with the rest of a group is our own design.
pub(super) fn with(message: &Message, held: &BTreeSet<usize>, is_subject: bool) -> BTreeSet<usize> {
    let lines = lines_of(message);
    let own: Vec<&Line<'_>> = (lines.iter())
        .filter(|line| held.contains(&line.sequence))
        .collect();
    let mut all = held.clone();
    let hanging = lines
        .iter()
        .filter(|line| own.iter().any(|head| line.hangs_on(head, is_subject)));
    all.extend(hanging.map(|line| line.sequence));
    loop {
        let of: Vec<&Line<'_>> = (lines.iter())
            .filter(|line| all.contains(&line.sequence))
            .collect();
        let more: Vec<usize> = (lines.iter())
            .filter(|line| !all.contains(&line.sequence))
            .filter(|line| of.iter().any(|other| line.is_about(other)))
            .map(|line| line.sequence)
            .collect();
        if more.is_empty() {
            break;
        }
        all.extend(more);
    }
    all.difference(held).copied().collect()
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{ambiguous, with};

    /// What is held back with the OBX `held` of `segments`, which can be what the others are
    /// about when it `is_subject`.
    fn beside(held: usize, is_subject: bool, segments: &[&str]) -> Vec<usize> {
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\r{}\r", segments.join("\r"));
        let lexed = lex(&text, Charset::Ascii).expect("the message lexes");
        let held = std::collections::BTreeSet::from([held]);
        let beside = with(&lexed.message, &held, is_subject);
        beside.into_iter().collect()
    }

    /// What is held back with the first OBX of `segments`, which can be what the others are
    /// about.
    fn beside_the_first(segments: &[&str]) -> Vec<usize> {
        beside(1, true, segments)
    }

    #[test]
    fn an_antibiogram_goes_with_its_organism() {
        let organism = |id: &str| format!("OBX|1|CWE|600-7^Organism^LN|{id}|A^Synthetic^L||||||F");
        let oxacillin = |id: &str| format!("OBX|2|ST|6932-8^Oxacillin^LN|{id}|R||||||F");
        let count = "OBX|3|NM|6690-2^Count^LN|2|9||||||F";
        let loose = "OBX|3|NM|6690-2^Count^LN||9||||||F";
        let order = "OBR|1|P|F|600-7^Culture^LN";
        let child = |parent: &str| format!("OBR|2|P|F2|18769-0^Panel^LN{}{parent}", "|".repeat(22));
        assert_eq!(
            vec![2],
            beside_the_first(&[order, &organism("1"), &oxacillin("1.1"), count]),
            "one group"
        );
        assert_eq!(
            vec![2, 3],
            beside_the_first(&[order, &organism("1"), &oxacillin(""), loose, count]),
            "those of its order that name no group, and none of another"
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

    // HL7 v2.5.1 §7.4.1.29 has a child order name its parent order, and §7.4.1.26 has the parent
    // result identified by that number together with OBR-26.
    #[test]
    fn an_order_about_an_order_goes_with_the_organism_of_that_one() {
        let bottle = |place: usize, number: &str| format!("OBR|{place}||{number}|600-7^Culture^LN");
        let (one, other) = (bottle(1, "A-1"), bottle(2, "B-1"));
        let organism = "OBX|1|CWE|600-7^Organism^LN|1|A^Synthetic^L||||||F";
        let oxacillin = "OBX|1|ST|6932-8^Oxacillin^LN||R||||||F";
        for (parent, order, expected) in [
            ("", "^A-1", vec![3]),
            ("", "A-1", vec![3]),
            ("", "^B-1", Vec::new()),
            ("", "", Vec::new()),
            ("600-7^1", "^A-1&LAB", vec![3]),
            ("600-7^1", "^B-1", Vec::new()),
        ] {
            let child = format!(
                "OBR|3||C-1|18769-0^Panel^LN{}{parent}|||{order}",
                "|".repeat(22)
            );
            let message = [&one, organism, &other, organism, &child, oxacillin];
            assert_eq!(expected, beside_the_first(&message), "{parent} of {order}");
        }
        let child = format!("OBR|3||C-1|18769-0^Panel^LN{}|||^A-1", "|".repeat(22));
        let message = [&one, organism, &child, oxacillin];
        assert_eq!(
            Vec::<usize>::new(),
            beside(1, false, &message),
            "a text over nothing"
        );
    }

    // HL7 v2.5.1 §7.4.1.26: the first of a group is what the others of it are about.
    #[test]
    fn a_group_goes_with_its_first_result_alone_when_that_is_no_number() {
        let line = |kind: &str, code: &str, value: &str| {
            format!("OBX|1|{kind}|{code}^Synthetic^L|1|{value}||||||F")
        };
        let order = "OBR|1||F-1|PANEL^Panel^L";
        let results = |first: &str| {
            let (second, third) = (line("ST", "OXA", "R"), line("ST", "VAN", "S"));
            [2, 1].map(|held| beside(held, true, &[order, first, &second, &third]))
        };
        for (kind, value) in [("CWE", "A^Synthetic^L"), ("ST", "Synthetic organism")] {
            let of = results(&line(kind, "ORG", value));
            assert_eq!([vec![], vec![2, 3]], of, "{kind}");
        }
        for (kind, value) in [("NM", "5.4"), ("ST", "< 5.4 mmol/L")] {
            let of = results(&line(kind, "K", value));
            assert_eq!(
                [Vec::<usize>::new(), Vec::new()],
                of,
                "{kind}: one sub-ID on every result of an order"
            );
        }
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
