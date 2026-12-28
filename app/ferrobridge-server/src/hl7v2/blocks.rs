// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which results of a culture stand together: each organism with its own antibiotics.
//!
//! HL7 v2.5.1 §7.5.5.1 gives each organism an OBX-4 of its own, "the corresponding
//! observation sub-ID never changes", and "the observation ID will be identical for all
//! organisms reported". An antibiotic stands with an organism only when all of that holds
//! for the whole order. In any other order that can be of several organisms, and in an
//! order about a parent result (OBR-26, §7.4.1.26), each result says that nobody told
//! which organism it is of. The place of a segment is used to doubt and never to join.
//!
//! No specification says when a receiver may join two results: our own design (#3228).

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::lines::Lines;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};

use super::correction::read::{identifier, written};
use super::groups::{group_of, has_code, has_words, is_repeated};
use super::said::component;
use super::{origin, unsaid};

/// What opens the words beside a result that can be of several organisms.
const SEVERAL: &str = "FerroBRIDGE: this report may hold results of more than one organism";

/// What opens the words beside a result of an order about a parent result.
const OF_A_PARENT: &str = "FerroBRIDGE: result for ";

/// What opens the words that number an organism, by which an antibiogram in an order of its
/// own names it.
const NUMBERED: &str = "FerroBRIDGE: sent with the sub-ID ";

/// The words beside a result whose organism the laboratory took back.
pub(crate) const TAKEN_BACK: &str = "FerroBRIDGE: the laboratory took back the organism that this result was reported with, so nobody says which organism it is of. Ask the laboratory before you choose an antibiotic.";

/// Whether `line`, of the comment of a result, says that its organism is not known.
pub(crate) fn is_of_no_organism(line: &str) -> bool {
    line.starts_with(SEVERAL) || line.starts_with(OF_A_PARENT) || line == TAKEN_BACK
}

/// Whether `line`, of the comment of a result, gives the sub-ID it was sent with.
pub(crate) fn is_number(line: &str) -> bool {
    line.starts_with(NUMBERED)
}

/// Returns what a reader is told of an organism with the sub-ID `id`.
pub(crate) fn words_of_number(id: &str) -> String {
    format!("{NUMBERED}{id}.")
}

/// Where a result stands in the report of its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Placed {
    /// The sub-ID of its group, empty for the results without one.
    pub(super) group: String,
    /// Whether the group is that of one organism, which is known for certain.
    pub(super) is_sure: bool,
    /// Whether it is the organism the others of its group are about.
    pub(super) is_head: bool,
}

/// What a message says of the results that stand together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Blocks {
    /// The block of each OBX that stands in one, by its place in the message, from one.
    pub(super) placed: BTreeMap<usize, Placed>,
    /// The order of each OBX that stands in a block, by its place in the message, from one.
    pub(super) orders: BTreeMap<usize, usize>,
    /// What a reader of the record is told of an OBX whose organism nobody named.
    pub(super) words: BTreeMap<usize, String>,
    /// The sub-ID of each OBX that is one organism of several, by which the order of an
    /// antibiogram can name it (OBR-26).
    pub(super) numbers: BTreeMap<usize, String>,
    /// The place of each result that is of an organism by its sub-ID alone, with that of the
    /// first one of its order.
    pub(super) late: BTreeMap<usize, usize>,
    /// The place of each OBR whose results do not all say which organism they are of.
    pub(super) unsaid: BTreeSet<usize>,
    /// The place of each OBR of them that names a parent result (OBR-26).
    pub(super) children: BTreeSet<usize>,
}

/// One OBX of an order.
struct Line<'m> {
    /// Its place among the OBX of the message, from one.
    sequence: usize,
    /// The segment.
    segment: &'m Segment,
    /// Its test (OBX-3).
    test: String,
    /// The group its sub-ID (OBX-4) is of.
    group: Option<&'m str>,
    /// Whether it is a further line of the text before it, which is one result with that.
    is_further: bool,
}

