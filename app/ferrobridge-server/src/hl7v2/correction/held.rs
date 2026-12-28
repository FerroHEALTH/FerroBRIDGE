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
use std::collections::BTreeSet;

use ferrobridge_hl7v2::ack::Error;
use ferrobridge_hl7v2::parse::{Location, Message};
use ferrobridge_operator_api::failures::Lane;
use fhir_types::codec::Value;

use super::answer::of_result;
use super::bundle::{Entry, listed, of_kind, unfinished, without};
use super::read::{Order, Unit};
use super::refusal::{Refusal, Unsettled, Why};
use super::stored::{REPORT, Settling};
use crate::hl7v2::answer::{Settled, left_aside};
use crate::hl7v2::known::open::Open;
use crate::hl7v2::status;
use crate::hl7v2::{Face, failed};
use crate::identity::placed::{Digest, Key};
use crate::identity::result::ResultRecord;
use crate::identity::store::Store;

/// What the sender is told before the reason a result is held back.
const IN_PART: &str = "only a part of this message is stored, and this result is not in it";

/// What a person is told after that reason.
const ASK: &str = "The other results of its message are handled on their own. No value is named here: the laboratory has the message, by its number (MSH-10)";

/// What the message alone shows to be wrong with some of its results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Their status contradicts their value, or they have none.
    Status(status::Fault),
    /// They say that a result sent before is final now and nothing else (OBX-11 `U`), by the
    /// place of each OBX from one.
    StatusAlone(Vec<usize>),
    /// Their value or a code of theirs reaches no resource.
    Lost(Vec<Location>),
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
            Self::Lost(places) => places.clone(),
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
            Self::Lost(places) => Settled::Lost(places),
        }
    }

    /// Returns the reason code and the reason of one result that is held back for it.
    const fn reason(&self) -> (&'static str, &'static str) {
        match self {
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
            Self::Lost(_) => (
                "value-lost",
                "it holds a value or a code this receiver cannot store: read this result at the laboratory",
            ),
        }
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
}

impl HeldBack {
    /// Returns the warning its sender gets.
    pub(in crate::hl7v2) fn told(&self) -> Error {
        left_aside(self.at.clone(), &self.text())
    }

    /// Returns where it is, and what its sender is told of it.
    pub(in crate::hl7v2) fn text(&self) -> String {
        format!("{IN_PART}: {}", self.reason)
    }

    /// Returns the places that show it.
    pub(in crate::hl7v2) fn places(&self) -> &[Location] {
        &self.at
    }

    /// Returns what the failures queue lists of it.
    pub(in crate::hl7v2) fn open(&self) -> Open {
        let places: Vec<String> = self.at.iter().map(ToString::to_string).collect();
        Open {
            key: self.key.clone(),
            code: self.code,
            reason: Cow::Owned(format!(
                "{}: this result was not stored from this message: {}. {ASK}",
                places.join(", "),
                self.reason
            )),
            composition: None,
        }
    }
}

/// The results of a message that are held back, found one after the other.
pub(super) struct Held<'o, 'a> {
    /// The orders of the message.
    orders: &'o [Order<'a>],
    /// What takes the digests.
    store: &'o dyn Store,
    /// Those that are held back.
    pub(super) results: Vec<HeldBack>,
}

