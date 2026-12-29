// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One result that needs a person, while the others of its message are stored.
//!
//! A result is held back when the message holds without it. What is wrong with the whole
//! message, such as an order without a number, refuses it whole. So does a message whose
//! other results the bridge would not find again: the laboratory sends the held one once
//! more, with the rest of its report, and that must not store the rest twice.
//!
//! The message is answered `AA` with a warning at each result that is held back, and the
//! failures queue lists each before anything is stored. Without a queue nobody at the
//! hospital would hear of it, so the message is refused whole then.
// NOTE: HL7 v2.5.1 §2.9.2.2 has one code for a whole message, and §2.15.5.4 (ERR-4) a warning for
// what was left aside of one that was taken; what is taken in part is our own design.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::ack::{Error, Severity};
use ferrobridge_hl7v2::map::encapsulated::EncapsulatedError;
use ferrobridge_hl7v2::parse::{ErrorCode, Location, Message};
use ferrobridge_operator_api::failures::Lane;
use fhir_types::codec::Value;

use super::answer::of_result;
use super::bundle::{Entry, listed, of_kind, unfinished, without};
use super::marker;
use super::plan::Said;
use super::read::{Order, Unit};
use super::refusal::{Refusal, Unsettled, Why};
use super::signed::ENTRY;
use super::stored::{REPORT, Settling};
use crate::hl7v2::answer::{Settled, left_aside};
use crate::hl7v2::known::open::Open;
use crate::hl7v2::{Face, failed, file, groups, status, times};
use crate::identity::placed::{Digest, Key};
use crate::identity::result::{ResultRecord, Stored};
use crate::identity::store::Store;

/// What the sender is told before the reason a result is held back.
const IN_PART: &str = "only a part of this message is stored, and this result is not in it";

/// What the sender is told of a result that is held back with another one.
const BESIDE: &str = "it belongs to another result of this message that is not stored (OBX-4, OBR-26, OBR-29 or their one order), and without that one it would read as about something else";

/// What a person is told after that reason.
const ASK: &str = "No value is named here: the laboratory has the message, by its number (MSH-10)";

/// What a person is told of a result that is refused for the one that stands, after that.
const DISMISS: &str = ". Dismiss it only when what the record says of the test holds";

/// What a person is told of the rest of a message that is stored in part.
pub(in crate::hl7v2) const OTHERS_KEPT: &str =
    "The other results of its message are handled on their own";

/// What a person is told of the rest of a message that is refused whole.
pub(super) const NOTHING_KEPT: &str = "Nothing of its message is stored";

/// What the message alone shows to be wrong with some of its results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Their status contradicts their value, or they have none.
    Status(status::Fault),
    /// They say that a result sent before is final now and nothing else (OBX-11 `U`), by the
    /// place of each OBX from one.
    StatusAlone(Vec<usize>),
    /// Their time (OBX-14) is none.
    Time(Vec<Location>),
    /// Their value or a code of theirs reaches no resource.
    Lost(Vec<Location>),
    /// Their files cannot be read, for this reason.
    File(EncapsulatedError, Vec<Location>),
    /// The mapping cannot convert them, with why when it says so without a value.
    Unconverted(Vec<Location>, Option<String>),
}

impl Fault {
    /// Returns where the message shows it.
    pub(in crate::hl7v2) fn places(&self) -> Vec<Location> {
        match self {
            Self::Status(fault) => fault.places(),
            Self::StatusAlone(results) => {
                let at = |place: &usize| Location::segment("OBX", *place).with_field(11);
                results.iter().map(at).collect()
            }
            Self::Time(places)
            | Self::Lost(places)
            | Self::File(_, places)
            | Self::Unconverted(places, _) => places.clone(),
        }
    }

    /// Returns how a message settles that is refused whole for it.
    pub(in crate::hl7v2) fn settled(self) -> Settled {
        match self {
            Self::Status(fault) => Settled::Status(fault),
            Self::StatusAlone(results) => {
                let first = results.first().copied().unwrap_or(1);
                Settled::Results(Refusal::new(Why::StatusAlone, ("OBX", first, 11)))
            }
            Self::Time(places) => {
                let first = places.into_iter().next();
                let first = first.unwrap_or_else(|| Location::segment("OBX", 1));
                Settled::Time(times::Fault::Unreadable(first))
            }
            Self::Lost(places) | Self::Unconverted(places, _) => Settled::Lost(places),
            Self::File(why, places) => Settled::File(why, places),
        }
    }

