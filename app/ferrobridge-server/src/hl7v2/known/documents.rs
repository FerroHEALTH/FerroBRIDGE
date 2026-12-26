// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The document of a message, held against the ones the bridge stored.
//!
//! A sender can send a letter when it is dictated and again when it is signed,
//! both as a new document (T02) under one number. A completion status (TXA-17)
//! that moves forward makes a new version of the composition, and an older copy
//! that arrives late changes nothing. No specification governs what a receiver
//! does with a document that comes again: our own design.

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Location, Message};

use super::{
    About, New, Note, Refusal, Settling, Stands, Unsettled, Why, answer, ehr_of, first, row, stands,
};
use crate::facade::Facade;
use crate::facade::ingest::Ingest;
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::exchange::Run;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::said::{component, digest, named, number};
use crate::hl7v2::times::instant;
use crate::identity::document::{Completion, Document, Documents};
use crate::identity::placed::Key;
use crate::identity::store::Store;

/// The R4 type a document is mapped as.
const DOCUMENT: &str = "DocumentReference";

/// The header of a document.
const TXA: &str = "TXA";

/// The unique document number in it.
const NUMBER: usize = 12;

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
/// A signed document is never replaced by an unsigned one. What came before is
/// passed over, and so is a copy with an earlier status from a message that is
/// not newer (MSH-7). A newer one with an earlier status is no late copy.
fn decide(held: &Document, said: &Document) -> Plan {
    if held.content == said.content || held.before.contains(&said.content) {
        return Plan::Pass;
    }
    let (Some(stood), Some(says)) = (held.completion, said.completion) else {
        return Plan::Refuse;
    };
    let late = matches!((said.at, held.at), (Some(said), Some(held)) if said <= held);
    if says > stood {
        Plan::Change
    } else if says < stood && late {
        Plan::Pass
    } else {
        Plan::Refuse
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
        before: Vec::new(),
    }
}

impl<'f> Settling<'f> {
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
        }: About<'_>,
        run: Run,
    ) -> Result<(), Unsettled> {
        let entries = of_kind(bundle, DOCUMENT);
        let (Some(header), Some((position, url, _))) = (first(message, TXA), entries.first())
        else {
            return Ok(());
        };
        self.brought.insert(*position);
        if named(header).any(|(field, _)| field == PARENT) {
            let at = Location::segment(TXA, 1).with_field(PARENT);
            self.notes.push((at, Note::Parent));
        }
        let at = Location::segment(TXA, 1).with_field(NUMBER);
        let Some((issuer, number)) = number(header, NUMBER, sender) else {
            self.notes.push((at, Note::Unnumbered));
            return Ok(());
        };
        let key = Key::of::<Documents>(facade.store(), issuer, number);
        self.claim(facade, ([key.claim()], run), &at)?;
        let mut record = said(facade.store(), message, zones);
        let (_, held) = row::<Documents>(facade, &key).await?;
        let mut elsewhere = false;
        if !held.documents.is_empty() {
            let ehr = ehr_of(ingest, bundle, run).await?;
            for document in held.documents {
                let update =
                    match stands(facade, (DOCUMENT, &document.reference), ehr.as_ref()).await? {
                        Stands::Here(update) => update,
                        Stands::Elsewhere => {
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
                        record.before = document.before;
                        record.before.push(document.content);
                        self.next = Some((*position, *update));
                        elsewhere = false;
                        break;
                    }
                }
            }
        }
        if elsewhere {
            self.notes.push((at, Note::OtherPatient));
            self.open.push(Open {
                key: format!("{}/{}", key.claim(), record.content),
                reason: answer::OTHER_PATIENT,
                composition: None,
            });
        }
        let url = (*url).to_owned();
        self.document = Some((key, New { url, record }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Plan, decide};
    use crate::identity::document::{Completion, Document};
    use crate::identity::placed::Digest;

    /// The letter with `text` and the status `code`, sent at `minute`.
    fn letter(code: &str, text: &str, minute: u8) -> Document {
        Document {
            reference: String::from("document-1"),
            content: Digest::of(format!("{code}{text}").as_bytes()),
            completion: Completion::of(code),
            at: format!("2026-12-04T09:{minute:02}:00Z").parse().ok(),
            before: Vec::new(),
        }
    }

    #[test]
    fn a_status_that_moves_forward_makes_a_new_version() {
        for (from, to) in [
            ("DI", "DO"),
            ("DI", "PA"),
            ("DI", "AU"),
            ("PA", "AU"),
            ("AU", "LA"),
        ] {
            for text in ["one", "another"] {
                for minute in [5, 20] {
                    assert_eq!(
                        Plan::Change,
                        decide(&letter(from, "one", 10), &letter(to, text, minute)),
                        "{from} to {to}, {text}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_older_copy_that_arrives_late_changes_nothing() {
        for (stands, late) in [("AU", "DI"), ("LA", "AU"), ("PA", "DI")] {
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
    fn a_letter_never_goes_back_and_other_text_needs_a_step_forward() {
        for (stands, says, minute) in [
            ("AU", "DI", 20),
            ("AU", "AU", 20),
            ("DI", "DI", 20),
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
