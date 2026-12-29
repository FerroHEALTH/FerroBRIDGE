// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the results of a laboratory report must state for themselves.
//!
//! The results of a `DiagnosticReport` stand in one event of an openEHR
//! `OBSERVATION`, and that event has one time. A report without `effective[x]`
//! takes it from its results, and each of them then reads back with it. R4
//! has `Observation.effective[x]` 0..1, so a result may state none, or another
//! one than the result beside it; the run refuses both. The members of a panel
//! (`Observation.hasMember`) stand in the event of the panel, at its time.
//!
//! A panel that was withdrawn keeps its status at itself alone, so a member that
//! does not say the same would read as a valid result; the run refuses it.
//!
//! Each question is asked of the report or the panel the results belong to,
//! whether the run maps it or reached it through a reference. No specification
//! governs the refusals: our own design.

use std::collections::BTreeMap;

use fhir_types::codec::Value;
use jiff::Timestamp;

use crate::engine::arrival::Arrival;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::times::REPORT;

/// The resource a result is.
pub(super) const RESULT: &str = "Observation";

/// The element of a result that states its time.
const TIME: &str = "Observation.effective";

/// The statuses of a result that is not to be read as one.
///
/// R4 observation-status: `entered-in-error` is "withdrawn following previous
/// final release", and `cancelled` is "unavailable because the measurement was
/// not started or not completed".
const WITHDRAWN: [&str; 2] = ["cancelled", "entered-in-error"];

/// The reports and the results a run reached, each by the literal references that
/// lead to it, outermost first.
pub(super) type Resolved = BTreeMap<Vec<String>, Value>;

/// Checks each report and each panel among `document`, the resource the run
/// mapped, and `resolved`: `arrived` was stored, and so was `displaced` until
/// another value took its place.
///
/// # Errors
///
/// Returns [`EngineError::TimeOfAnother`] for the first result that states no
/// time while another one gave the event its time,
/// [`EngineError::TimesDiffer`] for the first one that states another time, and
/// [`EngineError::WithdrawnPanel`] for a panel that is withdrawn while a member
/// of it is not.
pub(super) fn check(
    document: &Value,
    resolved: &Resolved,
    (arrived, displaced): (&[Arrival], &[Arrival]),
) -> Result<(), EngineError> {
    let results = Results {
        resolved,
        arrived,
        displaced,
    };
    let reached = resolved
        .iter()
        .map(|(chain, held)| (chain.as_slice(), held));
    for (chain, resource) in core::iter::once((&[][..], document)).chain(reached) {
        match text(resource, "resourceType") {
            Some(REPORT) => results.share_one_time(chain, resource)?,
            Some(RESULT) => results.are_withdrawn_together(chain, resource)?,
            _ => {}
        }
    }
    Ok(())
}

/// The results a run reached and what it stored of them.
struct Results<'a> {
    resolved: &'a Resolved,
    arrived: &'a [Arrival],
    displaced: &'a [Arrival],
}

