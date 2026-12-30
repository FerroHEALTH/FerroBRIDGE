// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every FHIR resource one stored composition version maps to, as the
//! facade's read answers each of them: the outbound FHIR lane's input.
//!
//! Each program whose template the composition names runs over each entry
//! it holds, the entry bound in the identity map exactly as a search binds
//! a row, and the run's own resource and every resource it creates beside
//! it are rendered with their ids, `meta.versionId` and `meta.source`. No
//! specification governs which resources a composition is emitted as: our
//! own design, the set `Composition/$document` and the search answer.

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::resolve::versions::reads;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::cdr::CdrClient;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::engine;
use crate::facade::handlers::complete;
use crate::facade::handlers::read;
use crate::facade::handlers::render;
use crate::facade::ingest::Refused;
use crate::facade::ingest::binding::EntrySite;
use crate::facade::orders::Orders;
use crate::facade::programs::Loaded;

/// One resource a composition version maps to.
#[derive(Debug, Clone)]
pub(crate) struct Resource {
    /// The resource type.
    pub(crate) kind: String,
    /// The logical id the identity map holds for it.
    pub(crate) id: String,
    /// The resource, decorated as a read answers it.
    pub(crate) body: Object,
}

impl Resource {
    /// Returns the literal reference `[type]/[id]` the resource is addressed
    /// by (FHIR R4 references.html §2.3.0.2).
    #[must_use]
    pub(crate) fn reference(&self) -> String {
        format!("{}/{}", self.kind, self.id)
    }

    /// Returns whether the resource is of a type that names a subject and
    /// carries none.
    #[must_use]
    pub(crate) fn lacks_subject(&self) -> bool {
        complete::lacks_subject(&self.body, &self.kind)
    }
}

/// Returns every resource the composition `version` of the EHR `ehr_id`
/// maps to, in program order and, within a program, entry order.
///
/// A composition no loaded program's template names maps to none, and an entry
/// about somebody else than the patient is no resource of the patient, so it
/// is counted in the log and left out. A program whose resources another one
/// creates in its own run adds none, so each goes out once, with the resource
/// that refers to it ([`fhirconnect::resolve::program::Program::creates_every`]).
///
/// # Errors
///
/// Every refusal a read of one of the resources answers, carrying its
/// status: the identity map, the engine and a terminology server that did
/// not answer. The facade renders it as its `OperationOutcome`.
pub(crate) async fn resources_of(
    facade: &Facade,
    client: &CdrClient,
    ehr_id: &EhrId,
    version: &ObjectVersionId,
    composition: &Composition,
) -> Result<Vec<Resource>, Refused> {
    let Some(template_id) = composition
        .archetype_details
        .as_ref()
        .and_then(|details| details.template_id.as_ref())
        .map(|template| template.value.clone())
    else {
        return Ok(Vec::new());
    };
    let source = render::composition_url(client.base_url(), ehr_id, version)?;
    let subject = render::subject_of(facade, ehr_id).await?;
    let programs = facade.programs();
    let session = facade.translator().session();
    // For each resource type a program over the very version of the record takes it alone, so no
    // record goes out twice and no type is left out.
    let is_own = |loaded: &Loaded| loaded.index().template_id() == template_id;
    let types = |loaded: &Loaded| loaded.program().resource().as_str();
    let own_types: BTreeSet<&str> = (programs.loaded().iter())
        .filter(|loaded| is_own(loaded))
        .map(types)
        .collect();
    let chosen: Vec<&Loaded> = (programs.loaded().iter())
        .filter(|loaded| {
            is_own(loaded)
                || (!own_types.contains(types(loaded))
                    && reads(loaded.index().template_id(), &template_id))
        })
        .collect();
    let mut resources = Vec::new();
    for loaded in chosen
        .iter()
        .filter(|part| !(chosen.iter()).any(|whole| whole.program().creates_every(part.program())))
    {
        let program = loaded.program();
        let resource_type = program.resource().as_str();
        let canonical = read::version::canonical(ehr_id, composition, loaded.index())?;
        let entries = engine::entry::entries_of(program, loaded.index(), &canonical)
            .map_err(Refused::from)?;
        let orders = Orders::of(
            &facade.settings().system_id,
            client,
            program,
            &[(ehr_id, version)],
        )
        .await;
        let every = entries.len();
        let own: Vec<_> = entries
            .into_iter()
            .filter(engine::entry::Entry::is_about_patient)
            .collect();
        let left_out = every.saturating_sub(own.len());
        if left_out > 0 {
            tracing::warn!(
                resource_type,
                left_out,
                "entries about somebody else than the patient were left out"
            );
        }
        let about = own.len();
        let own: Vec<_> = (own.into_iter())
            .filter(engine::entry::Entry::is_admitted)
            .collect();
        let not_admitted = about.saturating_sub(own.len());
        if not_admitted > 0 {
            tracing::warn!(
                resource_type,
                not_admitted,
                "entries the condition of the context does not admit were left out"
            );
        }
        for entry in own {
            let (id, _binding) = facade
                .ingest(client.clone())
                .bind_entry(EntrySite {
                    program: loaded,
                    resource_type,
                    ehr_id,
                    version,
                    composition: &canonical,
                    entry: &entry,
                })
                .await?;
            let order = orders.standing(&canonical, version, &entry);
            let (own, created) = render::render_document(
                program,
                loaded.index(),
                &entry.view(&canonical),
                render::Origin::new(facade, &id, version, &source, subject.as_ref())
                    .ordered(&order)
                    .unmarked(),
                &session,
            )
            .await?;
            render::log_outcome(&own);
            for rendered in std::iter::once(own).chain(created) {
                resources.push(resource(rendered.body));
            }
        }
    }
    Ok(resources)
}

/// Returns the resource `body` is, named by its own `resourceType` and `id`,
/// which the render wrote.
fn resource(body: Object) -> Resource {
    let text = |name: &str| {
        body.get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    Resource {
        kind: text("resourceType"),
        id: text("id"),
        body,
    }
}
