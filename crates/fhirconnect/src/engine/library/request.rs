// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The status of a request, from what became of its order.
//!
//! An `INSTRUCTION` holds no status: what became of it stands in the later
//! `ACTION`s that name it ([`openehr_mapping_core::steps`]). A run reads one
//! composition, so the caller hands the answer in as a [`Standing`], and a
//! [`Following`] library passes it to the functions that read it. The
//! [`Library`] alone has no record to look in, so with it every such function
//! answers what R4 has for "not known".
//!
//! | openEHR state | What became of the order |
//! |---|---|
//! | 524 initial, 526 planned, 529 scheduled, 245 active | it stands |
//! | 527 postponed, 530 suspended | it is on hold |
//! | 532 completed | it is completed |
//! | 528 cancelled, 531 aborted | it was ended before that |
//! | 533 expired | its time has passed, and nobody knows what became of it |
//!
//! The codes are the group "instruction states" of the openEHR terminology,
//! in the sense RM EHR 1.1.0, §The Standard Instruction State Machine, gives
//! them: an expired activity "may have completed, been cancelled, or never
//! occurred". No specification maps them to FHIR: our own design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use openehr_mapping_core::steps::Later;
use openehr_mapping_core::steps::Step;

use crate::engine::library::FUNCTIONS;
use crate::engine::library::Library;
use crate::engine::library::refused;
use crate::engine::subject::SubjectIdentifier;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::MappingFunctions;
use crate::engine::traverse::functions::Ports;
use crate::resolve::program::Program;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;

/// The status of a `CarePlan` whose archetype holds none.
pub const CARE_PLAN_STATUS: &str = "carePlanStatus";

/// The terminology the instruction states are codes of.
const OPENEHR: &str = "openehr";

/// What the record says of the order a run maps.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Standing {
    /// Whether the system that maps the order also wrote it. Another
    /// application may end an order in its own way and record no step, so of
    /// its orders "no step" says nothing.
    pub own: bool,
    /// What became of each activity of the order; empty when nobody asked.
    pub later: Vec<Later>,
}

/// The [`Library`] of a run whose caller knows what became of the order.
#[derive(Debug, Clone, Copy)]
pub struct Following<'a>(pub &'a Standing);

impl MappingFunctions for Following<'_> {
    fn to_fhir(&self, code: &str, ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
        match standing_of(code) {
            Some(function) => function(ports, self.0),
            None => Library.to_fhir(code, ports),
        }
    }

    fn to_openehr(&self, code: &str, element: &Value) -> Result<Ports, MappingCodeError> {
        Library.to_openehr(code, element)
    }

    fn writes_subject(&self, code: &str) -> bool {
        Library.writes_subject(code)
    }

    fn to_subject(
        &self,
        code: &str,
        element: &Value,
    ) -> Result<Vec<SubjectIdentifier>, MappingCodeError> {
        Library.to_subject(code, element)
    }
}

/// The direction out of openEHR of a function that reads the [`Standing`].
pub(super) type WithStanding = fn(&Ports, &Standing) -> Result<Option<Value>, MappingCodeError>;

/// Returns the function `code` names when it reads the [`Standing`].
fn standing_of(code: &str) -> Option<WithStanding> {
    FUNCTIONS
        .iter()
        .find(|function| function.code == code)?
        .standing
}

/// Returns whether a mapping of `program` reads what became of its order, so a
/// caller asks the record only for a program that uses the answer.
#[must_use]
pub fn reads_standing(program: &Program) -> bool {
    any_reads(program.mappings())
}

/// Returns whether one of `mappings`, or of those below them, reads what
/// became of its order.
fn any_reads(mappings: &[Mapping]) -> bool {
    mappings.iter().any(|mapping| {
        any_reads(mapping.followed_by())
            || match mapping.method() {
                Method::Programmed { code, .. } => standing_of(code).is_some(),
                Method::Slot { mappings, .. }
                | Method::SlotContext { mappings, .. }
                | Method::Reference { mappings, .. } => any_reads(mappings),
                Method::Value | Method::Link { .. } | Method::Participation { .. } => false,
            }
    })
}

/// What became of one order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Became {
    /// Nobody knows.
    Unknown,
    /// It still holds.
    Stands,
    /// It is put off for a time.
    OnHold,
    /// Its time has passed, and how it went is not known.
    Expired,
    /// It was ended before it was done.
    Ended,
    /// It was done.
    Completed,
}

/// Returns what became of the whole order of `standing`: it stands while one
/// activity does, and is over when all of them are.
pub(super) fn became(standing: &Standing) -> Became {
    // The variants are in the order the activities weigh, so the least one is the answer: one
    // nobody knows of leaves the whole unknown.
    standing
        .later
        .iter()
        .map(|later| match later {
            Later::Latest(steps) => ended_first(steps),
            Later::NoneFound if standing.own => Became::Stands,
            Later::NoneFound | Later::Unknown => Became::Unknown,
        })
        .min()
        .unwrap_or(Became::Unknown)
}

/// Returns what `steps` say, which are of one moment.
///
/// An order shown as valid after its end is the worse mistake, so a step that
/// ends it wins over one that does not. Two that end it in different ways say
/// opposite things, and nobody knows which of them holds.
fn ended_first(steps: &[Step]) -> Became {
    let states: Vec<Became> = steps.iter().map(state).collect();
    if states.contains(&Became::Unknown) {
        return Became::Unknown;
    }
    let last = states.iter().max().copied().unwrap_or(Became::Unknown);
    let ended = |state: &Became| *state >= Became::Expired;
    if states.iter().any(|state| ended(state) && *state != last) {
        return Became::Unknown;
    }
    last
}

/// Returns what the state of `step` says of its order.
fn state(step: &Step) -> Became {
    if step.state.terminology != OPENEHR {
        return Became::Unknown;
    }
    match step.state.code.as_str() {
        "524" | "526" | "529" | "245" => Became::Stands,
        "527" | "530" => Became::OnHold,
        "532" => Became::Completed,
        "528" | "531" => Became::Ended,
        "533" => Became::Expired,
        _ => Became::Unknown,
    }
}

/// Returns the `CarePlan` whose status says what became of the plan.
///
/// The codes are the ones R4 gives a request
/// (<https://hl7.org/fhir/R4/valueset-request-status.html>): `revoked` is
/// "terminated prior to the known full completion", and `unknown` "does not
/// know which of the status values currently applies".
pub(super) fn care_plan(standing: &Standing) -> Value {
    let status = match became(standing) {
        Became::Unknown | Became::Expired => "unknown",
        Became::Stands => "active",
        Became::OnHold => "on-hold",
        Became::Ended => "revoked",
        Became::Completed => "completed",
    };
    let mut plan = Object::default();
    plan.insert(String::from("status"), Value::String(String::from(status)));
    Value::Object(plan)
}

/// Refuses the direction into openEHR: the archetype has no place for the
/// status of a plan, and a write is held to what it reads back as.
///
/// # Errors
///
/// Always [`MappingCodeError::Refused`].
pub fn care_plan_to_openehr(_element: &Value) -> Result<Ports, MappingCodeError> {
    Err(refused(
        CARE_PLAN_STATUS,
        "the archetype has no place for the status of a plan",
    ))
}
