// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR server page's capability: the facade's `CapabilityStatement`
//! reduced to the facts the page draws.
//!
//! The reduction keeps the FHIR version and, per resource type, its
//! profile count, interactions, search parameters and operations (FHIR R4
//! `capabilitystatement.html`); no specification governs which facts a
//! page shows: our own design.

use ferrobridge_operator_api::capability::{Capability, Resource};
use fhir_types::r4::capability_statement::CapabilityStatement;

/// The configuration keys the FHIR server page shows: the facade, the
/// issuers whose tokens it takes, and the listener's TLS.
pub const SECTIONS: [&str; 3] = ["facade", "auth", "server.tls"];

/// What `statement` declares, as the page draws it: its FHIR version and
/// each resource of its `rest` blocks.
#[must_use]
pub fn reduced(statement: &CapabilityStatement) -> Capability {
    let words = |values: Vec<Option<String>>| values.into_iter().flatten().collect();
    Capability {
        fhir_version: statement.fhir_version.value.clone(),
        resources: statement
            .rest
            .iter()
            .flat_map(|rest| rest.resource.iter())
            .map(|resource| Resource {
                r#type: resource.r#type.value.clone().unwrap_or_default(),
                supported_profiles: u32::try_from(resource.supported_profile.len())
                    .unwrap_or(u32::MAX),
                interactions: words(
                    resource
                        .interaction
                        .iter()
                        .map(|interaction| interaction.code.value.clone())
                        .collect(),
                ),
                search_params: words(
                    resource
                        .search_param
                        .iter()
                        .map(|param| param.name.value.clone())
                        .collect(),
                ),
                operations: words(
                    resource
                        .operation
                        .iter()
                        .map(|operation| operation.name.value.clone())
                        .collect(),
                ),
            })
            .collect(),
    }
}
