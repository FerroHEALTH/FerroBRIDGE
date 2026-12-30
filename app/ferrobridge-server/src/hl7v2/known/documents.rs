// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The document of a message, held against the ones the bridge stored.
//!
//! A sender can send a letter when it is dictated and again when it is signed,
//! both as a new document (T02) under one number. A signature (TXA-17) makes a new
//! version of the composition, and so does another status before it from a newer
//! message. An older copy that arrives late changes nothing. No specification governs what a receiver
//! does with a document that comes again: our own design.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeSet;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use fhir_types::codec::Value;

use super::beside::Beside;
use super::document_since::{Since, since};
use super::{
    About, New, Note, Refusal, Settling, Stands, Unsettled, Why, answer, ehrs_of, first, row,
    stands,
};
use crate::facade::Facade;
use crate::facade::ingest::whose::Touch;
use crate::facade::ingest::{Cause, Ingest};
use crate::hl7v2::author::is_same;
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::correction::patient::{awaits, is_its_own};
use crate::hl7v2::exchange::Run;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::origin::person;
use crate::hl7v2::said::{component, digest, named, number};
use crate::hl7v2::times::instant;
use crate::identity::document::{Completion, Document, Documents};
use crate::identity::placed::Key;
use crate::identity::store::Store;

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

/// What the digest of all a message says of a document is taken for.
const CONTENT: &str = "placed.document.content";