impl Line<'_> {
    /// Whether it can be what the others are about: a code or words, with no answer to an
    /// antibiotic beside it.
    fn is_subject(&self) -> bool {
        let is_valued = self.segment.field(5).is_some_and(Field::is_valued);
        is_valued
            && (has_code(self.segment) || has_words(self.segment))
            && !unsaid::answers(self.segment)
    }

    /// Whether it judges an antibiotic or is a number, which another result can be about.
    fn is_measure(&self) -> bool {
        unsaid::answers(self.segment) || matches!(self.segment.text(2), Some("NM" | "SN"))
    }
}

/// One OBR with its results that are not taken back.
struct Order<'m> {
    /// Its place among the OBR of the message, from one.
    sequence: usize,
    /// The segment.
    segment: &'m Segment,
    /// Its results.
    lines: Vec<Line<'m>>,
}

/// The groups of an order, by their sub-ID.
type Groups<'o, 'm> = BTreeMap<&'m str, Vec<&'o Line<'m>>>;

/// Whether the first of `group` is what the others are about, and no test stands in it twice. The
/// lines of one text are one result, but those of the first can each name an organism.
fn is_clear(group: &[&Line<'_>]) -> bool {
    let first = group.first().map(|line| line.test.as_str());
    let results =
        (group.iter()).filter(|line| !line.is_further || Some(line.test.as_str()) == first);
    let results: Vec<&str> = results.map(|line| line.test.as_str()).collect();
    let tests: BTreeSet<&str> = results.iter().copied().collect();
    tests.len() == results.len() && group.first().is_some_and(|first| first.is_subject())
}

impl<'m> Order<'m> {
    /// Returns its groups, without the results that have no sub-ID.
    fn groups(&self) -> Groups<'_, 'm> {
        let mut groups = Groups::new();
        for line in &self.lines {
            if let Some(group) = line.group {
                groups.entry(group).or_default().push(line);
            }
        }
        groups
    }

    /// Whether one of its results answers an antibiotic.
    fn has_answers(&self) -> bool {
        self.lines.iter().any(|line| unsaid::answers(line.segment))
    }

    /// Returns the sub-ID of each group that is one organism for certain, empty when one
    /// group of the order leaves a doubt or no result is about another.
    fn organisms(&self) -> BTreeSet<&'m str> {
        let groups = self.groups();
        let mut full = groups.values().filter(|group| group.len() > 1);
        let Some(test) = full.next().and_then(|group| group.first()) else {
            return BTreeSet::new();
        };
        let is_alike = |group: &&Vec<&Line<'_>>| {
            is_clear(group) && group.first().is_some_and(|first| first.test == test.test)
        };
        let are_sure = groups
            .values()
            .filter(|group| group.len() > 1)
            .all(|group| is_alike(&group));
        let sure: BTreeSet<&str> = groups
            .iter()
            .filter(|(_, group)| is_alike(group))
            .map(|(id, _)| *id)
            .collect();
        // One sub-ID on every result of an order, such as those of a urine, ties nothing.
        if are_sure && (sure.len() > 1 || self.has_answers()) {
            sure
        } else {
            BTreeSet::new()
        }
    }

    /// Whether its results, no group of which is one organism for certain, can be of several.
    fn is_doubtful(&self, groups: &Groups<'_, 'm>) -> bool {
        let tests: Vec<BTreeSet<&str>> = groups
            .values()
            .map(|group| group.iter().map(|line| line.test.as_str()).collect())
            .collect();
        let is_full = groups.values().any(|group| group.len() > 1);
        let lines = self.lines.iter().map(|line| (line.sequence, line.segment));
        is_repeated(&tests) || (is_full && self.has_answers()) || unsaid::is_of_several(lines)
    }

    /// Adds what it says to `blocks`.
    fn place(&self, blocks: &mut Blocks, named: &BTreeSet<[&str; 2]>) {
        let organisms = self.organisms();
        let groups = self.groups();
        for (id, group) in groups.iter().filter(|(id, _)| organisms.contains(*id)) {
            for (index, line) in group.iter().enumerate() {
                let placed = Placed {
                    group: (*id).to_owned(),
                    is_sure: true,
                    is_head: index == 0,
                };
                blocks.placed.insert(line.sequence, placed);
                blocks.orders.insert(line.sequence, self.sequence);
            }
        }
        let is_doubtful = organisms.is_empty() && self.is_doubtful(&groups);
        let first = if is_doubtful {
            self.lines.iter().find(|line| line.is_subject())
        } else {
            let mut lines = self.lines.iter();
            lines.find(|line| line.group.is_some_and(|group| organisms.contains(group)))
        };
        let first = first.map_or(0, |line| line.sequence);
        for line in &self.lines {
            let is_loose = line.group.is_none() && line.sequence > first;
            // Beside one organism a remark without a sub-ID is one on the report.
            let is_open = is_loose && (organisms.len() > 1 || line.is_measure());
            let is_untied = if is_doubtful {
                line.group.is_some() || line.sequence >= first
            } else {
                !organisms.is_empty() && is_open
            };
            if is_untied {
                let group = line.group.unwrap_or_default().to_owned();
                let placed = Placed {
                    group,
                    is_sure: false,
                    is_head: false,
                };
                blocks
                    .words
                    .insert(line.sequence, words_of(written(line.segment, 4)));
                blocks.placed.insert(line.sequence, placed);
                blocks.orders.insert(line.sequence, self.sequence);
                // An antibiogram alone names its organism by the sub-ID the laboratory gave it before.
                if groups.len() != 1 || self.lines.iter().any(Line::is_subject) {
                    blocks.unsaid.insert(self.sequence);
                }
            }
        }
        let parent = written(self.segment, 26);
        if !parent.is_empty() && self.has_answers() {
            let words = words_of_child(self.segment);
            let lines = self.lines.iter();
            blocks
                .words
                .extend(lines.map(|line| (line.sequence, words.clone())));
            blocks.unsaid.insert(self.sequence);
            blocks.children.insert(self.sequence);
        }
        if organisms.is_empty() && self.has_answers() {
            self.gather(blocks);
        }
        self.number(blocks, named);
    }

    /// Adds to `blocks` the antibiotics that come with a sub-ID and without their organism, and
    /// what stands in a block with them. One event of the record may hold them all, which has
    /// one time.
    fn gather(&self, blocks: &mut Blocks) {
        let with_id = self.lines.iter().filter(|line| line.group.is_some());
        let late = with_id.filter(|line| {
            unsaid::answers(line.segment) || blocks.placed.contains_key(&line.sequence)
        });
        let late: Vec<usize> = late.map(|line| line.sequence).collect();
        if let Some(first) = late.first() {
            blocks
                .late
                .extend(late.iter().map(|place| (*place, *first)));
        }
    }

    /// Adds to `blocks` the sub-ID of each organism, and of each code or name whose test stands
    /// under two of them. One whose words give its sub-ID already has no other. The lines of a
    /// text are numbered as well, so a text is an organism only when `parents`, the test and
    /// the sub-ID of each parent result the message names, hold one of its test.
    // NOTE: HL7 v2.5.1 §7.4.1.26 names the parent result by its sub-ID (OBR-26.2).
    fn number(&self, blocks: &mut Blocks, parents: &BTreeSet<[&str; 2]>) {
        let mut named: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let subjects = self.lines.iter().filter(|line| line.is_subject());
        let subjects: Vec<(&Line<'_>, &str)> = subjects
            .filter_map(|line| Some((line, line.group?)))
            .collect();
        for (line, group) in &subjects {
            named.entry(&line.test).or_default().insert(group);
        }
        for (line, _) in subjects {
            let placed = blocks.placed.get(&line.sequence);
            let test = component(line.segment, 3, 1);
            let is_text = is_long_text(line.segment)
                && !parents.iter().any(|[parent, _]| Some(*parent) == test);
            let is_one_of = !is_text && named.get(&*line.test).is_some_and(|ids| ids.len() > 1);
            let is_organism = placed.is_some_and(|placed| placed.is_head) || is_one_of;
            if is_organism && !blocks.words.contains_key(&line.sequence) {
                let id = written(line.segment, 4).to_owned();
                blocks.numbers.insert(line.sequence, id);
            }
        }
    }
}

