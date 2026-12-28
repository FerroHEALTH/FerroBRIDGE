// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory result that belongs to another one, such as an antibiotic to
//! the organism it was tested on, and the report that gives the two together.
//!
//! By itself such a result does not say what it is about, so it is not given
//! alone, and the answer names that report. No specification says what such an
//! answer holds: our own design.

use std::collections::BTreeSet;

use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::CanonicalComposition;

use crate::cdr::CdrClient;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::engine::entry::Entry;
use crate::facade::engine::entry::entries_of;
use crate::facade::ingest::Refused;
use crate::facade::ingest::binding::EntrySite;

/// The type of the resource that gives a result beside the one it belongs to.
const REPORT: &str = "DiagnosticReport";

/// The composition an entry stands in.
#[derive(Clone, Copy)]
pub(super) struct Held<'a> {
    /// The EHR the composition is in.
    pub(super) ehr_id: &'a EhrId,
    /// Its version.
    pub(super) version: &'a ObjectVersionId,
    /// Its content.
    pub(super) composition: &'a CanonicalComposition,
}

/// Where a result is read together with the one it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Place {
    /// The report of this name.
    Report(String),
    /// A report with panels that no read gives, as one from before release 0.0.47.
    Earlier {
        /// The name of the report.
        report: String,
        /// The composition version that holds it.
        composition: String,
    },
    /// The composition version, of which no mapping of this deployment gives a report.
    Record(String),
}

impl Place {
    /// Returns the name of the report, or of the composition where it has none.
    pub(super) fn name(&self) -> String {
        match self {
            Self::Report(report) | Self::Earlier { report, .. } => report.clone(),
            Self::Record(composition) => format!("the composition {composition}"),
        }
    }
}

/// Returns the sentences that say how to read a result with the one it belongs to,
/// in `places`.
pub(crate) fn read_in(places: &BTreeSet<Place>) -> String {
    let mut reports = Vec::new();
    let mut apart = Vec::new();
    for place in places {
        match place {
            Place::Report(report) => reports.push(report.as_str()),
            Place::Earlier { report, composition } => apart.push(format!(
                "{report} was stored before release 0.0.47 and cannot be read until the whole report is sent again with PUT to that id: until then, read the composition {composition} in the CDR"
            )),
            Place::Record(composition) => {
                apart.push(format!("Read the composition {composition} in the CDR"));
            }
        }
    }
    if !reports.is_empty() {
        apart.insert(
            0,
            format!(
                "Read {}, where the hasMember of a result lists those that belong to it",
                reports.join(", ")
            ),
        );
    }
    apart.join(". ")
}

/// Returns the report that `result` stands in, or its composition when no mapping of
/// this deployment gives that report.
pub(super) async fn report_of(
    facade: &Facade,
    client: &CdrClient,
    held: Held<'_>,
    result: &Entry,
) -> Result<Place, Refused> {
    let programs = facade.programs();
    let reports = programs.loaded().iter().filter(|loaded| {
        loaded.program().resource().as_str() == REPORT
            && loaded.index().template_id() == held.composition.template_id()
    });
    for program in reports {
        let entries = entries_of(program.program(), program.index(), held.composition)?;
        let Some(entry) = entries.iter().find(|entry| entry.surrounds(result)) else {
            continue;
        };
        let (id, _binding) = facade
            .ingest(client.clone())
            .bind_entry(EntrySite {
                program,
                resource_type: REPORT,
                ehr_id: held.ehr_id,
                version: held.version,
                composition: held.composition,
                entry,
            })
            .await?;
        let report = format!("{REPORT}/{}", id.as_str());
        return Ok(if entry.has_unnamed_panels() {
            Place::Earlier {
                report,
                composition: held.version.value().to_owned(),
            }
        } else {
            Place::Report(report)
        });
    }
    Ok(Place::Record(held.version.value().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::Place;
    use super::read_in;
    use std::collections::BTreeSet;

    #[test]
    fn a_report_that_no_read_gives_is_never_named_as_the_place_to_read() {
        let told = read_in(&BTreeSet::from([
            Place::Report(String::from("DiagnosticReport/new")),
            Place::Earlier {
                report: String::from("DiagnosticReport/old"),
                composition: String::from("c::system::1"),
            },
        ]));
        assert_eq!(
            "Read DiagnosticReport/new, where the hasMember of a result lists those that belong to it. \
             DiagnosticReport/old was stored before release 0.0.47 and cannot be read until the whole \
             report is sent again with PUT to that id: until then, read the composition c::system::1 in \
             the CDR",
            told
        );
    }
}
