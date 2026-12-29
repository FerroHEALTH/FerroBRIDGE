// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the results of a message go in a report that stands: an antibiotic beside its own
//! organism, or nowhere.
//!
//! The row says which block each result of the report stands in, and the message which
//! ones it puts together. HL7 v2.5.1 §7.5.5.1: the sub-ID of an organism "never changes".
//! A result whose place these do not say for certain is refused, and never put beside the
//! organism that happens to come first. No specification governs it: our own design
//! (#3228).

use std::collections::BTreeSet;

use ferrobridge_hl7v2::parse::Location;

use super::answer::Aside;
use super::changes::{Planned, alters};
use super::kin::Kin;
use super::plan::Plan;
use super::refusal::{Unsettled, Why};
use super::sent::Sent;
use super::stored::Settling;
use crate::facade::ingest::blocks::Place;
use crate::facade::ingest::nodes::Part;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::said::digest;
use crate::identity::block::{Block, Tie};
use crate::identity::placed::Digest;
use crate::identity::result::{Finality, Report, Stored};
use crate::identity::store::Store;

/// What the digest of a block or a result is taken for whose sub-ID opens another block.
const CLOSED: &str = "placed.result.closed";

/// What the sender and the failures queue are told of an organism with another name.
const RENAMED: &str = "the name of this organism is corrected, and results that stand with it in the record were not sent again: they stay beside the new name, and the record says so: ask the laboratory whether they hold for the organism that is named now";

/// What the sender is told of a result without a sub-ID that keeps a report open.
const STILL_OPEN: &str = "the record holds an earlier result of this test without a sub-ID (OBX-4) that is not final, such as \"no growth so far\": it stays beside this organism with its own date and keeps the report partial: take it back with OBX-11 D when it no longer holds";

/// What the sender and the failures queue are told of a final result beside an organism.
const STILL_STANDS: &str = "the record holds an earlier final result of this test without a sub-ID (OBX-4), such as \"no growth\", and this message brings an organism: both stand: ask the laboratory whether the earlier one holds, and let it take that back with OBX-11 D when it does not";

/// What the sender and the failures queue are told of a result of an organism that is stored while
/// one without a sub-ID stands in another report.
pub(super) const STANDS_ELSEWHERE: &str = "this result is stored under its organism, and the record holds an earlier result of this test without a sub-ID (OBX-4) in another report of this order, with another time or specimen: both stand: ask the laboratory whether the two are one, and let it take the earlier one back when they are, with OBX-11 D, no sub-ID and the time it was sent with (OBX-14)";

/// What the sender and the failures queue are told of a culture that got sub-IDs, while a result it
/// does not bring stands with no organism in another report.
pub(super) const LEFT_ALONE: &str = "this culture has sub-IDs (OBX-4) now, and the record holds an earlier result of this order in another report, with another time or specimen, that this message does not bring: it still stands, and with no organism: ask the laboratory whether it holds, and let it take that one back when it does not, with OBX-11 D and the sub-ID (or none) and the time (OBX-14) it was sent with";

/// Why nothing says which organism of a culture a result is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doubt {
    /// The report has an organism with results of its own, and the message does not name one.
    Unplaced,
    /// The organism of its sub-ID has a result of its test already.
    Twice,
    /// The message holds results of its report at another time as well.
    TwoTimes,
    /// The organism of its sub-ID stands in another report than the message changes.
    TwoReports,
    /// An earlier result of it without a sub-ID stands in a report of another time.
    Elsewhere,
    /// The record holds several results of the test, and the message has not as many.
    OneOfSeveral,
}