    /// Returns the reason code and the reason of one result that is held back for it.
    fn reason(&self) -> (&'static str, Cow<'static, str>) {
        let (code, reason) = match self {
            Self::Status(status::Fault::AbsentWithValue(_)) => of_held(Why::AbsentWithValue),
            Self::Status(status::Fault::PendingWithValue(_)) => (
                "result-pending-with-value",
                "it says that it is still to come (OBX-11 I) and holds a value: ask the laboratory whether the value holds, and let it send the result with the status it has",
            ),
            Self::Status(status::Fault::Unstated(_) | status::Fault::ReportUnstated(_)) => (
                "result-status-missing",
                "it holds a value and no status (OBX-11), so nothing says whether it is final: let the laboratory send the status with it",
            ),
            Self::StatusAlone(_) => of_held(Why::StatusAlone),
            Self::Time(_) => (
                "time-unreadable",
                "its time (OBX-14) is no date or time that exists: let the laboratory send it with the time it was measured at, or with an empty OBX-14",
            ),
            Self::File(why, _) => file::reason(*why),
            Self::Lost(_) => (
                "value-lost",
                "it holds a value or a code this receiver cannot store: read this result at the laboratory",
            ),
            Self::Unconverted(_, None) => (
                "value-lost",
                "it holds a value, a unit, a code or a device this receiver cannot store: read this result at the laboratory",
            ),
            Self::Unconverted(_, Some(why)) => {
                let reason = format!(
                    "it holds a value, a unit, a code or a device this receiver cannot store ({why}): read this result at the laboratory"
                );
                return ("value-lost", Cow::Owned(reason));
            }
        };
        (code, Cow::Borrowed(reason))
    }
}

/// Whether each of `faults` is of single results of `message`, and it has another result.
pub(in crate::hl7v2) fn leaves_some(message: &Message, faults: &[Fault]) -> bool {
    let places: Vec<Location> = faults.iter().flat_map(Fault::places).collect();
    let refused: BTreeSet<usize> = places.iter().map(|at| at.sequence).collect();
    let results = message.segments().iter();
    let results = results.filter(|segment| segment.id() == "OBX").count();
    places.iter().all(|at| at.segment == "OBX") && refused.len() < results
}

/// Returns the reason code and the reason of one result held back for `why`. Those of a
/// message that is refused whole say so, and these do not.
const fn of_held(why: Why) -> (&'static str, &'static str) {
    match why {
        Why::ValueOfOtherDevice => (
            "result-already-final",
            "the value of the other device still stands: the message says that this device (OBX-18) gives no result of the test (OBX-11 X), and the record holds the value of another device: ask the laboratory whether that value holds",
        ),
        Why::AbsentWithValue => (
            "result-absent-with-value",
            "what the record holds of this test still stands: the message says that the test gives no result (OBX-11 X) and has something in OBX-5 that can be one: ask the laboratory which of the two holds, and let it send the value with its own status, or OBX-11 X with an empty OBX-5",
        ),
        Why::StillFinal => (
            "result-still-final",
            "a result of this report is not final and the record holds a final one (or says that it cannot be obtained), so nothing of this report was changed: let the laboratory send that result as `F`, or as `C` with the value that holds, with the rest of the report",
        ),
        _ => of_result(why),
    }
}

/// One result of a message that is not stored while others of it are.
#[derive(Debug, Clone)]
pub(in crate::hl7v2) struct HeldBack {
    /// The place of each of its OBX, from one.
    segments: Vec<usize>,
    /// Where the message shows why.
    at: Vec<Location>,
    /// The reason code.
    code: &'static str,
    /// The reason, which names a field and never a value.
    reason: Cow<'static, str>,
    /// What the failures queue knows it by, whatever message brings it.
    key: String,
    /// Why it is refused for what stands, `None` when the message alone shows it.
    refusal: Option<Refusal>,
    /// Whether a line of it is stored where nothing of its test stands ([`marker`]).
    is_marked: bool,
    /// Whether it is held back with another one alone, whose key it has.
    is_beside: bool,
    /// The places of those held back with this one.
    beside: Vec<Location>,
}

