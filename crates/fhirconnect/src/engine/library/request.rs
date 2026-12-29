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
//! A step names the state it led to by a code of the group "instruction states"
//! of the openEHR terminology (RM EHR 1.1.0, §The Standard Instruction State
//! Machine). What that state is in FHIR stands in a concept map of the
//! terminology server ([`STATES_TO_REQUEST_STATUS`]), and this module weighs
//! the statuses of the activities of one order against each other. A state the
//! map has no status for, as `expired`, leaves the status not known unless
//! another activity still stands: such an activity "may have completed, been
//! cancelled, or never occurred". No specification governs the weighing: our own
//! design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::coding::Coding;
use fhir_types::r4::primitives::Code;
use fhir_types::r4::primitives::Uri;
use openehr_mapping_core::steps::Later;
use openehr_mapping_core::steps::Step;

use crate::engine::library::FUNCTIONS;
use crate::engine::library::Library;
use crate::engine::library::refused;
use crate::engine::outcome::Loss;
use crate::engine::subject::SubjectIdentifier;
use crate::engine::terminology;
use crate::engine::terminology::Terminology;
use crate::engine::terminology::TerminologyError;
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

/// The code system of the instruction states, which openEHR publishes for its
/// terminology.
pub const INSTRUCTION_STATES: &str =
    "https://specifications.openehr.org/fhir/codesystem-instruction_states";

/// The concept map from the instruction states to the status of a request
/// (<https://hl7.org/fhir/R4/valueset-request-status.html>).
pub const STATES_TO_REQUEST_STATUS: &str =
    "https://ferroterm.eu/fhir/openehr/ConceptMap/openehr-instruction-states-to-request-status";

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
pub struct Following<'a> {
    /// What the record says of the order.
    pub standing: &'a Standing,
    /// The terminology server that holds the maps from a state to a status.
    pub terminology: &'a dyn Terminology,
}