impl Doubt {
    /// Returns its reason code and what a person has to do.
    pub(super) const fn reason(self) -> (&'static str, &'static str) {
        match self {
            Self::Unplaced => (
                "organism-unclear",
                "this result was not stored: the report in the record holds an organism with its own results, and nothing says for certain which organism this one is of: let the laboratory send it with the sub-ID (OBX-4) of its organism, or the whole culture again",
            ),
            Self::Twice => (
                "organism-unclear",
                "this result was not stored: the organism of its sub-ID (OBX-4) has another result of this test, under a sub-ID that is written in another way, such as 1a and 1b, or from another device (OBX-18), so this one can be of another isolate: let the laboratory give each isolate a number of its own (1, 2) and send the culture again, or correct the other result under the sub-ID it was sent with",
            ),
            Self::TwoTimes => (
                "organism-unclear",
                "this result was not stored: its message brings results of one report with several times (OBX-14), and the bridge changes a report once for each message: let the laboratory send this result again in a message of its own",
            ),
            Self::TwoReports => (
                "organism-unclear",
                "this result was not stored: the organism of its sub-ID (OBX-4) stands in another report of this order than other results of its message, and the bridge changes one report for each message: let the laboratory send the results of each organism in a message of its own",
            ),
            Self::Elsewhere => (
                "organism-unclear",
                "this result was not stored, nor the others of its report: the record holds a result of this test without a sub-ID (OBX-4) in another report of this order, with another time (OBX-14, OBR-7), and it would stand beside this one: let the laboratory take that earlier result back (OBX-11 D), without a sub-ID and with the time it was sent with (OBX-14), and send the whole culture, which can be in one message",
            ),
            Self::OneOfSeveral => (
                "organism-unclear",
                "this change was not made; the old results still stand: the report holds more than one result of this test, which can be of more than one organism, and the message does not say which of them it changes: let the laboratory take back every result of the culture (OBX-11 D) and send the whole culture again, each organism and its antibiotics with a sub-ID of their own (OBX-4)",
            ),
        }
    }
}

/// Where one result goes, and the block it stands in then.
pub(super) type Placed = (Place, Option<Block>);

/// Where each result of a message goes, or the place among them of one that has none for certain,
/// with why.
pub(super) type Places = Result<Vec<Placed>, (usize, Why)>;

/// The results of `report` that stand in the block `group` with an organism.
fn of_organism<'r>(
    report: &'r Report,
    group: Option<&'r Digest>,
) -> impl Iterator<Item = (&'r Stored, &'r Block)> {
    in_blocks(report)
        .filter(move |(_, block)| block.tie == Tie::Organism && Some(&block.group) == group)
}

/// The results of `report` that stand in a block, with it.
fn in_blocks(report: &Report) -> impl Iterator<Item = (&Stored, &Block)> {
    let results = report.results.iter();
    results.filter_map(|stored| Some((stored, stored.block.as_ref()?)))
}

/// Returns where each of `planned` goes in `report`.
///
/// # Errors
///
/// Returns the place among `planned` of a result that has none for certain, with why.
pub(super) fn places(report: &Report, planned: &[Planned<'_, '_>]) -> Places {
    let is_changed = planned.iter().any(alters);
    let each = planned.iter().enumerate();
    each.map(|(index, one)| {
        let stands = one.1.map(|stored| (Place::Stays, stored.block.clone()));
        match stands {
            // A message that changes nothing moves nothing.
            Some(stands) if !is_changed => Ok(stands),
            _ => {
                let placed = place(report, planned, one);
                placed.map_err(|doubt| (index, Why::Organism(doubt)))
            }
        }
    })
    .collect()
}

/// Whether the result with `kin` is of another specimen than the organism that stands in `report`
/// under its sub-ID: its order has another time (OBR-7) than each result of that block came with,
/// and none of `planned` brings that organism, as a laboratory that corrects the time does.
// NOTE: HL7 v2.5.1 §7.4.1.7: OBR-7 is "the clinically relevant date/time of the observation",
// which is when the specimen was taken.
fn is_of_another_specimen(report: &Report, planned: &[Planned<'_, '_>], kin: &Kin) -> bool {
    let mut near = of_organism(report, kin.group.as_ref()).peekable();
    let Some((_, block)) = near.peek() else {
        return false;
    };
    let is_brought = planned.iter().any(|(one, _, _)| {
        let other = &one.unit.kin;
        other.group == kin.group && other.plain == block.test
    });
    !is_brought && near.all(|(_, block)| is_reordered(block, kin))
}