/// Whether the value of the OBX `result` is of a type whose lines a laboratory numbers.
pub(super) fn is_long_text(result: &Segment) -> bool {
    matches!(result.text(2), Some("TX" | "FT"))
}

/// Returns what a reader is told of a result with the sub-ID `id`, empty for none.
pub(super) fn words_of(id: &str) -> String {
    let sub = if id.is_empty() {
        String::from("without a sub-ID")
    } else {
        format!("with the sub-ID {id}")
    };
    format!(
        "{SEVERAL}, and the laboratory did not say which one this result is of (sent {sub}). Ask the laboratory before you choose an antibiotic."
    )
}

/// Returns what a reader is told of each result of `order`, which names a parent result.
fn words_of_child(order: &Segment) -> String {
    let part = |field: usize, position: usize| {
        let named = order.field(field)?.repetitions().first()?;
        let part = named.component(position)?.subcomponent(1)?;
        (!part.is_empty()).then(|| part.to_owned())
    };
    let organism = part(26, 2).map_or_else(
        || String::from("the parent result"),
        |id| format!("the organism sent with the sub-ID {id}"),
    );
    let of = part(29, 2).or_else(|| part(29, 1));
    let of = of.map_or_else(
        || String::from("another order"),
        |number| format!("order {number}"),
    );
    let name = part(26, 3).map_or_else(
        || String::from("The message does not name the organism."),
        |name| format!("The laboratory wrote with it: {name}."),
    );
    format!("{OF_A_PARENT}{organism} of {of}. {name}")
}

