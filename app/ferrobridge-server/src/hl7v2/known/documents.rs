// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The document of a message, held against the ones the bridge stored.
//!
//! A sender can send a letter when it is dictated and again when it is signed,
//! both as a new document (T02) under one number. A signature (TXA-17) makes a new
//! version of the composition, and so does another status before it from a newer
//! message. An older copy that arrives late changes nothing. The availability (TXA-19) goes
//! before both: a letter that its sender cancels leaves the record ([`super::cancelled`]).
//! No specification governs what a receiver does with a document that comes again: our own
//! design.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeSet;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use fhir_types::codec::Value;

use super::beside::Beside;
use super::cancelled::Cancelled;
use super::document_since::{Since, since, since_before};
use super::one_letter::{Letters, several};
use super::{About, New, Note, Refusal, Settling, Unsettled, Why, answer, first, row};
use crate::facade::Facade;
use crate::facade::ingest::{Ingest, Update};
use crate::facade::ingest::finish::Earlier;
use crate::hl7v2::author::is_same;
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::exchange::Run;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::origin::person;
use crate::hl7v2::said::{component, digest, named, number};
use crate::hl7v2::times::instant;
use crate::identity::document::{Availability, Completion, Document, Documents, Level};
use crate::identity::placed::{self, Key};
use crate::identity::store::{Store, StoreError};

/// The R4 type a document is mapped as.
pub(super) const DOCUMENT: &str = "DocumentReference";

/// The header of a document.
const TXA: &str = "TXA";

/// The unique document number in it.
const NUMBER: usize = 12;

/// When the activity it describes took place.
const ACTIVITY: usize = 4;

/// Who wrote it.
const WRITER: usize = 9;

/// Who is asked to sign it.
const SIGNER: usize = 10;

/// Who signed it, and when.
const SIGNED: usize = 22;

/// The codes of HL7 table 0271 for a document that is signed: authenticated and legally
/// authenticated.
const IS_SIGNED: [&str; 2] = ["AU", "LA"];

/// The number of its parent document.
const PARENT: usize = 13;

/// The completion status of the document.
const COMPLETION: usize = 17;

/// Whether the document is available for patient care.
const AVAILABILITY: usize = 19;

/// What the digest of all a message says of a document is taken for.
const CONTENT: &str = "placed.document.content";

/// What a message does to the document stored under its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plan {
    /// The record holds what it says, or something newer.
    Pass,
    /// It is the next version of the document.
    Change,
    /// It takes the document out of the record.
    Withdraw,
    /// It is another document, or one nobody can place, so a person looks.
    Refuse(Why),
}

/// Returns what the document `said` does to the one `held` under its number.
///
/// What came before is passed over. For the rest the level of the status
/// (TXA-17) decides, and the time of the message (MSH-7) where that does not:
///
/// | The level | A newer message | An older one | No telling |
/// |---|---|---|---|
/// | higher | change | change | change |
/// | the same, another status | change | pass | refuse |
/// | the same status | refuse | refuse | refuse |
/// | lower | refuse | pass | refuse |
///
/// One of the same time is a late copy when its level is lower. No version has
/// a higher level than the one that stands, so a step up is never a late copy.
///
/// Another availability than the one that stands decides before all that ([`moved`]).
pub(super) fn decide(held: &Document, said: &Document) -> Plan {
    if held.content == said.content {
        // A release that did not know the availability stored a cancel as a letter.
        let is_kept = is_cancel(said) && held.availability.is_none();
        return if is_kept { Plan::Withdraw } else { Plan::Pass };
    }
    let time = said.at.zip(held.at).map(|(said, held)| said.cmp(&held));
    let is_known = held.before.contains(&said.content);
    if let Some(plan) = moved(held, said, (time, is_known)) {
        return plan;
    }
    if is_known {
        return Plan::Pass;
    }
    let (Some(stood), Some(says)) = (held.completion, said.completion) else {
        return Plan::Refuse(Why::DocumentNumber);
    };
    match (says.level().cmp(&stood.level()), time) {
        (Ordering::Greater, _) => Plan::Change,
        (Ordering::Equal, Some(Ordering::Greater)) if says != stood => Plan::Change,
        (Ordering::Equal, Some(Ordering::Less)) if says != stood => Plan::Pass,
        (Ordering::Less, Some(Ordering::Less | Ordering::Equal)) => Plan::Pass,
        _ => Plan::Refuse(Why::DocumentNumber),
    }
}