/// Whether the order of `kin` and that of `block` state two times (OBR-7).
fn is_reordered(block: &Block, kin: &Kin) -> bool {
    let both = kin.ordered.as_ref().zip(block.ordered.as_ref());
    both.is_some_and(|(told, stands)| !told.is(stands))
}

/// Returns `block`, that of an organism, for the result with `kin`, with the time of its order when
/// that is another one.
fn with_order(block: &Block, kin: &Kin) -> Block {
    let mut block = block.clone();
    if is_reordered(&block, kin) {
        block.ordered.clone_from(&kin.ordered);
    }
    block
}

/// Returns where `one` of `planned` goes in `report`.
///
/// # Errors
///
/// Returns why nothing says it for certain.
fn place(
    report: &Report,
    planned: &[Planned<'_, '_>],
    one: &Planned<'_, '_>,
) -> Result<Placed, Doubt> {
    let (sent, stood, plan) = one;
    let kin = &sent.unit.kin;
    let told = kin.block.as_ref();
    if is_of_another_specimen(report, planned, kin) {
        return Err(Doubt::Unplaced);
    }
    if let Some(stored) = stood {
        let block = stored.block.as_ref();
        let stays = (Place::Stays, block.map(|block| with_order(block, kin)));
        let is_of_one = told.is_some_and(|block| block.tie == Tie::Organism);
        let moves = match &stored.block {
            _ if !is_of_one => false,
            None => true,
            Some(block) if block.tie == Tie::Unsaid => {
                let mut all = in_blocks(report).filter(|(_, other)| other.group == block.group);
                let is_sent = |stored: &Stored| {
                    let mut sent = planned.iter();
                    sent.any(|(one, _, _)| one.unit.said.what == stored.what)
                };
                // The rest would lose the one they may be about.
                if !all.all(|(stored, _)| is_sent(stored)) {
                    return Err(Doubt::Unplaced);
                }
                true
            }
            Some(_) => false,
        };
        if !moves {
            return Ok(stays);
        }
        // The node of the message would take the place of what somebody else wrote.
        if matches!(plan, Some(Plan::Kept | Plan::Overwritten | Plan::Older))
            || stored.nodes.is_empty()
        {
            return Err(Doubt::Unplaced);
        }
        return Ok(with_organism(report, planned, sent)?.unwrap_or(stays));
    }
    if let Some(placed) = with_organism(report, planned, sent)? {
        return Ok(placed);
    }
    if let Some(block) = told {
        return Ok((Place::Block, Some(block.clone())));
    }
    alone(report, one).ok_or(Doubt::Unplaced)
}

/// Returns where the result `sent` goes that joins an organism: the one that stands in
/// `report` under its sub-ID, or that of its message. `None` when neither has one.
///
/// # Errors
///
/// Returns [`Doubt::Twice`] when the organism has another result of its test, in the report or
/// among `planned`, and [`Doubt::Unplaced`] when what leads the results of the message under a
/// new sub-ID is no organism of this culture, such as a remark (HL7 v2.5.1 §7.5.5.1: "the
/// observation ID will be identical for all organisms reported").
fn with_organism(
    report: &Report,
    planned: &[Planned<'_, '_>],
    sent: &Sent<'_>,
) -> Result<Option<Placed>, Doubt> {
    let kin = &sent.unit.kin;
    let near: Vec<(&Stored, &Block)> = of_organism(report, kin.group.as_ref()).collect();
    let Some((_, block)) = near.first() else {
        let told = kin.block.as_ref();
        let Some(told) = told.filter(|block| block.tie == Tie::Organism) else {
            return Ok(None);
        };
        let organisms = in_blocks(report).filter(|(_, block)| block.tie == Tie::Organism);
        let mut tests = organisms.map(|(_, block)| &block.test).peekable();
        if tests.peek().is_some() && !tests.any(|test| *test == told.test) {
            return Err(Doubt::Unplaced);
        }
        return Ok(Some((Place::Block, Some(told.clone()))));
    };
    let mut others = planned
        .iter()
        .filter(|(one, _, _)| one.sequence() != sent.sequence());
    let is_sent_twice = others.any(|(one, _, _)| {
        let other = &one.unit.kin;
        other.group == kin.group && other.plain == kin.plain
    });
    if is_sent_twice || near.iter().any(|(_, held)| held.own == kin.plain) {
        return Err(Doubt::Twice);
    }
    let block = Block {
        own: kin.plain.clone(),
        is_head: false,
        ..with_order(block, kin)
    };
    let nodes = near.iter().flat_map(|(stored, _)| stored.nodes.clone());
    Ok(Some((Place::Beside(nodes.collect()), Some(block))))
}

