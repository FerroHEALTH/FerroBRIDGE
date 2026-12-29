// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The guards: functions that say whether a row runs over what the record holds.
//!
//! A cell refuses a value that FHIR has no form for, and a refusal takes the
//! whole resource with it. Where the element is one the resource can do without,
//! its row names a guard: over such a value the row does not run, the rest of the
//! resource goes out, and the run names the element as left out. A condition of
//! FHIRconnect compares one value with a list, so it cannot ask this. No
//! specification defines the functions: our own design.

use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;

use crate::engine::lens::Lens as _;
use crate::engine::lens::interval::DateTimeIntervalLens;
use crate::engine::library::port_value;
use crate::engine::library::range_in_words;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;
use crate::engine::traverse::functions::SELF_PORT;

/// The guard of an interval of dates that goes out as a `Period`.
pub const PERIOD_WITH_ITS_BOUNDS: &str = "periodWithItsBounds";

/// The guard of a row that says that an illness is over, or quiet.
pub const STAGE_IN_CODES: &str = "stageInCodes";

/// The guard of a row that quotes what [`STAGE_IN_CODES`] holds back.
pub const STAGE_IN_WORDS: &str = "stageInWords";

/// The guard of a row for a resource that is all its entry holds, as the one
/// medicine of an order.
pub const ALONE_IN_ENTRY: &str = "aloneInEntry";

/// The guard of a row for a resource that is one part of an entry that has
/// several, as one medicine of an order of three.
pub const ONE_OF_SEVERAL: &str = "oneOfSeveral";

/// The terminology of a code an archetype defines itself.
const LOCAL: &str = "local";

/// The parts of a problem, below its archetype, that may say in words how the
/// illness stands: the resolution phase, the remission status and the episodicity of
/// CKM `problem_qualifier.v2`.
const STAGES: &[&str] = &[
    "data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0083]",
    "data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0089]",
    "data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0001]",
];

/// One guard: its name, the ports it looks at and what it says of them.
#[derive(Debug, Clone, Copy)]
pub struct Guard {
    /// The name a `mappingCode` writes.
    pub code: &'static str,
    /// The openEHR ports, relative to the mapping's `with.openehr`.
    pub ports: &'static [&'static str],
    /// Whether the row runs over the values at the ports.
    pub admits: fn(&Ports) -> Result<bool, MappingCodeError>,
}

/// Every guard.
pub const GUARDS: &[Guard] = &[
    Guard {
        code: PERIOD_WITH_ITS_BOUNDS,
        ports: &[SELF_PORT],
        admits: period_with_its_bounds,
    },
    Guard {
        code: STAGE_IN_CODES,
        ports: STAGES,
        admits: stage_in_codes,
    },
    Guard {
        code: STAGE_IN_WORDS,
        ports: STAGES,
        admits: |ports| stage_in_codes(ports).map(|in_codes| !in_codes),
    },
    Guard {
        code: ALONE_IN_ENTRY,
        ports: &[],
        admits: |ports| Ok(!ports.is_one_of_several()),
    },
    Guard {
        code: ONE_OF_SEVERAL,
        ports: &[],
        admits: |ports| Ok(ports.is_one_of_several()),
    },
    Guard {
        code: range_in_words::NO_RANGE_IN_WORDS,
        ports: range_in_words::PORTS,
        admits: range_in_words::is_a_remark,
    },
];

/// Returns the guard `code` names, `None` for any other function.
#[must_use]
pub fn of(code: &str) -> Option<&'static Guard> {
    GUARDS.iter().find(|guard| guard.code == code)
}

/// Whether a `Period` states the interval: it includes both its bounds (R4
/// `datatypes.html#Period`), so it has no form for one up to a date and not with it.
fn period_with_its_bounds(ports: &Ports) -> Result<bool, MappingCodeError> {
    let held = port_value::<DvInterval<DvDateTime>>(PERIOD_WITH_ITS_BOUNDS, ports, SELF_PORT)?;
    Ok(held.is_none_or(|interval| DateTimeIntervalLens.get(&interval).is_ok()))
}

/// Whether each part that is there is a code of the archetype itself. Words, or a
/// code of another terminology, can say that the illness came back, which nothing
/// here reads.
fn stage_in_codes(ports: &Ports) -> Result<bool, MappingCodeError> {
    for port in STAGES {
        let is_read = match port_value::<DvText>(STAGE_IN_CODES, ports, port)? {
            None => true,
            Some(DvText::DvCodedText(coded)) => coded.defining_code.terminology_id.value == LOCAL,
            Some(DvText::DvText(_)) => false,
        };
        if !is_read {
            return Ok(false);
        }
    }
    Ok(true)
}