impl Blocks {
    /// Reads what `message` says of the results that stand together.
    pub(super) fn of(message: &Message) -> Self {
        let segments = message.segments();
        let mut blocks = Self::default();
        if !origin::carries_results(message) || segments.iter().any(|one| one.id() == "TXA") {
            return blocks;
        }
        let further = Lines::of(message).further();
        let mut orders: Vec<Order<'_>> = Vec::new();
        let mut sequence = 0_usize;
        for segment in segments {
            match segment.id() {
                "OBR" => orders.push(Order {
                    sequence: orders.len().saturating_add(1),
                    segment,
                    lines: Vec::new(),
                }),
                "OBX" => {
                    sequence = sequence.saturating_add(1);
                    let is_gone = matches!(segment.text(11), Some("D" | "W"));
                    if let Some(order) = orders.last_mut().filter(|_| !is_gone) {
                        order.lines.push(Line {
                            sequence,
                            segment,
                            test: identifier(segment, 3),
                            group: segment.text(4).map(group_of),
                            is_further: further.contains_key(&sequence),
                        });
                    }
                }
                _ => {}
            }
        }
        let parents = orders.iter().filter_map(|order| {
            let part = |position| component(order.segment, 26, position);
            Some([part(1)?, part(2)?])
        });
        let parents = parents.collect();
        for order in &orders {
            order.place(&mut blocks, &parents);
        }
        blocks
    }

    /// Returns the place of each OBX that stands in one event with others, with that of the
    /// first of them.
    pub(super) fn firsts(&self) -> Vec<(usize, usize)> {
        let mut firsts: BTreeMap<(Option<&usize>, &str, bool), usize> = BTreeMap::new();
        let placed = self.placed.iter();
        let late = self.late.iter().map(|(place, first)| (*place, *first));
        placed
            .filter(|(place, _)| !self.late.contains_key(place))
            .map(|(place, one)| {
                let key = (self.orders.get(place), one.group.as_str(), one.is_sure);
                (*place, *firsts.entry(key).or_insert(*place))
            })
            .chain(late)
            .collect()
    }

    /// Whether the record shows what the field `at` groups: the OBX stands in a block, or the
    /// results of the OBR say which parent result they are of.
    pub(super) fn holds(&self, at: &Location) -> bool {
        let mut results = self
            .placed
            .keys()
            .map(|place| Location::segment("OBX", *place));
        let mut orders = self
            .children
            .iter()
            .map(|place| Location::segment("OBR", *place));
        results.any(|one| one.with_field(4) == *at) || orders.any(|one| one.with_field(26) == *at)
    }