impl<'o, 'a> Held<'o, 'a> {
    /// Returns the results of `orders` of which none is held back yet, whose digests
    /// `store` takes.
    pub(super) const fn new(orders: &'o [Order<'a>], store: &'o dyn Store) -> Self {
        Self {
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

    /// Holds back each result with an OBX among `sequences`, which `at` shows for the
    /// `reason` with its code. Answers whether the message has another one left, and each
    /// of these was one that was not held back yet.
    fn add(
        &mut self,
        sequences: &BTreeSet<usize>,
        at: &[Location],
        (code, reason): (&'static str, &Cow<'static, str>),
        refusal: Option<&Refusal>,
    ) -> bool {
        let before = self.segments();
        let mut found = BTreeSet::new();
        for order in self.orders {
            let Some((issuer, number)) = order.number else {
                continue;
            };
            let claim = Key::of::<ResultRecord>(self.store, issuer, number).claim();
            for unit in order.units.iter().chain(&order.withdrawn) {
                let is_meant = |place: &usize| sequences.contains(place) && !before.contains(place);
                if !unit.segments.iter().any(is_meant) {
                    continue;
                }
                found.extend(&unit.segments);
                let is_own =
                    |at: &&Location| at.segment == "OBX" && unit.segments.contains(&at.sequence);
                let mut places: Vec<Location> = at.iter().filter(is_own).cloned().collect();
                if places.is_empty() {
                    let first = unit.segments.first().copied().unwrap_or(1);
                    places.push(Location::segment("OBX", first));
                }
                self.results.push(HeldBack {
                    segments: unit.segments.clone(),
                    at: places,
                    code,
                    reason: reason.clone(),
                    key: format!("result-not-stored/{claim}/{}", named(unit)),
                    refusal: refusal.cloned(),
                });
            }
        }
        !found.is_empty() && sequences.is_subset(&found) && !self.left().is_empty()
    }

    /// Holds back the results `fault` names, and answers as [`Held::add`] does.
    pub(super) fn fault(&mut self, fault: &Fault) -> bool {
        let places = fault.places();
        let before = self.segments();
        let sequences: BTreeSet<usize> = places.iter().map(|at| at.sequence).collect();
        let sequences: BTreeSet<usize> = sequences.difference(&before).copied().collect();
        let (code, reason) = fault.reason();
        let reason = Cow::Borrowed(reason);
        sequences.is_empty() || self.add(&sequences, &places, (code, &reason), None)
    }

    /// Holds back the results of `refusal`, and answers as [`Held::add`] does. It is `false`
    /// for one that is of the whole message.
    pub(super) fn refusal(&mut self, refusal: &Refusal) -> bool {
        let (segment, sequence, field) = refusal.at;
        let at = Location::segment(segment, sequence).with_field(field);
        let (code, reason) = of_held(refusal.why);
        let reason = match refusal.named_devices() {
            Some(devices) => Cow::Owned(format!("{reason}{devices}")),
            None => Cow::Borrowed(reason),
        };
        let results = refusal.results.iter().copied().collect();
        self.add(&results, &[at], (code, &reason), Some(refusal))
    }

    /// Returns the orders with the results that are not held back, without those that have
    /// none left.
    pub(super) fn left(&self) -> Vec<Order<'a>> {
        let held = self.segments();
        let is_left = |unit: &Unit| !unit.segments.iter().any(|place| held.contains(place));
        let mut left = self.orders.to_vec();
        for order in &mut left {
            order.units.retain(is_left);
            order.withdrawn.retain(is_left);
        }
        left.retain(|order| !(order.units.is_empty() && order.withdrawn.is_empty()));
        left
    }
}

/// Returns what tells the result `unit` of an order from every other: its test, and all it
/// says.
fn named(unit: &Unit) -> String {
    let content: Vec<String> = unit.said.content.iter().map(Digest::to_string).collect();
    let content = Digest::of(content.join(":").as_bytes());
    let taken_back = if unit.withdraws { "/taken-back" } else { "" };
    format!("{}/{content}{taken_back}", unit.said.what)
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
        self.drop_lines(segments.iter(), pairs)?;
        if !segments.is_empty() {
            // A result that is not stored makes no report partial.
            self.unfinished = unfinished(&without(bundle, &self.dropped_urls));
        }
        self.listing.past.extend(segments);
        Ok(())
    }

    /// Passes over each report of `bundle` whose every result is held back or taken back,
    /// and that carries no change.
    pub(super) fn pass_held(&mut self, bundle: &Value) {
        for (place, _, report) in of_kind(bundle, REPORT) {
            let mut results = listed(report).peekable();
            if results.peek().is_some()
                && results.all(|url| self.dropped_urls.contains(url))
                && !self.corrected.contains_key(&place)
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

    /// Lists what `results` holds back of `message` in the failures queue. That comes
    /// before the others are stored, so none is missing from the record and the queue both.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Unstored`] when the queue cannot keep one.
    pub(in crate::hl7v2) async fn list_held(
        &self,
        message: &Message,
        results: &Settling<'_>,
    ) -> Result<(), Settled> {
        let Some(queue) = self.failures.as_deref() else {
            return Ok(());
        };
        let control = message.control_id().unwrap_or_default();
        let kind = [message.message_type(1), message.message_type(2)];
        let kind: Vec<&str> = kind.into_iter().flatten().collect();
        let listed = failed::held(queue, (control, &kind.join("^")), results.held()).await;
        listed.map_err(|error| {
            tracing::warn!(reason = %crate::indicators::reason(&error), "a message is not stored: a result that is held back could not be kept in the failures queue");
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

    use super::{Fault, Held, leaves_some};
    use crate::hl7v2::correction::read::orders;
    use crate::hl7v2::correction::refusal::{Reach, Refusal, Why};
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
        let mut held = Held::new(&found, &store);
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
        let open = one.open();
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
        let mut held = Held::new(&found, &store);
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
            let held = Held::new(&found, &store);
            assert_eq!(expected, held.is_possible(Some(&[None, None])), "{number}");
            assert!(!held.is_possible(None), "the entries are not told apart");
        }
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