/// Returns what `said` does to the letter `held` for its availability (TXA-19), `None` when
/// both have the same one. `time` holds the time of the message against that of the letter,
/// and `is_known` says that an earlier version said the same.
///
/// | The letter | The message | A newer one, or one of the same time | An older one | No telling |
/// |---|---|---|---|---|
/// | cancelled | cancels it again | pass | pass | pass |
/// | cancelled, obsolete | anything else | refuse | pass | refuse |
/// | any other | cancels it | withdraw | refuse | withdraw |
/// | available, unavailable | obsolete | change | refuse | change |
/// | available | unavailable | change | pass | refuse |
/// | unavailable | available | change | pass | refuse |
///
/// What an earlier version said is a late copy, unless its message is newer. One that makes a
/// letter available again never takes a step back from its signature.
// NOTE: HL7 v2.5.1 §9.2.1.3 has a canceled document "removed" from the record "with no
// replacement", and §9.2.1.10 an obsolete one replaced by another: neither comes back.
fn moved(
    held: &Document,
    said: &Document,
    (time, is_known): (Option<Ordering>, bool),
) -> Option<Plan> {
    let of = |one: &Document| one.availability.unwrap_or(Availability::Available);
    let (stands, says) = (of(held), of(said));
    let is_older = time == Some(Ordering::Less);
    let is_late = is_older || is_known && time != Some(Ordering::Greater);
    Some(match (stands, says) {
        (Availability::Canceled, Availability::Canceled) => Plan::Pass,
        (stands, says) if stands == says => return None,
        (Availability::Canceled | Availability::Obsolete, says)
            if says != Availability::Canceled =>
        {
            if is_late {
                Plan::Pass
            } else if stands == Availability::Canceled {
                Plan::Refuse(Why::DocumentCancelled)
            } else {
                Plan::Refuse(Why::DocumentObsolete)
            }
        }
        (_, Availability::Canceled | Availability::Obsolete) if is_older => {
            Plan::Refuse(Why::DocumentNewer)
        }
        (_, Availability::Canceled) => Plan::Withdraw,
        (_, Availability::Obsolete) => Plan::Change,
        _ if is_late => Plan::Pass,
        _ if time.is_none() => Plan::Refuse(Why::DocumentNumber),
        (_, Availability::Available) if level(said) < level(held) => {
            Plan::Refuse(Why::DocumentNumber)
        }
        _ => Plan::Change,
    })
}

/// Returns the level of the status of `document`, `None` without one of the table.
fn level(document: &Document) -> Option<Level> {
    document.completion.map(Completion::level)
}

/// Remembers `document` under the number `key`, in the place of what was remembered of it.
///
/// Answers `false` when another replica changed the row meanwhile.
///
/// # Errors
///
/// Returns [`StoreError`] when the row cannot be read or written.
pub(super) async fn remember(
    facade: &Facade,
    key: &Key,
    document: Document,
) -> Result<bool, StoreError> {
    let (after, mut held) = row::<Documents>(facade, key).await?;
    held.documents
        .retain(|one| one.reference != document.reference);
    held.documents.push(document);
    placed::write(facade.store(), key, &held, after).await
}

/// Whether `said` cancels its document.
pub(super) fn is_cancel(said: &Document) -> bool {
    said.availability == Some(Availability::Canceled)
}

/// Returns `said` as what follows `held`: the same document, with all that was said of it before.
fn after(held: Document, said: Document) -> Document {
    let mut before = held.before;
    before.push(held.content);
    Document {
        reference: held.reference,
        version: held.version,
        at: said.at.max(held.at),
        before,
        ..said
    }
}

/// Returns the refusal of a document for `why`, shown by the field `at`.
fn refused(why: Why, at: Location) -> Unsettled {
    Unsettled::Refused(Box::new(Refusal::new(why, at)))
}