    /// Whether every result stands in the report itself, and nothing is said of one.
    pub(super) fn is_empty(&self) -> bool {
        self.placed.is_empty() && self.words.is_empty() && self.numbers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{Blocks, is_number, is_of_no_organism, words_of_number};

    /// The order of a culture.
    const CULTURE: &str = "OBR|1|P|F|600-7^Culture^LN";

    /// What a message of `segments` says.
    fn read(segments: &[&str]) -> Blocks {
        let head = "MSH|^~\\&|LAB|NORTHLAB|||20260925||ORU^R01|1|P|2.5.1";
        let text = format!("{head}\r{}\r", segments.join("\r"));
        let lexed = lex(&text, Charset::Ascii).expect("the message lexes");
        Blocks::of(&lexed.message)
    }

    /// Each organism with the others of its block, and the results nobody tied to one.
    fn found(segments: &[&str]) -> (Vec<Vec<usize>>, Vec<usize>) {
        let blocks = read(segments);
        let sure = blocks.placed.iter().filter(|(_, one)| one.is_sure);
        let groups: BTreeSet<&str> = sure.clone().map(|(_, one)| one.group.as_str()).collect();
        let of = |group: &str| {
            let its = sure.clone().filter(|(_, one)| one.group == group);
            its.map(|(place, _)| *place).collect()
        };
        let groups = groups.into_iter().map(of).collect();
        (groups, blocks.words.keys().copied().collect())
    }

    /// The organism `name` with the sub-ID `id`.
    fn organism(id: &str, name: &str) -> String {
        format!("OBX|1|CWE|600-7^Organism^LN|{id}|{name}^Synthetic {name}^L||||||F")
    }

    /// The `answer` to the antibiotic `code` with the sub-ID `id`.
    fn answer(id: &str, code: &str, answer: &str) -> String {
        format!("OBX|1|ST|{code}^Synthetic^LN|{id}|{answer}||||||F")
    }

    /// A comment of two lines (OBX-3 and OBX-4 the same) leaves its organism certain. Two lines of
    /// the organism itself can be two organisms.
    #[test]
    fn the_lines_of_a_comment_leave_no_doubt_and_those_of_an_organism_do() {
        let line = |test: &str, text: &str| format!("OBX|1|FT|{test}^Synthetic^LN|1|{text}||||||F");
        let (one, two) = (
            line("8251-1", "a first line"),
            line("8251-1", "a second line"),
        );
        let (s, other) = (answer("1", "185-9", "S"), organism("2", "B"));
        let r = answer("2", "185-9", "R");
        let (groups, open) = found(&[CULTURE, &organism("1", "A"), &one, &two, &s, &other, &r]);
        assert_eq!(vec![vec![1, 2, 3, 4], vec![5, 6]], groups);
        assert_eq!(0, open.len(), "{open:?}");

        let (one, two) = (line("600-7", "Synthetic A"), line("600-7", "Synthetic B"));
        let (groups, open) = found(&[CULTURE, &one, &two, &s]);
        assert_eq!(0, groups.len(), "{groups:?}");
        assert_eq!(vec![1, 2, 3], open);
    }

    #[test]
    fn a_bottle_as_the_group_joins_no_antibiotic() {
        let bottle = |id: &str, name: &str| format!("OBX|1|ST|BOTTLE^Bottle^L|{id}|{name}||||||F");
        let (groups, open) = found(&[
            CULTURE,
            &bottle("1", "Aerobic"),
            &organism("1", "A"),
            &organism("1", "B"),
            &answer("1", "185-9", "S"),
            &answer("1", "185-9", "R"),
        ]);
        assert_eq!((Vec::new(), vec![1, 2, 3, 4, 5]), (groups, open));
    }

    #[test]
    fn a_stain_and_an_organism_as_heads_join_no_antibiotic() {
        let stain = "OBX|1|ST|664-3^Gram stain^LN|1|cocci||||||F";
        let (groups, open) = found(&[
            CULTURE,
            stain,
            &answer("1", "185-9", "S"),
            &organism("2", "B"),
            &answer("2", "185-9", "R"),
        ]);
        assert_eq!((Vec::new(), vec![1, 2, 3, 4]), (groups, open));
    }

    #[test]
    fn different_heads_with_different_antibiotics_join_none() {
        let stain = "OBX|1|ST|664-3^Gram stain^LN|1|cocci||||||F";
        let (its, other) = (answer("1", "185-9", "S"), answer("2", "6932-8", "R"));
        let message = [CULTURE, stain, &its, &organism("2", "B"), &other];
        assert_eq!((Vec::new(), vec![1, 2, 3, 4]), found(&message));
    }

    #[test]
    fn what_has_no_sub_id_beside_two_organisms_is_of_neither() {
        let (groups, open) = found(&[
            CULTURE,
            "OBX|1|ST|664-3^Gram stain^LN||cocci||||||F",
            &organism("1", "A"),
            &answer("1", "185-9", "S"),
            &organism("2", "B"),
            &answer("2", "185-9", "R"),
            "OBX|1|SN|6932-8^Oxacillin^LN||<=^0.25|ug/mL|||||F",
            "OBX|1|ST|ESBL^ESBL^L||positive||||||F",
        ]);
        assert_eq!(vec![vec![2, 3], vec![4, 5]], groups);
        assert_eq!(vec![6, 7], open);
    }

    #[test]
    fn each_organism_has_its_own_antibiotics() {
        for ids in [
            ["1", "1", "2", "2"],
            ["1.1", "1.2", "2.1", "2.2"],
            ["1a", "1b", "2a", "2b"],
        ] {
            let [one, its, other, second] = ids;
            let (groups, open) = found(&[
                CULTURE,
                &organism(one, "A"),
                &answer(its, "185-9", "S"),
                &organism(other, "A"),
                &answer(second, "185-9", "R"),
            ]);
            assert_eq!(
                (vec![vec![1, 2], vec![3, 4]], Vec::new()),
                (groups, open),
                "{ids:?}"
            );
        }
    }

    #[test]
    fn an_organism_without_antibiotics_has_a_block_and_no_growth_alone_has_none() {
        let yeast = "OBX|1|ST|600-7^Organism^LN|2|Synthetic yeast||||||F";
        let message = [
            CULTURE,
            &organism("1", "A"),
            &answer("1", "185-9", "S"),
            yeast,
        ];
        assert_eq!((vec![vec![1, 2], vec![3]], Vec::new()), found(&message));
        let none = "OBX|1|ST|600-7^Organism^LN|1|No growth||||||F";
        assert_eq!((Vec::new(), Vec::new()), found(&[CULTURE, none]));
    }

    #[test]
    fn two_organisms_without_a_sub_id_are_said_to_be_untied() {
        for ids in [
            ["", "", "", ""],
            ["1", "", "2", ""],
            ["1", "2", "3", "4"],
            ["1-1", "1-2", "2-1", "2-2"],
        ] {
            let [one, its, other, second] = ids;
            let (groups, open) = found(&[
                CULTURE,
                &organism(one, "A"),
                &answer(its, "185-9", "S"),
                &organism(other, "B"),
                &answer(second, "185-9", "R"),
            ]);
            assert_eq!((Vec::new(), vec![1, 2, 3, 4]), (groups, open), "{ids:?}");
        }
    }

    #[test]
    fn one_organism_without_a_sub_id_and_a_urine_stay_as_they_are() {
        let organism = organism("", "A");
        let (its, other) = (answer("", "185-9", "S"), answer("", "6932-8", "R"));
        assert!(read(&[CULTURE, &organism, &its, &other]).is_empty());
        let look = "OBX|1|ST|5767-9^Appearance^LN|1|cloudy||||||F";
        let glucose = "OBX|2|NM|5792-7^Glucose^LN|1|5.4|mmol/L|||||F";
        assert!(read(&["OBR|1|P|F|URINE^Urine^L", look, glucose]).is_empty());
    }

    // HL7 v2.5.1 §7.4.1.26: the parent result is named by OBR-26 with OBR-29.
    #[test]
    fn a_child_order_says_which_organism_it_is_of_and_looks_up_no_name() {
        let gap = "|".repeat(22);
        for (parent, words) in [
            (
                "600-7^1|||^C-1",
                "result for the organism sent with the sub-ID 1 of order C-1. The message does not name the organism.",
            ),
            (
                "600-7^2^B|||P-1^C-1",
                "result for the organism sent with the sub-ID 2 of order C-1. The laboratory wrote with it: B.",
            ),
            (
                "600-7^1",
                "result for the organism sent with the sub-ID 1 of another order. The message does not name the organism.",
            ),
        ] {
            let child = format!("OBR|2||C-9|18769-0^Panel^LN{gap}{parent}");
            let blocks = read(&[
                CULTURE,
                &organism("1", "A"),
                &child,
                &answer("", "185-9", "S"),
            ]);
            let said = blocks.words.get(&2).cloned().unwrap_or_default();
            assert!(said.ends_with(words), "{said}");
            assert_eq!(BTreeSet::from([2]), blocks.children);
            assert!(blocks.placed.is_empty(), "nothing is joined: {parent}");
        }
        let reflex = format!("OBR|2||C-9|3024-7^Free T4^LN{gap}3016-3^1");
        let result = "OBX|1|NM|3024-7^Free T4^LN||14|pmol/L|||||F";
        assert!(
            read(&[CULTURE, &reflex, result]).is_empty(),
            "no antibiotic"
        );
    }

    // The antibiogram of the case above names its organism by the same words.
    #[test]
    fn each_of_several_organisms_has_its_sub_id_beside_it() {
        let numbers = |segments: &[&str]| -> Vec<(usize, String)> {
            read(segments).numbers.into_iter().collect()
        };
        let of = |all: &[(usize, &str)]| -> Vec<(usize, String)> {
            let all = all.iter();
            all.map(|(place, id)| (*place, (*id).to_owned())).collect()
        };
        let (one, other) = (organism("1", "A"), organism("2", "B"));
        assert_eq!(
            of(&[(1, "1"), (2, "2")]),
            numbers(&[CULTURE, &one, &other]),
            "groups of one line, whose antibiotics stand in orders of their own"
        );
        let (its, second) = (answer("1", "185-9", "S"), answer("2", "185-9", "R"));
        assert_eq!(
            of(&[(1, "1"), (3, "2")]),
            numbers(&[CULTURE, &one, &its, &other, &second])
        );
        let lines = [
            "OBX|1|TX|REPORT^Report^L|1|one line||||||F",
            "OBX|2|TX|REPORT^Report^L|2|and one more||||||F",
        ];
        assert_eq!(of(&[]), numbers(&[CULTURE, lines[0], lines[1]]));
        // HL7 v2.5.1 §7.5.5.3 has the organisms as FT; the order of an antibiogram names one.
        let organisms = [
            "OBX|1|FT|600-7^Organism^LN|1|A||||||F",
            "OBX|2|FT|600-7^Organism^LN|2|B||||||F",
        ];
        let gap = "|".repeat(22);
        let child = format!("OBR|2||C-9|18769-0^Panel^LN{gap}600-7&Organism&LN^2|||^F");
        let its = answer("", "185-9", "S");
        assert_eq!(
            of(&[(1, "1"), (2, "2")]),
            numbers(&[CULTURE, organisms[0], organisms[1], &child, &its])
        );
        assert_eq!(of(&[]), numbers(&[CULTURE, organisms[0], organisms[1]]));
        assert_eq!(of(&[]), numbers(&[CULTURE, &one]), "one organism alone");
        let bare = [&organism("", "A"), &organism("", "B")];
        assert_eq!(of(&[]), numbers(&[CULTURE, bare[0], bare[1]]));
        assert!(!is_of_no_organism(&words_of_number("2")));
        assert!(is_number(&words_of_number("2")));
    }

    #[test]
    fn a_concentration_in_words_is_an_antibiotic_of_its_organism() {
        let of = |id: &str, kind: &str, value: &str| {
            format!("OBX|1|{kind}|18998-5^Synthetic^LN|{id}|{value}|ug/mL||S|||F")
        };
        let (groups, open) = found(&[
            CULTURE,
            &organism("1", "A"),
            &of("1", "SN", "<=^0.1"),
            &organism("2", "B"),
            &of("2", "ST", "<2/38"),
        ]);
        assert_eq!((vec![vec![1, 2], vec![3, 4]], Vec::new()), (groups, open));
    }
}
