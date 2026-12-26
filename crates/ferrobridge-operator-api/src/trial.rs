// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `POST /operator/sources/{id}/try` answers: what one message of a
//! source would bring into the record, with nothing of it stored.
//!
//! The document holds the message's own values for the operator who sent it,
//! and the bridge keeps none of them. It says whether the patient is known and
//! has a record, and never who the patient is to the identity source or the
//! CDR. No specification governs a trial of a message: our own design.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::hl7v2::Refused;

/// What a delivery of the message would do.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tried {
    /// The message code and trigger event of MSH-9, as `ORU^R01`, when the
    /// header names one.
    pub message_type: Option<String>,
    /// The message structure the parse grouped the message by.
    pub structure: Option<String>,
    /// MSH-12, the version the message names.
    pub version: Option<String>,
    /// Whether the source is paused, so a delivery is refused now.
    pub paused: bool,
    /// The refusal the sender would get, `None` for a message that is taken.
    pub refused: Option<Refused>,
    /// How the failures queue would name that refusal.
    pub failure: Option<Failure>,
    /// Whether the identity source knows the patient, `None` when the trial
    /// ended before it was asked.
    pub patient: Option<Patient>,
    /// Whether the CDR holds a record of the patient, `None` when the trial
    /// ended before it was asked.
    pub record: Option<Record>,
    /// Whether the message would register, change or merge its patient in the
    /// inbound intake.
    pub patient_event: bool,
    /// What the message would do to the composition of its visit, `None` for a
    /// message with no visit the bridge keeps.
    pub visit: Option<Visit>,
    /// Whether an earlier delivery stored the message, so a delivery is taken
    /// and stores nothing.
    pub repeated: bool,
    /// What the message would take back of the results that stand.
    pub taken_back: TakenBack,
    /// The results of the message, in its order.
    pub results: Vec<Observed>,
    /// The compositions a delivery would commit.
    pub compositions: Vec<Composed>,
    /// Each thing the message holds that would not be stored.
    pub losses: Vec<Loss>,
    /// The message Bundle, as its JSON text, once the message mapped.
    pub bundle: Option<Box<RawValue>>,
}

/// What a message takes back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TakenBack {
    /// How many results leave their report.
    pub results: usize,
    /// How many compositions are deleted, since nothing is left in them.
    pub compositions: usize,
}

/// What a message does to the composition of its visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Visit {
    /// It is stored for the first time.
    Opened,
    /// It takes a new version.
    Changed,
    /// It is deleted.
    Withdrawn,
    /// It stays as it is, or there is none.
    Unchanged,
}

/// How the failures queue names a refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    /// The reason code.
    pub reason_code: String,
    /// The reason.
    pub reason: String,
}

/// What the identity source knows of the patient.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Patient {
    /// It knows the patient.
    Known,
    /// It knows no patient by the number.
    Unknown,
}

/// Whether the CDR holds a record of the patient.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Record {
    /// It holds one.
    Held,
    /// It holds none.
    Absent,
    /// The identity source named no pseudonym, and asking for one would make
    /// it, so the CDR was not asked.
    NotAsked,
}

/// One result of the message.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observed {
    /// The name of the test.
    pub test: Option<String>,
    /// Its codes, each `system|code`.
    pub codes: Vec<String>,
    /// The value, with its comparator, as the message carried it.
    pub value: Option<String>,
    /// The unit.
    pub unit: Option<String>,
    /// When the observation was made.
    pub at: Option<String>,
    /// The status, a FHIR R4 `observation-status` code.
    pub status: Option<String>,
}

/// One composition a delivery would commit.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Composed {
    /// The resource type it was mapped from.
    pub resource_type: String,
    /// Its template.
    pub template_id: String,
    /// The composition, as its canonical JSON.
    pub composition: Box<RawValue>,
}

/// One thing the message holds that would not be stored.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loss {
    /// Which step leaves it out.
    pub step: Step,
    /// Where: a place in the message, an element of a resource, or a resource
    /// type.
    pub at: String,
    /// What is left out and why: the kind of a guide outcome, or a sentence.
    pub what: String,
}

/// The step a loss happens at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// The message to the FHIR Bundle.
    Message,
    /// A resource no mapping takes.
    Resource,
    /// The FHIR resource to the composition.
    Composition,
}

/// Names what the trial found and prints no value of the message.
impl std::fmt::Debug for Tried {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tried")
            .field("message_type", &self.message_type)
            .field("paused", &self.paused)
            .field("refused", &self.refused)
            .field("failure", &self.failure)
            .field("patient", &self.patient)
            .field("record", &self.record)
            .field("patient_event", &self.patient_event)
            .field("visit", &self.visit)
            .field("repeated", &self.repeated)
            .field("results", &self.results)
            .field("compositions", &self.compositions)
            .field("losses", &self.losses)
            .finish_non_exhaustive()
    }
}

/// Prints that a result is there and nothing of it.
impl std::fmt::Debug for Observed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Observed").finish_non_exhaustive()
    }
}

/// Names the template and prints nothing of the composition.
impl std::fmt::Debug for Composed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Composed")
            .field("resource_type", &self.resource_type)
            .field("template_id", &self.template_id)
            .finish_non_exhaustive()
    }
}

/// Names the step and the place, and leaves out the sentence, which may quote
/// a code of the message.
impl std::fmt::Debug for Loss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loss")
            .field("step", &self.step)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}