/// Returns where a new result goes that its message puts beside no other: an organism in a
/// block of its own, and any other beside the results of no organism, unless it can be about
/// one.
fn alone(report: &Report, (sent, _, _): &Planned<'_, '_>) -> Option<Placed> {
    let kin = &sent.unit.kin;
    let is_organism = |block: &Block| block.test.is_some() && block.test == kin.plain;
    if let Some(group) = &kin.group
        && let Some((_, block)) = in_blocks(report).find(|(_, block)| is_organism(block))
    {
        let block = Block {
            group: group.clone(),
            tie: Tie::Organism,
            own: kin.plain.clone(),
            is_head: true,
            ..block.clone()
        };
        return Some((Place::Block, Some(block)));
    }
    let blocks: BTreeSet<&Digest> = in_blocks(report).map(|(_, block)| &block.group).collect();
    let is_of_one = in_blocks(report).all(|(_, block)| block.tie == Tie::Organism);
    // Beside one organism a remark without a sub-ID is one on the report.
    let is_remark = blocks.len() == 1 && is_of_one && !kin.is_measure && kin.group.is_none();
    (blocks.is_empty() || is_remark).then_some((Place::Stays, None))
}

/// Whether a result that takes the place of `stood`, or takes it back, is one of several
/// that `stood` holds and does not say which: it has `lines` lines.
///
/// A text can come again in another number of lines (HL7 v2.5.1 §7.4.2.11), and a code or an
/// answer to an antibiotic cannot: these were results of two organisms.
pub(super) fn is_one_of_several(stood: &Stored, lines: usize, is_one_line: bool) -> bool {
    let is_open = match &stood.block {
        Some(block) => block.tie != Tie::Organism,
        None => is_one_line,
    };
    is_open && stood.nodes.len() > lines
}

/// Refuses one of `planned` that changes one of several results of its test and does not say
/// which ([`is_one_of_several`]).
pub(super) fn is_told_apart(planned: &[Planned<'_, '_>]) -> Result<(), Unsettled> {
    for (one, stood, plan) in planned {
        let lines = one.unit.segments.len();
        if let (Some(stored), Some(Plan::Replace { .. })) = (stood, plan)
            && is_one_of_several(stored, lines, one.unit.kin.is_one_line)
        {
            return Err(one.refused(Why::Organism(Doubt::OneOfSeveral)));
        }
    }
    Ok(())
}

/// Gives the results of `reports` of the ordered `test` whose block is closed names of their
/// own once the sub-ID of it comes back with an organism, as one of `planned` says, so that
/// what comes with that organism is never taken for them.
fn renew(store: &dyn Store, (reports, test): (&mut [Report], &Digest), sent: &[&Kin]) {
    let of_test = reports.iter_mut().filter(|report| report.test == *test);
    for stored in of_test.flat_map(|report| &mut report.results) {
        let Some(block) = stored.block.as_mut() else {
            continue;
        };
        let opens = |kin: &&Kin| {
            let is_head = kin.block.as_ref().is_some_and(|one| one.is_head);
            kin.group.as_ref() == Some(&block.group) && (is_head || kin.plain == block.test)
        };
        if block.tie == Tie::Closed && sent.iter().any(opens) {
            let of = |what: &Digest| {
                let node = stored.nodes.first().map_or("", String::as_str);
                digest(store, CLOSED, [&what.to_string(), node])
            };
            let (what, group) = (of(&stored.what), of(&block.group));
            (stored.what, block.group) = (what, group);
            stored.apart = None;
        }
    }
}