/// What a message does to the document stored under its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    /// The record holds what it says, or something newer.
    Pass,
    /// It is the next version of the document.
    Change,
    /// It is another document, or one nobody can place, so a person looks.
    Refuse,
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
fn decide(held: &Document, said: &Document) -> Plan {
    if held.content == said.content || held.before.contains(&said.content) {
        return Plan::Pass;
    }
    let (Some(stood), Some(says)) = (held.completion, said.completion) else {
        return Plan::Refuse;
    };
    let time = said.at.zip(held.at).map(|(said, held)| said.cmp(&held));
    match (says.level().cmp(&stood.level()), time) {
        (Ordering::Greater, _) => Plan::Change,
        (Ordering::Equal, Some(Ordering::Greater)) if says != stood => Plan::Change,
        (Ordering::Equal, Some(Ordering::Less)) if says != stood => Plan::Pass,
        (Ordering::Less, Some(Ordering::Less | Ordering::Equal)) => Plan::Pass,
        _ => Plan::Refuse,
    }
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
    let status = first(message, TXA).and_then(|header| component(header, COMPLETION, 1));
    let made = message.header().and_then(|header| header.text(7));
    Document {
        reference: String::new(),
        content: digest(store, CONTENT, content(message)),
        completion: status.and_then(Completion::of),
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

/// Whether a letter comes under the number of one that `stands` where a person has to decide
/// in whose record it belongs, listed for one or not yet.
///
/// # Errors
///
/// Returns the refusal of a store or an identity source that does not answer.
async fn undecided(
    ingest: &Ingest<'_>,
    bundle: &Value,
    stands: &Stands,
) -> Result<bool, Unsettled> {
    let judged = match stands {
        Stands::Here(update) => {
            let container = update.binding.container(&update.id)?;
            is_its_own((ingest, bundle), (&container, Touch::Change)).await
        }
        Stands::Elsewhere(container) => awaits(ingest, bundle, container).await,
        Stands::Nowhere => return Ok(false),
    };
    match judged {
        Ok(()) => Ok(false),
        Err(refused) if refused.cause() == Some(Cause::AwaitsDecision) => Ok(true),
        Err(refused) => Err(Unsettled::Upstream(refused)),
    }
}

impl<'f> Settling<'f> {
    /// Notes for the sender and for a person that the message takes the place of what somebody else
    /// made of its document, shown by the field `at`.
    fn tell_since(&mut self, since: Since, at: &Location) {
        let (version, note, (code, reason)) = match since {
            Since::Same => return,
            Since::Changed(version) => (version, Note::DocumentChanged, answer::DOCUMENT_CHANGED),
            Since::Unclear(version) => (version, Note::DocumentUnclear, answer::DOCUMENT_UNCLEAR),
        };
        self.notes.push((at.clone(), note));
        self.open.push(Open {
            key: format!("{code}/{version}"),
            code,
            reason: Cow::Borrowed(reason),
            composition: Some(version),
        });
    }

    /// Leaves out what is told of a document that somebody else changed, for a message that is
    /// stored already: what stands now is what it stored, and the change before it was told then.
    pub(super) fn forget_changed(&mut self) {
        let of_a_change = [Note::DocumentChanged, Note::DocumentUnclear];
        self.notes.retain(|(_, note)| !of_a_change.contains(note));
        let codes = [answer::DOCUMENT_CHANGED.0, answer::DOCUMENT_UNCLEAR.0];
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
        let (Some(header), Some((position, url, resource))) =
            (first(message, TXA), entries.first())
        else {
            return Ok(());
        };
        self.brought.insert(*position);
        if named(header).any(|(field, _)| field == PARENT) {
            let at = Location::segment(TXA, 1).with_field(PARENT);
            self.notes.push((at, Note::Parent));
        }
        let undated = !names_time(resource);
        let undated = undated.then(|| {
            let at = Location::segment(TXA, 1).with_field(ACTIVITY);
            (at, Note::UndatedDocument)
        });
        let writers = other_writers(header).map(|at| (at, Note::AnotherWriter));
        let signers = other_signers(header).map(|at| (at, Note::AnotherSigner));
        let told = writers.chain(signers).chain(undated);
        let at = Location::segment(TXA, 1).with_field(NUMBER);
        let Some((issuer, number)) = number(header, NUMBER, sender) else {
            self.notes.push((at, Note::Unnumbered));
            self.notes.extend(told);
            return Ok(());
        };
        let key = Key::of::<Documents>(facade.store(), issuer, number);
        let claimed = BTreeSet::from([key.claim()]);
        self.claim((facade, underway), &claimed, (run, latest), &at)
            .await?;
        let beside = Beside::those(&underway.let_go(&claimed), resource);
        let mut record = said(facade.store(), message, zones);
        let (_, held) = row::<Documents>(facade, &key).await?;
        let mut elsewhere = false;
        let mut waits = false;
        if !held.documents.is_empty() {
            let ehrs = ehrs_of(ingest, bundle, run).await?;
            for document in held.documents {
                let stands = stands(facade, (DOCUMENT, &document.reference), &ehrs).await?;
                if undecided(ingest, bundle, &stands).await? {
                    // The patient can have a letter of their own under the number too.
                    waits = true;
                    continue;
                }
                let mut update = match stands {
                    Stands::Here(update) => update,
                    Stands::Elsewhere(_) => {
                        elsewhere = true;
                        continue;
                    }
                    Stands::Nowhere => continue,
                };
                match decide(&document, &record) {
                    Plan::Pass => {
                        self.passed.insert(*position);
                        return Ok(());
                    }
                    Plan::Refuse => {
                        let why = Why::DocumentNumber;
                        return Err(Unsettled::Refused(Box::new(Refusal::new(why, at))));
                    }
                    Plan::Change => {
                        let since = since(facade, ingest, &document, &mut update).await?;
                        self.tell_since(since, &at);
                        record.at = record.at.max(document.at);
                        record.before = document.before;
                        record.before.push(document.content);
                        self.next = Some((*position, *update));
                        elsewhere = false;
                        break;
                    }
                }
            }
        }
        if self.next.is_none() && waits {
            let why = Why::DocumentWaits;
            return Err(Unsettled::Refused(Box::new(Refusal::new(why, at))));
        }
        if elsewhere {
            self.notes.push((at.clone(), Note::OtherPatient));
            let (code, reason) = answer::OTHER_PATIENT;
            self.open.push(Open {
                key: format!("{}/{}", key.claim(), record.content),
                code,
                reason: Cow::Borrowed(reason),
                composition: None,
            });
        }
        self.notes.extend(told);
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

    use super::{Plan, decide, other_signers};
    use crate::identity::document::{Completion, Document};
    use crate::identity::placed::Digest;

    /// The letter with `text` and the status `code`, sent at `minute`.
    fn letter(code: &str, text: &str, minute: u8) -> Document {
        Document {
            reference: String::from("document-1"),
            content: Digest::of(format!("{code}{text}").as_bytes()),
            completion: Completion::of(code),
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
                for (minute, plan) in [(5, Plan::Pass), (10, Plan::Refuse), (20, Plan::Change)] {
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
        assert_eq!(Plan::Refuse, decide(&letter("DI", "one", 10), &untimed));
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
                Plan::Refuse,
                decide(&letter(stands, "one", 10), &letter(says, "other", minute)),
                "{stands} to {says}"
            );
        }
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