/// Returns all `message` says of its document, but the number of the document
/// and the counters of its segments.
fn content(message: &Message) -> impl Iterator<Item = String> + '_ {
    message
        .segments()
        .iter()
        .filter(|segment| ["TXA", "OBX", "NTE"].contains(&segment.id()))
        .flat_map(|segment| {
            named(segment).filter(|(position, _)| {
                *position != 1 && !(segment.id() == TXA && *position == NUMBER)
            })
        })
        .map(|(_, text)| text)
}

/// Returns what `message` says of its document, which no resource holds yet.
fn said(store: &dyn Store, message: &Message, zones: &Zones<'_>) -> Document {
    let coded = |field| first(message, TXA).and_then(|header| component(header, field, 1));
    let made = message.header().and_then(|header| header.text(7));
    Document {
        reference: String::new(),
        content: digest(store, CONTENT, content(message)),
        completion: coded(COMPLETION).and_then(Completion::of),
        availability: coded(AVAILABILITY).and_then(Availability::of),
        at: made.and_then(|made| instant(made, zones)),
        version: None,
        before: Vec::new(),
    }
}

/// Whether `document`, the resource of a letter, has the time its composition
/// starts at.
fn names_time(document: &Value) -> bool {
    let period = document
        .get("context")
        .and_then(|context| context.get("period"));
    period.is_some_and(|period| period.get("start").is_some())
}

/// Returns the place of each person `header` names as a writer (TXA-9) after the
/// first one.
fn other_writers(header: &Segment) -> impl Iterator<Item = Location> + '_ {
    let named = header.field(WRITER).map(Field::repetitions);
    let people = (1_usize..)
        .zip(named.unwrap_or_default())
        .filter_map(|(repetition, one)| Some((repetition, person(one)?)));
    let author = header
        .field(WRITER)
        .and_then(|field| person(field.repetitions().first()?));
    people
        .skip_while(|(repetition, _)| *repetition == 1)
        .filter(move |(_, one)| !author.as_ref().is_some_and(|author| is_same(author, one)))
        .map(|(repetition, _)| Location {
            repetition: Some(repetition),
            ..Location::segment(TXA, 1).with_field(WRITER)
        })
}

/// Returns the place of each person `header` names as one who signed the document and who is
/// not its author: in TXA-22, and in TXA-10 of a signed one that leaves TXA-22 empty.
// NOTE: HL7 v2.5.1 §9.6.1.22 requires TXA-22 of a document that is AU or LA, and §9.6.1.10 has
// TXA-10 name who is to sign: taking the second for the first is our own design.
fn other_signers(header: &Segment) -> impl Iterator<Item = Location> + '_ {
    let named = |field: usize| {
        let people = header.field(field).map(Field::repetitions);
        (1_usize..)
            .zip(people.unwrap_or_default())
            .filter_map(|(repetition, one)| Some((repetition, person(one)?)))
    };
    let author = named(WRITER).find(|(repetition, _)| *repetition == 1);
    let is_signed = component(header, COMPLETION, 1).is_some_and(|code| IS_SIGNED.contains(&code));
    let field = if named(SIGNED).next().is_none() && is_signed {
        SIGNER
    } else {
        SIGNED
    };
    named(field)
        .filter(move |(_, one)| {
            !author
                .as_ref()
                .is_some_and(|(_, author)| is_same(author, one))
        })
        .map(move |(repetition, _)| Location {
            repetition: Some(repetition).filter(|repetition| *repetition > 1),
            ..Location::segment(TXA, 1).with_field(field)
        })
}

/// Returns what the letter of `header` that is mapped as `document` does not keep or state, each
/// with its place: the people beside its author, and its time.
fn left_unsaid(header: &Segment, document: &Value) -> Vec<(Location, Note)> {
    let undated = (!names_time(document)).then(|| {
        let at = Location::segment(TXA, 1).with_field(ACTIVITY);
        (at, Note::UndatedDocument)
    });
    let writers = other_writers(header).map(|at| (at, Note::AnotherWriter));
    let signers = other_signers(header).map(|at| (at, Note::AnotherSigner));
    writers.chain(signers).chain(undated).collect()
}