impl<'a> Results<'a> {
    /// Returns every arrival of the resource `literal` names.
    fn arrivals(&self, literal: &str) -> impl Iterator<Item = &'a Arrival> {
        self.arrived
            .iter()
            .chain(self.displaced)
            .filter(move |arrival| arrival.reference() == Some(literal))
    }

    /// Whether the run stored something of the resource `literal` names. One that
    /// left nothing in the record is given nothing either.
    fn stores(&self, literal: &str) -> bool {
        self.arrivals(literal).next().is_some()
    }

    /// Returns the resource `literal` names in the one `chain` leads to, with the
    /// references that lead to it.
    fn named(&self, chain: &[String], literal: &str) -> (Vec<String>, Option<&'a Value>) {
        let mut chain = chain.to_vec();
        chain.push(String::from(literal));
        let resource = self.resolved.get(&chain);
        (chain, resource)
    }

    /// Checks that the results of `report` all state the time of their event when
    /// the report states none and one of them gave the event its time.
    fn share_one_time(&self, chain: &[String], report: &Value) -> Result<(), EngineError> {
        let states_one = report
            .as_object()
            .is_some_and(|members| members.keys().any(|name| name.starts_with("effective")));
        let results = references(report, "result");
        let gives = |literal: &str| {
            self.arrivals(literal).any(|arrival| {
                arrival
                    .location()
                    .fhir()
                    .is_some_and(|path| path.starts_with(TIME))
            })
        };
        if states_one || !results.iter().any(|&(_, literal)| gives(literal)) {
            return Ok(());
        }
        let mut first: Option<(String, &str)> = None;
        for (index, literal) in results {
            if !self.stores(literal) {
                continue;
            }
            let path = format!("{REPORT}.result[{index}]");
            let (chain, result) = self.named(chain, literal);
            let time = at_the_time(&path, result, first.as_ref())?;
            let held = (path, time);
            for (place, member) in
                result.map_or_else(Vec::new, |panel| references(panel, "hasMember"))
            {
                if self.stores(member) {
                    let path = format!("{}.resolve().hasMember[{place}]", held.0);
                    at_the_time(&path, self.named(&chain, member).1, Some(&held))?;
                }
            }
            first.get_or_insert(held);
        }
        Ok(())
    }

    /// Checks that each stored member of `panel` is withdrawn when the panel is.
    fn are_withdrawn_together(&self, chain: &[String], panel: &Value) -> Result<(), EngineError> {
        let withdrawn =
            |result: &'a Value| text(result, "status").filter(|status| WITHDRAWN.contains(status));
        let Some(status) = text(panel, "status").filter(|status| WITHDRAWN.contains(status)) else {
            return Ok(());
        };
        let valid = references(panel, "hasMember")
            .into_iter()
            .find(|&(_, member)| {
                self.stores(member) && self.named(chain, member).1.and_then(withdrawn).is_none()
            });
        let Some((place, _)) = valid else {
            return Ok(());
        };
        let panel = text(panel, "id").map_or_else(
            || chain.last().cloned().unwrap_or_else(|| RESULT.to_owned()),
            |id| format!("{RESULT}/{id}"),
        );
        Err(EngineError::WithdrawnPanel {
            panel,
            status: status.to_owned(),
            member: format!("{RESULT}.hasMember[{place}]"),
        })
    }
}

/// Returns the time `result`, which the report names at `path`, states, when it is
/// the one of `other`.
fn at_the_time<'a>(
    path: &str,
    result: Option<&'a Value>,
    other: Option<&(String, &str)>,
) -> Result<&'a str, EngineError> {
    let time = result
        .and_then(|result| text(result, "effectiveDateTime"))
        .ok_or_else(|| EngineError::TimeOfAnother {
            result: path.to_owned(),
        })?;
    match other {
        Some((other, held)) if !is_one_time(held, time) => Err(EngineError::TimesDiffer {
            result: path.to_owned(),
            other: other.clone(),
        }),
        _ => Ok(time),
    }
}

/// Whether two values of a FHIR `dateTime` are one moment, also when they name it with two offsets.
///
/// A date alone is no moment, so it is only the same date.
pub(crate) fn is_one_time(one: &str, other: &str) -> bool {
    let instant = |value: &str| value.parse::<Timestamp>().ok();
    one == other || instant(one).is_some_and(|moment| instant(other) == Some(moment))
}

/// Returns the string `resource` holds under `name`.
fn text<'a>(resource: &'a Value, name: &str) -> Option<&'a str> {
    resource.get(name).and_then(Value::as_str)
}

/// Returns each literal reference in the list `element` of `resource`, with its
/// place.
fn references<'a>(resource: &'a Value, element: &str) -> Vec<(usize, &'a str)> {
    resource
        .get(element)
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter_map(|(place, held)| Some((place, text(held, "reference")?)))
        .collect()
}