impl HeldBack {
    /// Returns the place of each of its OBX, from one.
    pub(in crate::hl7v2) fn results(&self) -> &[usize] {
        &self.segments
    }

    /// Returns the warning its sender gets.
    pub(in crate::hl7v2) fn told(&self) -> Error {
        left_aside(self.at.clone(), &self.text())
    }

    /// Returns what the sender of a message that is refused whole is told of it.
    pub(super) fn refused(&self) -> Error {
        Error {
            severity: Severity::Error,
            locations: self.at.clone(),
            code: ErrorCode::Application,
            text: self.reason.clone().into_owned(),
        }
    }

    /// Whether the message alone shows what is wrong with it.
    pub(super) const fn is_unreadable(&self) -> bool {
        self.refusal.is_none()
    }

    /// Returns what the failures queue knows it by, `None` for one that is held back with
    /// another.
    pub(super) fn entry(&self) -> Option<&str> {
        (!self.is_beside).then_some(self.key.as_str())
    }

    /// Returns where it is, and what its sender is told of it.
    pub(in crate::hl7v2) fn text(&self) -> String {
        format!("{IN_PART}: {}", self.reason)
    }

    /// Returns the places that show it.
    pub(in crate::hl7v2) fn places(&self) -> &[Location] {
        &self.at
    }

    /// Returns what the failures queue lists of it, `None` for one that is held back with
    /// another: the entry of that one names it. `rest` is what became of the others.
    pub(in crate::hl7v2) fn open(&self, rest: &str) -> Option<Open> {
        let places: Vec<String> = self.at.iter().map(ToString::to_string).collect();
        let beside: Vec<String> = self.beside.iter().map(ToString::to_string).collect();
        let beside = if beside.is_empty() {
            String::new()
        } else {
            format!(". Held back with it: {}", beside.join(", "))
        };
        let dismiss = self.refusal.as_ref().map_or("", |_| DISMISS);
        (!self.is_beside).then(|| Open {
            key: self.key.clone(),
            code: self.code,
            reason: Cow::Owned(format!(
                "{}: this result was not stored from this message: {}{beside}. {rest}. {ASK}{dismiss}",
                places.join(", "),
                self.reason
            )),
            composition: (self.refusal.as_ref())
                .and_then(Refusal::composition)
                .map(str::to_owned),
        })
    }
}

/// The results of a message that are held back, found one after the other.
pub(super) struct Held<'o, 'a> {
    /// The message.
    message: &'o Message,
    /// The orders of it.
    pub(super) orders: &'o [Order<'a>],
    /// What takes the digests.
    store: &'o dyn Store,
    /// Those that are held back.
    pub(super) results: Vec<HeldBack>,
}

