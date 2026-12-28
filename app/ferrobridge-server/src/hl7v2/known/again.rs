// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message that comes again after the answer to its first delivery was lost, while
//! later messages stored a part of what it says.
//!
//! The CDR is asked for the CONTRIBUTION of the message before anything is committed.
//! When it is there, what it holds is bound and nothing is stored. A composition of it
//! that later messages did not know of is told and listed, since the record may hold it
//! twice, and so is what the first delivery was stored without. No specification
//! governs this: our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::parse::Location;

use super::allergy_words::Word;
use super::answer::LEFT_OUT_BEFORE;
use super::beside::Beside;
use super::open::Open;
use super::underway::Held;
use super::{Note, Settling};
use crate::cdr::ids::ContributionUid;
use crate::facade::ingest::finish::Earlier;
use crate::facade::ingest::{Ingest, Ingested, Provenance, Refused, SkipReason};
use crate::hl7v2::Face;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::correction;
use crate::hl7v2::exchange::Ready;

/// What the CDR says of an earlier delivery of a message.
#[derive(Debug)]
pub(in crate::hl7v2) enum Before {
    /// It holds none, or nothing suggests that it does.
    Nothing,
    /// It holds this one, and nobody finished it.
    Stored(Box<Earlier>),
    /// It does not say.
    Unknown(Refused),
}

impl Face {
    /// Returns what the CDR says of an earlier delivery of the message that is `ready`.
    ///
    /// It is asked where such a delivery left a claim, and where the record holds a part
    /// of the message that is not known to come from it. A message with `results` is not
    /// asked for: its results are told apart by their own rows.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when the identity map cannot be read.
    pub(in crate::hl7v2) async fn before(
        &self,
        ingest: &Ingest<'_>,
        (results, known): (&correction::stored::Settling<'_>, &Settling<'_>),
        ready: &Ready,
    ) -> Result<Before, Settled> {
        let Provenance::Message { key, .. } = &ready.provenance else {
            return Ok(Before::Nothing);
        };
        if results.has_results()
            || !(known.meets() || ready.underway.again())
            || self.stored_before(&ready.bundle, key).await?
        {
            return Ok(Before::Nothing);
        }
        Ok(match ingest.earlier(key, &known.ehrs).await {
            Ok(Some(earlier)) => Before::Stored(Box::new(earlier)),
            Ok(None) => Before::Nothing,
            Err(refused) => Before::Unknown(refused),
        })
    }
}

impl Settling<'_> {
    /// Prepares the message for being finished from its earlier commit: it changes and
    /// deletes no allergy any more, and `underway` lets go of all that commit claimed.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when the state store does not answer.
    pub(in crate::hl7v2) async fn finish(&mut self, underway: &Held) -> Result<(), Settled> {
        self.turn_away_changes(Word::NotChanged, |_| true);
        underway.take_back(&self.names).await.map_err(|error| {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "what an earlier delivery of a message claimed could not be read");
            Settled::Unstored
        })
    }

    /// Tells what `ingested` found of an earlier delivery of the message that the
    /// sender or a person has to know.
    pub(in crate::hl7v2) fn tell(&mut self, ingested: &Ingested) {
        let of_message = Location::segment("MSH", 1).with_field(10);
        let uid = ingested
            .contribution()
            .map_or_default(ContributionUid::as_str);
        let left_out = (ingested.skipped()).filter(|one| one.reason == SkipReason::LeftOutBefore);
        for one in left_out {
            let (at, who) = self.shown(&one.full_url).unwrap_or_else(|| {
                let at = match one.resource_type.as_str() {
                    "Encounter" => Location::segment("PV1", 1).with_field(19),
                    _ => of_message.clone(),
                };
                (at, String::new())
            });
            let segment = (at.segment.to_string(), at.sequence);
            let (code, reason) = LEFT_OUT_BEFORE;
            self.open.push(Open {
                key: format!("{code}/{uid}/{}-{}", segment.0, segment.1),
                code,
                reason: Cow::Owned(format!("{who}{reason}")),
                composition: None,
            });
            self.allergies.handled.push(segment);
            self.notes.push((at, Note::LeftOutBefore));
        }
        let written_since = (ingested.committed()).filter(|one| {
            // The visit has rows of its own, which say who wrote it last.
            one.resource_type != "Encounter" && ingested.is_written_since(one)
        });
        let apart = (ingested.apart().iter()).filter(|one| one.stands_alone());
        let versions = (apart.map(|one| &one.version))
            .chain(written_since.map(|one| &one.version))
            .collect::<Vec<_>>();
        if versions.is_empty() {
            return;
        }
        self.notes.push((of_message.clone(), Note::Unacknowledged));
        let told = |version| Beside::Unacknowledged.told(of_message.clone(), "", version);
        self.open
            .extend(versions.into_iter().map(|version| told(version).open));
    }

    /// Returns the field that shows the entry `url`, and what a person finds it at its
    /// sender by, for one that was to be stored.
    fn shown(&self, url: &str) -> Option<(Location, String)> {
        let mut allergies = self.allergies.pending.iter();
        if let Some((at, fields)) = allergies.find_map(|step| step.shown_for(url)) {
            return Some((at, format!("{fields}: ")));
        }
        let doses = self.doses.iter().map(|one| (&one.url, &one.at));
        let document = self.document.iter();
        let document = document.map(|(_, one)| (&one.url, &one.at));
        let mut others = doses.chain(document);
        let (_, at) = others.find(|(of, _)| *of == url)?;
        Some((at.clone(), String::new()))
    }
}