impl<'f> Settling<'f> {
    /// Notes for the sender and for a person that the message does what `plan` says to a document
    /// that somebody else changed, shown by the field `at`.
    fn tell_since(&mut self, (since, plan): (Since, Plan), at: &Location) {
        let (version, is_told) = match since {
            Since::Same => return,
            Since::Changed(version) => (version, true),
            Since::Unclear(version) => (version, false),
        };
        let (note, (code, reason)) = match (plan == Plan::Withdraw, is_told) {
            (false, true) => (Note::DocumentChanged, answer::DOCUMENT_CHANGED),
            (false, false) => (Note::DocumentUnclear, answer::DOCUMENT_UNCLEAR),
            (true, true) => (Note::CancelledChanged, answer::CANCELLED_CHANGED),
            (true, false) => (Note::CancelledUnclear, answer::CANCELLED_UNCLEAR),
        };
        self.notes.push((at.clone(), note));
        self.open.push(Open {
            key: format!("{code}/{version}"),
            code,
            reason: Cow::Borrowed(reason),
            composition: Some(version),
        });
    }

    /// Notes for the sender and for a person that the message goes to the letter `update` is
    /// about, since those in `gone`, which had its number too, were deleted in the record.
    fn tell_of_one_left(&mut self, gone: &[String], update: &Update, at: &Location) {
        if gone.is_empty() {
            return;
        }
        self.notes.push((at.clone(), Note::OneLeft));
        let (code, reason) = answer::ONE_LEFT;
        let left = &update.binding.versioned_object_uid;
        self.open.push(Open {
            key: format!("{code}/{left}"),
            code,
            reason: Cow::Owned(format!(
                "{reason}. The one that is left is {left}, and deleted is {}",
                gone.join(" and ")
            )),
            composition: Some(left.clone()),
        });
    }

    /// Notes for the sender and for a person that another patient has a letter under the number
    /// `key` of the letter `said`, shown by the field `at`.
    fn tell_of_another(&mut self, (key, said): (&Key, &Document), at: &Location) {
        self.notes.push((at.clone(), Note::OtherPatient));
        let (code, reason) = answer::OTHER_PATIENT;
        self.open.push(Open {
            key: format!("{}/{}", key.claim(), said.content),
            code,
            reason: Cow::Borrowed(reason),
            composition: None,
        });
    }

    /// Holds the document of the message, which the commit `earlier` of it stored already, against
    /// the version before the one that made: nobody heard of a change in that, since the answer
    /// to that delivery was lost.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a CDR that does not answer.
    pub(in crate::hl7v2) async fn look_before(
        &mut self,
        facade: &Facade,
        ingest: &Ingest<'_>,
        earlier: &Earlier,
    ) -> Result<(), Unsettled> {
        // A cancel was held against the version before the deletion already.
        let (Some((_, update)), Some((held, at))) = (&self.next, self.followed.take()) else {
            return Ok(());
        };
        let made = earlier.version_of(&update.binding.versioned_object_uid);
        self.forget_changed();
        if let Some(made) = made {
            let since = since_before(facade, ingest, &held, made).await?;
            self.tell_since((since, Plan::Change), &at);
        }
        Ok(())
    }

    /// Leaves out what is told of a document that somebody else changed: for a message that is
    /// stored already, what stands now is what it stored.
    fn forget_changed(&mut self) {
        let of_a_change = [
            Note::DocumentChanged,
            Note::DocumentUnclear,
            Note::CancelledChanged,
            Note::CancelledUnclear,
        ];
        self.notes.retain(|(_, note)| !of_a_change.contains(note));
        let codes = [
            answer::DOCUMENT_CHANGED.0,
            answer::DOCUMENT_UNCLEAR.0,
            answer::CANCELLED_CHANGED.0,
            answer::CANCELLED_UNCLEAR.0,
        ];
        self.open.retain(|open| !codes.contains(&open.code));
    }