impl<'o, 'a> Held<'o, 'a> {
    /// Returns the results of `orders`, those of `message`, of which none is held back yet, whose digests
    /// `store` takes.
    pub(super) const fn new(
        message: &'o Message,
        orders: &'o [Order<'a>],
        store: &'o dyn Store,
    ) -> Self {
        Self {
            message,
            orders,
            store,
            results: Vec::new(),
        }
    }

    /// Whether the others of its results are found again when one is held back: each order
    /// has a number, and each OBX that has an entry among `pairs` is of an order.
    pub(super) fn is_possible(&self, pairs: Option<&[Option<Entry<'_>>]>) -> bool {
        let Some(pairs) = pairs else {
            return false;
        };
        let units = self.orders.iter().flat_map(|order| {
            let units = order.units.iter().chain(&order.withdrawn);
            units.flat_map(|unit| &unit.segments).chain(&order.replaced)
        });
        let ordered: BTreeSet<usize> = units.copied().collect();
        self.orders.iter().all(|order| order.number.is_some())
            && (1_usize..)
                .zip(pairs)
                .all(|(sequence, pair)| pair.is_none() || ordered.contains(&sequence))
    }

    /// Returns the place of each OBX that is held back.
    fn segments(&self) -> BTreeSet<usize> {
        let results = self.results.iter();
        results.flat_map(|one| &one.segments).copied().collect()
    }

    /// Returns each result with an OBX among `sequences`, with the row of its order.
    fn units(&self, sequences: &BTreeSet<usize>) -> Vec<(String, &'o Unit)> {
        let mut found = Vec::new();
        for order in self.orders {
            let Some((issuer, number)) = order.number else {
                continue;
            };
            let units = order.units.iter().chain(&order.withdrawn);
            let meant = units.filter(|unit| unit.segments.iter().any(|at| sequences.contains(at)));
            let row = Key::of::<ResultRecord>(self.store, issuer, number).claim();
            found.extend(meant.map(|unit| (row.clone(), unit)));
        }
        found
    }

    /// Holds back each result with an OBX among `sequences`, which `at` shows for the
    /// `reason` with its code, and those that mean something only with it
    /// ([`groups::with`]). Answers whether each was found and the message has another left.
    fn add(
        &mut self,
        sequences: &BTreeSet<usize>,
        at: &[Location],
        (code, reason): (&'static str, &Cow<'static, str>),
        refusal: Option<&Refusal>,
    ) -> bool {
        let before = self.segments();
        let new: BTreeSet<usize> = sequences.difference(&before).copied().collect();
        let units = self.units(&new);
        let found: BTreeSet<usize> = (units.iter())
            .flat_map(|(_, unit)| unit.segments.clone())
            .collect();
        let mut heads = Vec::new();
        for (row, unit) in units {
            let is_own =
                |at: &&Location| at.segment == "OBX" && unit.segments.contains(&at.sequence);
            let mut places: Vec<Location> = at.iter().filter(is_own).cloned().collect();
            if places.is_empty() {
                places.push(first_of(unit));
            }
            let key = named(unit, refusal.is_some());
            heads.push((
                self.is_subject(unit, refusal),
                HeldBack {
                    segments: unit.segments.clone(),
                    at: places,
                    code,
                    reason: reason.clone(),
                    key: format!("{ENTRY}{row}/{key}"),
                    refusal: refusal.cloned(),
                    is_marked: refusal.is_none(),
                    is_beside: false,
                    beside: Vec::new(),
                },
            ));
        }
        let mut met: BTreeSet<usize> = before.union(&found).copied().collect();
        for (is_subject, mut head) in heads {
            let own: BTreeSet<usize> = head.segments.iter().copied().collect();
            let with = groups::with(self.message, &own, is_subject);
            let others = self.along(&mut head, &with.difference(&met).copied().collect());
            met.extend(others.iter().flat_map(|other| &other.segments));
            self.results.push(head);
            self.results.extend(others);
        }
        new.is_subset(&found) && !self.left().is_empty()
    }

    /// Returns the results with an OBX among `with` as held back with `head`, which names
    /// them from now on.
    fn along(&self, head: &mut HeldBack, with: &BTreeSet<usize>) -> Vec<HeldBack> {
        let mut others = Vec::new();
        for (_, unit) in self.units(with) {
            head.beside.push(first_of(unit));
            others.push(HeldBack {
                segments: unit.segments.clone(),
                at: vec![first_of(unit)],
                reason: Cow::Borrowed(BESIDE),
                is_beside: true,
                beside: Vec::new(),
                ..head.clone()
            });
        }
        others
    }

    /// Holds back what can be about a code or a text that the message alone shows to be
    /// wrong, such as an organism, when the record holds something else of its test: that
    /// stays, and the others would read as about it. No line of them is stored either, which
    /// would read so as well. `stood` has the results that stand by the first OBX of each
    /// line that is not stored for them. Answers whether there was one.
    pub(super) fn meets(&mut self, stood: &BTreeMap<usize, Vec<Stored>>) -> bool {
        let mut is_any = false;
        for mut head in self.results.clone() {
            let own: BTreeSet<usize> = head.segments.iter().copied().collect();
            let of_one = own.first().and_then(|first| stood.get(first));
            let is_word =
                groups::is_code(self.message, &own) || groups::is_text(self.message, &own);
            let Some(stands) = of_one.filter(|_| is_word && !head.is_beside) else {
                continue;
            };
            let units = self.units(&own);
            let mut said = units.iter().map(|(_, unit)| &unit.said);
            let said = said.find(|said| said.value.is_some());
            let is_same = |stored: &Stored| {
                let is_one = |said: &Said| stored.wording().is_same_value(said.wording());
                stored.value.is_some() && said.is_some_and(is_one)
            };
            if stands.iter().all(is_same) {
                continue;
            }
            for other in &mut self.results {
                let is_of_it = other.is_beside && other.is_marked;
                if is_of_it && other.at.iter().all(|at| head.beside.contains(at)) {
                    other.is_marked = false;
                    is_any = true;
                }
            }
            let with = groups::with(self.message, &own, true);
            let new: BTreeSet<usize> = with.difference(&self.segments()).copied().collect();
            let mut others = self.along(&mut head, &new);
            is_any |= !others.is_empty();
            for other in &mut others {
                other.is_marked = false;
            }
            let is_head = |one: &&mut HeldBack| !one.is_beside && one.segments == head.segments;
            if let Some(one) = self.results.iter_mut().find(is_head) {
                one.beside = head.beside;
            }
            self.results.extend(others);
        }
        is_any
    }

    /// Whether the other results of the order of `unit` can be about it, which is refused
    /// for `refusal` or for what the message alone shows: it is a code, or a text that says
    /// something else than what stands.
    fn is_subject(&self, unit: &Unit, refusal: Option<&Refusal>) -> bool {
        let own: BTreeSet<usize> = unit.segments.iter().copied().collect();
        let is_code = groups::is_code(self.message, &own);
        let Some(refusal) = refusal else {
            return is_code;
        };
        let is_other = unit.said.value.is_some() && refusal.why != Why::ReadsOtherwise;
        is_other && (is_code || groups::is_text(self.message, &own))
    }

    /// Holds back the results `fault` names, and answers as [`Held::add`] does.
    pub(super) fn fault(&mut self, fault: &Fault) -> bool {
        let places = fault.places();
        let sequences: BTreeSet<usize> = places.iter().map(|at| at.sequence).collect();
        let (code, reason) = fault.reason();
        self.add(&sequences, &places, (code, &reason), None)
    }

    /// Holds back the results of `refusal`, and answers whether there was one and the
    /// message has another left. It is `false` for one that is of the whole message.
    ///
    /// A line that would stand in a refused report is not stored.
    pub(super) fn refusal(&mut self, refusal: &Refusal) -> bool {
        let (segment, sequence, field) = refusal.at;
        let at = Location::segment(segment, sequence).with_field(field);
        let (code, reason) = of_held(refusal.why);
        let reason = match refusal.named_devices() {
            Some(devices) => Cow::Owned(format!("{reason}{devices}")),
            None => Cow::Borrowed(reason),
        };
        let results: BTreeSet<usize> = refusal.results.iter().copied().collect();
        let is_refused = |one: &HeldBack| one.segments.iter().any(|at| results.contains(at));
        let mut is_any = !results.is_subset(&self.segments());
        for one in self.results.iter_mut().filter(|one| one.is_marked) {
            if is_refused(one) {
                one.is_marked = false;
                is_any = true;
            }
        }
        is_any && self.add(&results, &[at], (code, &reason), Some(refusal))
    }

    /// Returns the orders with the results that are not held back, without those that have
    /// none left.
    pub(super) fn left(&self) -> Vec<Order<'a>> {
        self.orders_of(|_| None)
    }

    /// Returns the orders as they are settled: with the results that are not held back, and
    /// a line of each that has one.
    pub(super) fn settled(&self) -> Vec<Order<'a>> {
        self.orders_of(|unit| {
            let mut marked = self.results.iter().filter(|one| one.is_marked);
            let one = marked.find(|one| one.segments == unit.segments)?;
            let key = (!one.is_beside).then_some(one.key.as_str());
            (!unit.withdraws).then(|| marker::of(unit, key))
        })
    }

    /// Whether each result of which a line is stored has an entry among `pairs`, which that
    /// line is made of.
    pub(super) fn is_named(&self, pairs: Option<&[Option<Entry<'_>>]>) -> bool {
        let entry = |place: &usize| *pairs?.get(place.checked_sub(1)?)?;
        self.marked().iter().all(|place| entry(place).is_some())
    }

    /// Returns the orders with each result that is held back as `line` has it.
    fn orders_of(&self, line: impl Fn(&Unit) -> Option<Unit>) -> Vec<Order<'a>> {
        let held = self.segments();
        let is_held = |unit: &Unit| unit.segments.iter().any(|place| held.contains(place));
        let mut left = self.orders.to_vec();
        for order in &mut left {
            let units = std::mem::take(&mut order.units).into_iter();
            let units = units.filter_map(|unit| {
                if is_held(&unit) {
                    line(&unit)
                } else {
                    Some(unit)
                }
            });
            order.units = units.collect();
            order.withdrawn.retain(|unit| !is_held(unit));
        }
        left.retain(|order| !(order.units.is_empty() && order.withdrawn.is_empty()));
        left
    }

    /// Returns what the failures queue knows `unit` by when it is held back, and whether
    /// others are held back with it. One that is held back with another alone has no entry.
    pub(super) fn of(&self, unit: &Unit) -> Option<(&str, bool)> {
        let mut own = self.results.iter().filter(|one| !one.is_beside);
        let one = own.find(|one| one.segments == unit.segments)?;
        Some((one.key.as_str(), !one.beside.is_empty()))
    }

    /// Leaves those alone of which it is known which result that stands they speak against,
    /// and those that the message alone shows to be wrong.
    pub(super) fn keep_disputing(&mut self) {
        let names = |refusal: &Refusal| refusal.why.names_what_stands();
        (self.results).retain(|one| one.refusal.as_ref().is_none_or(names));
    }

    /// Returns the first OBX of each result of which a line is stored.
    fn marked(&self) -> BTreeSet<usize> {
        let units = self.settled();
        let held = self.segments();
        let units = units.iter().flat_map(|order| &order.units);
        let firsts = units.filter_map(|unit| unit.segments.first().copied());
        firsts.filter(|first| held.contains(first)).collect()
    }
}