impl MappingFunctions for Following<'_> {
    fn to_fhir(&self, code: &str, ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
        match standing_of(code) {
            Some(function) => function(self),
            None => Library.to_fhir(code, ports),
        }
    }

    fn to_openehr(&self, code: &str, element: &Value) -> Result<Ports, MappingCodeError> {
        Library.to_openehr(code, element)
    }

    fn among(
        &self,
        code: &str,
        element: &Value,
        others: &[&Value],
    ) -> Result<Option<Value>, MappingCodeError> {
        Library.among(code, element, others)
    }

    fn writes_subject(&self, code: &str) -> bool {
        Library.writes_subject(code)
    }

    fn joins(&self, code: &str) -> bool {
        Library.joins(code)
    }

    fn join(
        &self,
        code: &str,
        held: Option<&Value>,
        told: &[Value],
    ) -> Result<Value, MappingCodeError> {
        Library.join(code, held, told)
    }

    fn takes_whole_list(&self, code: &str) -> bool {
        Library.takes_whole_list(code)
    }

    fn chosen(&self, code: &str, entries: &[Value], resource: &Value) -> Option<Vec<usize>> {
        Library.chosen(code, entries, resource)
    }

    fn asks_the_target(&self, code: &str) -> bool {
        Library.asks_the_target(code)
    }

    fn names_a_medicine(&self, code: &str) -> bool {
        Library.names_a_medicine(code)
    }

    fn aside(&self, code: &str, entry: &Value) -> Option<Loss> {
        Library.aside(code, entry)
    }

    fn admits(&self, code: &str, ports: &Ports) -> Result<Option<bool>, MappingCodeError> {
        Library.admits(code, ports)
    }

    fn leaves_one_to_the_cell(&self, code: &str) -> bool {
        Library.leaves_one_to_the_cell(code)
    }

    fn reads(&self, code: &str) -> &'static [&'static str] {
        Library.reads(code)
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
pub(super) type WithStanding = fn(&Following<'_>) -> Result<Option<Value>, MappingCodeError>;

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
    /// The map has no status for its state: how it went is not known.
    NoStatus,
    /// It is put off for a time.
    OnHold,
    /// It was ended before it was done.
    Ended,
    /// It was done.
    Completed,
}

impl Following<'_> {
    /// Returns what became of the whole order: it stands while one activity
    /// does, and is over when all of them are.
    ///
    /// # Errors
    ///
    /// Returns [`MappingCodeError::Translation`] when the terminology server
    /// did not say what a state is in FHIR.
    fn became(&self, code: &str) -> Result<Became, MappingCodeError> {
        let mut activities = Vec::with_capacity(self.standing.later.len());
        for later in &self.standing.later {
            activities.push(match later {
                Later::Latest(steps) => {
                    let states = steps
                        .iter()
                        .map(|step| self.state(code, step))
                        .collect::<Result<Vec<Became>, MappingCodeError>>()?;
                    at_once(&states)
                }
                Later::NoneFound if self.standing.own => Became::Stands,
                Later::NoneFound | Later::Unknown => Became::Unknown,
            });
        }
        // The variants are in the order the activities weigh, so the least one is the answer: one
        // nobody knows of leaves the whole unknown, and so does one without a status unless another
        // still stands.
        Ok(activities.into_iter().min().unwrap_or(Became::Unknown))
    }

    /// Returns what the state of `step` says of its order, by the status the
    /// map gives it.
    ///
    /// With no terminology server nobody knows; one that fails is a failure.
    fn state(&self, code: &str, step: &Step) -> Result<Became, MappingCodeError> {
        if step.state.terminology != OPENEHR {
            return Ok(Became::Unknown);
        }
        let state = Coding {
            system: Some(Uri::from(INSTRUCTION_STATES)),
            code: Some(Code::from(step.state.code.as_str())),
            ..Coding::default()
        };
        let translated = terminology::request(STATES_TO_REQUEST_STATUS, &state)
            .and_then(|request| self.terminology.translate(&request))
            .and_then(|answer| terminology::accepted(&answer, terminology::HOLDS));
        let status = match translated {
            Ok(Some(status)) => status,
            Ok(None) => return Ok(Became::NoStatus),
            Err(TerminologyError::NotConfigured) => return Ok(Became::Unknown),
            Err(source) => {
                return Err(MappingCodeError::Translation {
                    code: String::from(code),
                    map: STATES_TO_REQUEST_STATUS,
                    source: Box::new(source),
                });
            }
        };
        let status = status.code.as_ref().and_then(|code| code.value.as_deref());
        Ok(match status {
            Some("active") => Became::Stands,
            Some("on-hold") => Became::OnHold,
            Some("revoked") => Became::Ended,
            Some("completed") => Became::Completed,
            _ => Became::Unknown,
        })
    }
}

/// Returns what `states` say, which are of one moment.
///
/// They all ended the order or none of them did
/// ([`openehr_mapping_core::steps`]). Two that ended it in different ways say
/// opposite things, and nobody knows which of them holds. Of two that did not,
/// the one that puts it off wins.
fn at_once(states: &[Became]) -> Became {
    for unsaid in [Became::Unknown, Became::NoStatus] {
        if states.contains(&unsaid) {
            return unsaid;
        }
    }
    let last = states.iter().max().copied().unwrap_or(Became::Unknown);
    if last >= Became::Ended && states.iter().any(|state| *state != last) {
        return Became::Unknown;
    }
    last
}

/// Returns the `CarePlan` whose status says what became of the plan.
///
/// # Errors
///
/// Returns [`MappingCodeError::Translation`] when the terminology server did
/// not say what a state is in FHIR.
pub(super) fn care_plan(following: &Following<'_>) -> Result<Option<Value>, MappingCodeError> {
    Ok(Some(plan_that(following.became(CARE_PLAN_STATUS)?)))
}

/// Returns the `CarePlan` whose status says that the order `became` this.
///
/// The codes are the ones R4 gives a request
/// (<https://hl7.org/fhir/R4/valueset-request-status.html>): `revoked` is
/// "terminated prior to the known full completion", and `unknown` "does not
/// know which of the status values currently applies".
pub(super) fn plan_that(became: Became) -> Value {
    let status = match became {
        Became::Unknown | Became::NoStatus => "unknown",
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