    /// Holds the document of the message against the one stored under its
    /// number for the same patient.
    pub(super) async fn document(
        &mut self,
        facade: &'f Facade,
        ingest: &Ingest<'_>,
        About {
            message,
            bundle,
            zones,
            sender,
            underway,
            latest,
            ..
        }: About<'_>,
        run: Run,
    ) -> Result<(), Unsettled> {
        let entries = of_kind(bundle, DOCUMENT);
        let Some(header) = first(message, TXA) else {
            return Ok(());
        };
        let mut record = said(facade.store(), message, zones);
        let entry = entries.first();
        // A cancel needs no text, and without one the maps write no document.
        self.is_bare = entry.is_none() && is_cancel(&record);
        if entry.is_none() && !self.is_bare {
            return Ok(());
        }
        let position = entry.map(|(position, ..)| *position);
        self.brought.extend(position);
        if named(header).any(|(field, _)| field == PARENT) {
            let at = Location::segment(TXA, 1).with_field(PARENT);
            self.notes.push((at, Note::Parent));
        }
        let at = Location::segment(TXA, 1).with_field(NUMBER);
        let Some((issuer, number)) = number(header, NUMBER, sender) else {
            if is_cancel(&record) {
                return Err(refused(Why::DocumentUnfound, at));
            }
            self.notes.push((at, Note::Unnumbered));
            let told = entry.map(|(_, _, resource)| left_unsaid(header, resource));
            self.notes.extend(told.unwrap_or_default());
            return Ok(());
        };
        let key = Key::of::<Documents>(facade.store(), issuer, number);
        let claimed = BTreeSet::from([key.claim()]);
        self.claim((facade, underway), &claimed, (run, latest), &at)
            .await?;
        let earlier = underway.let_go(&claimed);
        let (_, held) = row::<Documents>(facade, &key).await?;
        let asked = (ingest, bundle, run);
        let mut letters = Letters::of(facade, asked, (held.documents, &record)).await?;
        let about = letters.one(ingest, &record).await?;
        let about = about.map_err(|letters| several(&letters, &key, at.clone()))?;
        if let Some((document, mut update)) = about {
            match decide(&document, &record) {
                Plan::Pass => {
                    self.passed.extend(position);
                    return Ok(());
                }
                Plan::Refuse(why) => return Err(refused(why, at)),
                plan @ (Plan::Change | Plan::Withdraw) => {
                    self.tell_of_one_left(&letters.gone, &update, &at);
                    let asked = (&mut *update, plan == Plan::Withdraw);
                    let since = since(facade, ingest, &document, asked).await?;
                    self.tell_since((since, plan), &at);
                    update.withheld = document
                        .availability
                        .is_some_and(|stood| stood != Availability::Available);
                    self.followed = Some((document.clone(), at.clone()));
                    record = after(document, record);
                    if plan == Plan::Withdraw {
                        self.cancelled = Some(Cancelled::new(&update, key, record)?);
                        self.passed.extend(position);
                        return Ok(());
                    }
                    self.next = position.map(|position| (position, *update));
                    letters.elsewhere = false;
                }
            }
        }
        if self.next.is_none() && letters.waits {
            return Err(refused(Why::DocumentWaits, at));
        }
        if is_cancel(&record) {
            let why = if letters.elsewhere {
                Why::DocumentOfAnother
            } else {
                Why::DocumentUnfound
            };
            return Err(refused(why, at));
        }
        let Some((_, url, resource)) = entry else {
            return Ok(());
        };
        if letters.elsewhere {
            self.tell_of_another((&key, &record), &at);
        }
        self.notes.extend(left_unsaid(header, resource));
        let beside = Beside::those(&earlier, resource);
        let new = New {
            url: (*url).to_owned(),
            at,
            record,
            beside,
        };
        self.document = Some((key, new));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{Plan, Why, decide, other_signers};
    use crate::identity::document::{Availability, Completion, Document};
    use crate::identity::placed::Digest;

    /// What another letter under the number of one that stands is refused with.
    const REUSED: Plan = Plan::Refuse(Why::DocumentNumber);

    /// The signed letter with the `availability` of TXA-19, sent at `minute`.
    fn as_available(availability: &str, minute: u8) -> Document {
        Document {
            availability: Availability::of(availability),
            ..letter("LA", availability, minute)
        }
    }

    /// The letter with `text` and the status `code`, sent at `minute`.
    fn letter(code: &str, text: &str, minute: u8) -> Document {
        Document {
            reference: String::from("document-1"),
            content: Digest::of(format!("{code}{text}").as_bytes()),
            completion: Completion::of(code),
            availability: None,
            at: format!("2026-12-04T09:{minute:02}:00Z").parse().ok(),
            version: None,
            before: Vec::new(),
        }
    }

    /// Returns where a letter names another signer than its author, by its TXA-9, TXA-10,
    /// TXA-17 and TXA-22.
    fn signers([writer, asked, status, signed]: [&str; 4]) -> Vec<String> {
        let text = format!(
            "MSH|^~\\&|DOC|NORTH|||20260925||MDM^T02|M-1|P|2.5.1\rTXA|1|DS|||||||{writer}|{asked}|||||||{status}|||||{signed}\r"
        );
        let message = lex(&text, Charset::Ascii).expect("it lexes").message;
        let header = message.segments().iter().find(|one| one.id() == "TXA");
        let found = other_signers(header.expect("a TXA"));
        found.map(|at| at.erl('^')).collect()
    }

    #[test]
    fn who_signed_a_letter_is_told_when_it_is_not_its_author() {
        let (writer, other) = ("R-1^Resident^Sam", "S-1^Specialist^Kim");
        let time = "^^^^^^^^^^^^20260925100000";
        let signed = |by: &str| format!("{by}{time}");
        for (letter, expected) in [
            ([writer, "", "LA", &signed(other)], vec!["TXA^1^22"]),
            ([writer, other, "LA", &signed(other)], vec!["TXA^1^22"]),
            ([writer, other, "AU", ""], vec!["TXA^1^10"]),
            (["", "", "LA", &signed(other)], vec!["TXA^1^22"]),
            ([writer, "", "LA", &signed(writer)], vec![]),
            ([writer, writer, "LA", ""], vec![]),
            // Nobody signed it yet.
            ([writer, other, "DO", ""], vec![]),
        ] {
            assert_eq!(expected, signers(letter), "{letter:?}");
        }
    }

    #[test]
    fn a_step_up_makes_a_new_version_whatever_the_time_of_the_message() {
        for (from, to) in [
            ("DI", "PA"),
            ("IN", "PA"),
            ("DO", "LA"),
            ("DI", "AU"),
            ("PA", "AU"),
            ("AU", "LA"),
        ] {
            for text in ["one", "another"] {
                for minute in [5, 10, 20] {
                    assert_eq!(
                        Plan::Change,
                        decide(&letter(from, "one", 10), &letter(to, text, minute)),
                        "{from} to {to}, {text}"
                    );
                }
            }
        }
    }

    /// HL7 table 0271 gives these four no order.
    #[test]
    fn before_a_signature_the_newer_message_holds() {
        let unsigned = ["DI", "DO", "IP", "IN"];
        for stands in unsigned {
            for says in unsigned.into_iter().filter(|says| *says != stands) {
                for (minute, plan) in [(5, Plan::Pass), (10, REUSED), (20, Plan::Change)] {
                    assert_eq!(
                        plan,
                        decide(&letter(stands, "one", 10), &letter(says, "other", minute)),
                        "{stands} to {says} at {minute}"
                    );
                }
            }
        }
        let mut untimed = letter("DO", "other", 20);
        untimed.at = None;
        assert_eq!(REUSED, decide(&letter("DI", "one", 10), &untimed));
    }

    #[test]
    fn an_older_copy_that_arrives_late_changes_nothing() {
        for (stands, late) in [("AU", "DI"), ("LA", "AU"), ("PA", "DI"), ("PA", "IN")] {
            for minute in [5, 10] {
                let held = letter(stands, "signed", 10);
                assert_eq!(Plan::Pass, decide(&held, &letter(late, "old", minute)));
            }
        }
        let mut held = letter("AU", "signed", 10);
        held.before.push(letter("DI", "old", 5).content);
        assert_eq!(
            Plan::Pass,
            decide(&held, &letter("DI", "old", 20)),
            "a version that stood before is known in a newer message too"
        );
    }

    #[test]
    fn a_letter_never_goes_back_and_other_text_needs_another_status() {
        for (stands, says, minute) in [
            ("AU", "DI", 20),
            ("AU", "AU", 20),
            ("DI", "DI", 20),
            ("DI", "DI", 5),
            ("AU", "AU", 5),
            ("DI", "", 20),
            ("", "AU", 20),
            ("XX", "AU", 20),
        ] {
            assert_eq!(
                REUSED,
                decide(&letter(stands, "one", 10), &letter(says, "other", minute)),
                "{stands} to {says}"
            );
        }
    }

    #[test]
    fn the_availability_goes_before_the_status_of_the_letter() {
        let (cancelled, obsolete, newer) = (
            Plan::Refuse(Why::DocumentCancelled),
            Plan::Refuse(Why::DocumentObsolete),
            Plan::Refuse(Why::DocumentNewer),
        );
        let (pass, change, withdraw) = (Plan::Pass, Plan::Change, Plan::Withdraw);
        for (stands, says, older, same_time, later, untimed) in [
            ("AV", "CA", newer, withdraw, withdraw, withdraw),
            ("UN", "CA", newer, withdraw, withdraw, withdraw),
            ("OB", "CA", newer, withdraw, withdraw, withdraw),
            ("CA", "AV", pass, cancelled, cancelled, cancelled),
            ("CA", "UN", pass, cancelled, cancelled, cancelled),
            ("CA", "OB", pass, cancelled, cancelled, cancelled),
            ("AV", "OB", newer, change, change, change),
            ("UN", "OB", newer, change, change, change),
            ("OB", "AV", pass, obsolete, obsolete, obsolete),
            ("OB", "UN", pass, obsolete, obsolete, obsolete),
            ("AV", "UN", pass, change, change, REUSED),
            ("UN", "AV", pass, change, change, REUSED),
            // A letter without the field is available.
            ("", "CA", newer, withdraw, withdraw, withdraw),
            ("CA", "", pass, cancelled, cancelled, cancelled),
        ] {
            let held = as_available(stands, 10);
            for (minute, plan) in [(5, older), (10, same_time), (20, later)] {
                let plan_of = decide(&held, &as_available(says, minute));
                assert_eq!(plan, plan_of, "{stands} to {says} at {minute}");
            }
            let mut said = as_available(says, 10);
            said.at = None;
            assert_eq!(untimed, decide(&held, &said), "{stands} to {says}");
        }
    }

    #[test]
    fn a_letter_is_cancelled_whatever_its_status_says() {
        for status in ["DI", "AU", "LA", ""] {
            let said = Document {
                availability: Some(Availability::Canceled),
                ..letter(status, "other", 20)
            };
            assert_eq!(Plan::Withdraw, decide(&as_available("AV", 10), &said));
            assert_eq!(Plan::Pass, decide(&as_available("CA", 10), &said));
        }
    }

    /// A release that did not know TXA-19 stored the cancel as the letter it now is.
    #[test]
    fn a_cancel_that_an_earlier_release_stored_is_done_when_it_comes_again() {
        let said = as_available("CA", 10);
        let mut held = said.clone();
        held.availability = None;
        assert_eq!(Plan::Withdraw, decide(&held, &said));
        assert_eq!(Plan::Pass, decide(&said, &said), "it is done once");
    }

    #[test]
    fn a_late_copy_changes_no_availability_and_a_newer_message_does() {
        for (stands, before) in [("CA", "AV"), ("OB", "AV"), ("UN", "AV"), ("AV", "UN")] {
            let mut held = as_available(stands, 10);
            held.before.push(as_available(before, 5).content);
            for minute in [5, 10] {
                let copy = as_available(before, minute);
                assert_eq!(Plan::Pass, decide(&held, &copy), "{stands}: {before}");
            }
            let plan = match stands {
                "CA" => Plan::Refuse(Why::DocumentCancelled),
                "OB" => Plan::Refuse(Why::DocumentObsolete),
                _ => Plan::Change,
            };
            assert_eq!(plan, decide(&held, &as_available(before, 20)), "{stands}");
        }
    }

    #[test]
    fn a_letter_that_is_available_again_takes_no_step_back() {
        let said = Document {
            availability: Some(Availability::Available),
            ..letter("DI", "draft", 20)
        };
        assert_eq!(REUSED, decide(&as_available("UN", 10), &said));
    }

    #[test]
    fn the_same_letter_is_passed_over() {
        for code in ["DI", "AU", ""] {
            assert_eq!(
                Plan::Pass,
                decide(&letter(code, "one", 10), &letter(code, "one", 20))
            );
        }
    }
}