/// Returns the place of the first OBX of `unit`.
fn first_of(unit: &Unit) -> Location {
    Location::segment("OBX", unit.segments.first().copied().unwrap_or(1))
}

/// Returns what tells the result `unit` of an order from every other: its test, and all it
/// says when it is refused for what stands. One that the message alone shows to be wrong is
/// one question to the laboratory whatever it says, for each time it was measured at.
fn named(unit: &Unit, is_refused: bool) -> String {
    let told: Vec<String> = if is_refused {
        let numbers = unit.said.quantities.as_ref();
        let is_number = |one: &&Digest| numbers.is_some_and(|own| own.written.contains(*one));
        let told = unit.said.content.iter().filter(|one| !is_number(one));
        let numbers = numbers.map(|numbers| &numbers.value);
        told.chain(numbers).map(Digest::to_string).collect()
    } else {
        let times = unit
            .measured
            .iter()
            .flat_map(|time| time.from.iter().chain(&time.to));
        times.map(Digest::to_string).collect()
    };
    let told = Digest::of(told.join(":").as_bytes());
    let taken_back = if unit.withdraws { "/taken-back" } else { "" };
    format!("{}/{told}{taken_back}", unit.said.what)
}

impl Settling<'_> {
    /// Leaves the entries of what `held` holds back out of what is stored of `bundle`, the
    /// message's. `pairs` are the entries of each OBX.
    ///
    /// # Errors
    ///
    /// Returns the refusal of entries that are not told apart for certain.
    pub(super) fn hold(
        &mut self,
        held: &Held<'_, '_>,
        (bundle, pairs): (&Value, Option<&[Option<Entry<'_>>]>),
    ) -> Result<(), Unsettled> {
        let segments = held.segments();
        self.marked = held.marked();
        self.drop_lines(segments.difference(&self.marked.clone()), pairs)?;
        self.dropped_results.extend(&self.marked);
        if !segments.is_empty() {
            // A result that is not stored makes no report partial.
            self.unfinished = unfinished(&without(bundle, &self.dropped_urls));
        }
        self.listing.past.extend(segments);
        Ok(())
    }

    /// Passes over each report of `bundle` whose every result is held back or taken back,
    /// and that carries no change, neither of this delivery nor of an earlier one.
    pub(super) fn pass_held(&mut self, bundle: &Value) {
        for (place, _, report) in of_kind(bundle, REPORT) {
            let mut results = listed(report).peekable();
            if results.peek().is_some()
                && results.all(|url| self.dropped_urls.contains(url))
                && !self.corrected.contains_key(&place)
                && !self.carriers.contains(&place)
            {
                self.passed.insert(place);
                self.dropped.insert(place);
            }
        }
    }

    /// Returns the results of the message that are held back.
    pub(in crate::hl7v2) fn held(&self) -> &[HeldBack] {
        &self.held
    }

    /// Has a message that was stored before be told again of `held`, which its first delivery
    /// held back.
    pub(in crate::hl7v2) fn hold_again(&mut self, held: Vec<HeldBack>) {
        self.held = held;
    }
}

impl Face {
    /// Tells apart what the first delivery of a message, which was stored before, `held` back
    /// from the first it did not: that one was stored, and a later message speaks against it.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Unstored`] when the failures queue, which knows them, cannot be
    /// read.
    pub(in crate::hl7v2) async fn held_before(
        &self,
        held: &[HeldBack],
    ) -> Result<(Vec<HeldBack>, Option<Refusal>), Settled> {
        let keys: Vec<String> = held.iter().map(|one| one.key.clone()).collect();
        let Some(queue) = self.failures.as_deref().filter(|_| !keys.is_empty()) else {
            return Ok((held.to_vec(), None));
        };
        let listed = queue.held(Lane::Hl7v2, &keys).await.map_err(|error| {
            tracing::warn!(reason = %crate::indicators::reason(&error), "whether a result was held back before could not be read");
            Settled::Unstored
        })?;
        let (before, since): (Vec<HeldBack>, Vec<HeldBack>) = (held.iter().cloned())
            .partition(|one| one.refusal.is_none() || listed.contains(&one.key));
        let since = since.into_iter().find_map(|one| one.refusal);
        Ok((before, since))
    }

    /// Lists what is `held` back of `message` in the failures queue, `rest` being what became
    /// of its other results. That comes before anything is stored or changed for it, so none is
    /// missing from the record and the queue both.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Unstored`] when the queue cannot keep one.
    pub(in crate::hl7v2) async fn list_held(
        &self,
        message: &Message,
        (held, rest): (&[HeldBack], &str),
    ) -> Result<(), Settled> {
        let Some(queue) = self.failures.as_deref() else {
            return Ok(());
        };
        let control = message.control_id().unwrap_or_default();
        let kind = [message.message_type(1), message.message_type(2)];
        let kind: Vec<&str> = kind.into_iter().flatten().collect();
        let open: Vec<Open> = held.iter().filter_map(|one| one.open(rest)).collect();
        let listed = failed::held(queue, (control, &kind.join("^")), &open).await;
        listed.map_err(|error| {
            tracing::warn!(reason = %crate::indicators::reason(&error), "a result that is held back could not be kept in the failures queue");
            Settled::Unstored
        })
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;
    use ferrobridge_hl7v2::parse::{Location, Message};
    use fhir_types::codec::Value;

    use super::{Fault, Held, OTHERS_KEPT, leaves_some};
    use crate::hl7v2::correction::read::orders;
    use crate::hl7v2::correction::refusal::{Reach, Refusal, Why};
    use crate::hl7v2::status;
    use crate::identity::store::MemoryStore;

    /// A message with one order for each of `orders`: its number, and the lines of its
    /// results.
    fn message(orders: &[(&str, &[&str])]) -> Message {
        let orders = orders.iter().map(|(number, lines)| {
            let lines = lines.iter().map(|line| format!("OBX|1|NM|{line}\r"));
            let lines: String = lines.collect();
            format!("OBR|1||{number}|PANEL^Panel^L\r{lines}")
        });
        let orders: String = orders.collect();
        let header = "MSH|^~\\&|LAB|NORTHLAB|||20260925||ORU^R01|M-1|P|2.5.1";
        let text = format!("{header}\r{orders}");
        lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message
    }

    /// The refusal of the results at `results` for `why`.
    fn refused(why: Why, results: &[usize]) -> Refusal {
        let first = results.first().copied().unwrap_or(1);
        Refusal {
            results: results.to_vec(),
            reach: Reach::Result,
            ..Refusal::new(why, ("OBX", first, 11))
        }
    }

    #[test]
    fn a_result_is_held_back_whole_and_the_others_are_left() {
        let message = message(&[(
            "F-1",
            &[
                "K^K^L||5.4||||||F",
                "K^K^L||more||||||F",
                "Na^Na^L||128||||||F",
            ],
        )]);
        let store = MemoryStore::default();
        let zones = Zones::of(&message, None);
        let found = orders(&message, ("LAB", "NORTHLAB"), &store, &zones);
        let mut held = Held::new(&message, &found, &store);
        assert!(held.refusal(&refused(Why::OlderThanAbsent, &[1, 2])));
        let left: Vec<usize> = (held.left().iter())
            .flat_map(|order| &order.units)
            .flat_map(|unit| unit.segments.clone())
            .collect();
        assert_eq!(vec![3], left);
        let [one] = held.results.as_slice() else {
            panic!("one result: {:?}", held.results);
        };
        assert!(
            one.text()
                .starts_with("only a part of this message is stored")
        );
        let open = one.open(OTHERS_KEPT).expect("it is listed");
        assert_eq!("result-already-final", open.code);
        assert!(open.reason.starts_with("OBX[1]-11: "), "{}", open.reason);
        assert!(!open.reason.contains("5.4"), "{}", open.reason);
        assert!(
            !held.refusal(&refused(Why::AlreadyFinal, &[3])),
            "nothing would be left"
        );
    }

    #[test]
    fn what_is_of_the_message_holds_nothing_back() {
        let message = message(&[("F-1", &["K^K^L||5.4||||||C", "Na^Na^L||128||||||F"])]);
        let store = MemoryStore::default();
        let zones = Zones::of(&message, None);
        let found = orders(&message, ("LAB", "NORTHLAB"), &store, &zones);
        let mut held = Held::new(&message, &found, &store);
        assert!(!held.refusal(&Refusal::new(Why::Unnumbered, ("OBR", 1, 3))));
        assert!(held.results.is_empty());
    }

    #[test]
    fn no_message_is_stored_in_part_when_an_order_has_no_number() {
        let store = MemoryStore::default();
        for (number, expected) in [("F-2", true), ("", false)] {
            let line: &[&str] = &["K^K^L||5.4||||||F"];
            let message = message(&[("F-1", line), (number, line)]);
            let zones = Zones::of(&message, None);
            let found = orders(&message, ("LAB", "NORTHLAB"), &store, &zones);
            let held = Held::new(&message, &found, &store);
            assert_eq!(expected, held.is_possible(Some(&[None, None])), "{number}");
            assert!(!held.is_possible(None), "the entries are not told apart");
        }
    }

    #[test]
    fn a_line_needs_an_entry_to_be_made_of() {
        let message = message(&[("F-1", &["K^K^L||5.4", "Na^Na^L||128||||||F"])]);
        let store = MemoryStore::default();
        let zones = Zones::of(&message, None);
        let found = orders(&message, ("LAB", "NORTHLAB"), &store, &zones);
        let mut held = Held::new(&message, &found, &store);
        assert!(held.is_named(Some(&[None, None])), "nothing is held back");
        assert!(held.fault(&Fault::Status(status::Fault::Unstated(vec![1]))));
        let result = Value::Null;
        assert!(held.is_named(Some(&[Some((0, "urn:k", &result)), None])));
        assert!(!held.is_named(Some(&[None, Some((0, "urn:na", &result))])));
    }

    #[test]
    fn a_fault_of_every_result_or_of_another_segment_leaves_none() {
        let message = message(&[("F-1", &["K^K^L||5.4||||||F", "Na^Na^L||128||||||F"])]);
        let lost = |places: &[(&'static str, usize)]| {
            let places = places.iter();
            let places = places.map(|(id, at)| Location::segment(id, *at).with_field(5));
            [Fault::Lost(places.collect())]
        };
        assert!(leaves_some(&message, &lost(&[("OBX", 1)])));
        assert!(!leaves_some(&message, &lost(&[("OBX", 1), ("OBX", 2)])));
        assert!(!leaves_some(&message, &lost(&[("PID", 1)])));
    }
}