impl Settling<'_> {
    /// Gives the results in the row at `row` whose block is closed names of their own once `sent`
    /// open it again ([`renew`]).
    pub(super) fn reopen(
        &mut self,
        store: &dyn Store,
        (row, test): (usize, &Digest),
        sent: &[Sent<'_>],
    ) {
        if let Some(row) = self.rows.get_mut(row) {
            let kin: Vec<&Kin> = sent.iter().map(|one| &one.unit.kin).collect();
            renew(store, (&mut row.record.reports, test), &kin);
        }
    }

    /// Takes in where each of `planned` goes, as `placed` says, when they change the `part` of
    /// `report`.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a result that has no place for certain.
    pub(super) fn place(
        &mut self,
        report: &Report,
        planned: &[Planned<'_, '_>],
        (placed, part): (Places, Option<&mut Part>),
    ) -> Result<(), Unsettled> {
        let Some(part) = part else {
            return Ok(());
        };
        let placed = match placed {
            Ok(placed) => placed,
            Err((index, why)) => {
                let refused = planned.get(index).map(|(one, _, _)| one.refused(why));
                return refused.map_or(Ok(()), Err);
            }
        };
        for ((one, _, _), (_, block)) in planned.iter().zip(placed) {
            let is_told = |block: &Block| block.tie == Tie::Organism;
            if block.as_ref().is_some_and(is_told) {
                self.panels.forget(&one.urls());
            }
            let leads = |block: &Block| block.is_head;
            let is_head = block.as_ref().is_some_and(leads);
            // A remark can lead the results of its message and join an organism that stands.
            if block.as_ref().is_some_and(is_told)
                && !is_head
                && one.unit.kin.block.as_ref().is_some_and(leads)
            {
                self.panels.unnumber(&one.urls());
            }
            if let Some(id) = one.unit.kin.id.as_ref().filter(|_| is_head) {
                self.panels.number(&one.urls(), id);
            }
            self.blocks.insert(one.sequence(), block);
        }
        for (one, stood, plan) in planned {
            let at = || vec![Location::segment("OBX", one.sequence()).with_field(5)];
            let is_sent = |stored: &&Stored| {
                let mut sent = planned.iter();
                sent.any(|(one, _, _)| one.unit.said.what == stored.what)
            };
            if let (Some(stood), Some(Plan::Replace { corrects: true })) = (stood, plan) {
                let head = stood.block.as_ref().filter(|block| block.is_head);
                let group = head.map(|block| &block.group);
                let is_other = !one.unit.said.wording().is_one_value(stood.wording());
                let mut others = of_organism(report, group).map(|(stored, _)| stored);
                if head.is_some() && is_other && others.any(|stored| !is_sent(&stored)) {
                    part.renamed.extend(stood.nodes.iter().cloned());
                    self.ask(report, (at(), RENAMED), "organism-renamed");
                }
            }
            let block = self.blocks.get(&one.sequence()).and_then(Option::as_ref);
            if stood.is_none() && block.is_some_and(|block| block.is_head) {
                let mut results = report.results.iter();
                let plain = results.find(|stored| {
                    Some(&stored.what) == one.unit.kin.plain.as_ref()
                        && (stored.block.as_ref()).is_none_or(|block| block.tie == Tie::Unsaid)
                        && !is_sent(stored)
                });
                match plain.map(|stored| stored.finality) {
                    Some(Finality::Final) => {
                        self.ask(report, (at(), STILL_STANDS), "organism-beside-final");
                    }
                    Some(_) => self.told.push((at(), STILL_OPEN)),
                    None => {}
                }
            }
        }
        Ok(())
    }

    /// Tells the sender and a person of `aside`, which is about `report`.
    pub(super) fn ask(&mut self, report: &Report, aside: Aside, code: &'static str) {
        let at = report.version.as_deref().unwrap_or(&report.id);
        let places: Vec<String> = (aside.0.iter())
            .map(|at| format!("OBX {}", at.sequence))
            .collect();
        self.open.push(Open {
            key: format!("{code}/{at}/{}", places.join(",")),
            code,
            reason: format!("{}: {}", places.join(", "), aside.1).into(),
            composition: report.version.clone(),
        });
        self.told.push(aside);
    }
}
