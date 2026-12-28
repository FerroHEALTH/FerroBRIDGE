// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory result that belongs to another one, such as an antibiotic to
//! the organism it was tested on, and the report that gives the two together.
//!
//! By itself such a result does not say what it is about, so it is not given
//! alone, and the answer names that report. No specification says what such an
//! answer holds: our own design.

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

/// Returns the report that `result` stands in, as the wire names it, or its
/// composition when no mapping of this deployment gives that report.
pub(super) async fn report_of(
    facade: &Facade,
    client: &CdrClient,
    held: Held<'_>,
    result: &Entry,
) -> Result<String, Refused> {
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
        return Ok(format!("{REPORT}/{}", id.as_str()));
    }
    Ok(format!("the composition {}", held.version.value()))
}
