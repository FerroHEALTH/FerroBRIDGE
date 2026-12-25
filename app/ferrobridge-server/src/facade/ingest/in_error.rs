// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update that says its resource was entered in error.
//!
//! FHIR R4 defines the status as "This electronic record should never have
//! existed" (`CodeSystem/event-status`), and openEHR has no such status for a
//! composition: it withdraws one ([`super::withdrawal`]). So the update of a
//! resource the CDR holds withdraws the composition that holds it, as a result
//! an HL7 v2 message takes back does. A read answers `410` afterwards, and
//! every earlier version stays readable. R4 leaves open what such an update
//! does (`http.html` §3.1.0.7): our own design.

use fhir_types::codec::Value;
use fhirconnect::engine::identity::ROOT_PATH;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::program::target::OpenehrTarget;
use fhirconnect::resolve::program::target::Target;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::matching::node_id_matches;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::cdr::ids::ContributionUid;
use crate::cdr::ids::EhrId;
use crate::facade::engine::entry::entries_of;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::status;

use super::Ingest;
use super::Refused;
use super::Update;
use super::binding::canonical_as;
use super::refusal::stored_identifier;

/// The status R4 gives a resource that should never have existed.
const ENTERED_IN_ERROR: &str = "entered-in-error";

/// The classes of the openEHR EHR IM that hold clinical content of their own.
const ENTRIES: [&str; 6] = [
    "OBSERVATION",
    "EVALUATION",
    "INSTRUCTION",
    "ACTION",
    "ADMIN_ENTRY",
    "GENERIC_ENTRY",
];

/// Whether `resource` says it was entered in error: in its `status`, or in the
/// `verificationStatus` a `Condition` and an `AllergyIntolerance` have instead.
#[must_use]
pub(crate) fn stated(resource: &Value) -> bool {
    let is = |held: &Value| held.as_str() == Some(ENTERED_IN_ERROR);
    resource.get("status").is_some_and(is)
        || resource
            .get("verificationStatus")
            .and_then(|status| status.get("coding"))
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(|coding| coding.get("code"))
            .any(is)
}

/// A resource the CDR holds that its sender calls entered in error.
#[derive(Debug, Clone)]
pub(crate) struct InError {
    /// The program that maps the resource.
    pub(crate) program: Loaded,
    /// The resource, and where the identity map binds it.
    pub(crate) update: Update,
    /// The version the sender means, when it names one.
    pub(crate) follows: Option<ObjectVersionId>,
}

impl Ingest<'_> {
    /// Returns this ingest withdrawing the composition of each of `resources`,
    /// in the CONTRIBUTION [`Ingest::ingest_bundle`] commits or in one of
    /// their own ([`Ingest::withdraw_in_error`]).
    #[must_use]
    pub(crate) fn with_in_error(mut self, resources: Vec<InError>) -> Self {
        self.in_error = resources;
        self
    }

    /// Withdraws the compositions of the resources this ingest names as
    /// entered in error from the EHR `ehr_id`, as one CONTRIBUTION of
    /// deletions alone.
    ///
    /// # Errors
    ///
    /// The refusal of [`Ingest::in_error_versions`], and the CDR's refusal of
    /// the commit, a `412` when another writer changed a composition in
    /// between. Nothing is withdrawn then. A `500` for an identity store that
    /// cannot be written comes after the compositions are withdrawn.
    pub(crate) async fn withdraw_in_error(
        &self,
        ehr_id: &EhrId,
    ) -> Result<ContributionUid, Refused> {
        let versions = self.in_error_versions(ehr_id).await?;
        let (contribution, _returned) = self.commit_all(ehr_id, &[], &[], &versions).await?;
        self.forget_withdrawn(&versions).await?;
        Ok(contribution)
    }

    /// Returns the latest version of the composition of each resource this
    /// ingest names as entered in error.
    ///
    /// # Errors
    ///
    /// Returns a `422` when a composition holds more than the resource, since
    /// withdrawing it would take that out of the record too; a `409` for one
    /// in another EHR, or one that waits for a person's decision; a `412` when
    /// the sender names another version than the latest; a `410` for one that
    /// is deleted; and every other refusal of the CDR's read.
    pub(super) async fn in_error_versions(
        &self,
        ehr_id: &EhrId,
    ) -> Result<Vec<ObjectVersionId>, Refused> {
        let mut versions = Vec::with_capacity(self.in_error.len());
        for resource in &self.in_error {
            let Update { id, binding } = &resource.update;
            let container = binding
                .container(id)
                .map_err(|error| stored_identifier(&error))?;
            if binding.ehr_id != ehr_id.as_str() {
                return Err(Refused::new(
                    StatusCode::CONFLICT,
                    Issue::error(IssueType::Conflict).diagnosing(
                        "the resources entered in error are in the records of several patients, and one contribution changes one record",
                    ),
                ));
            }
            self.decided(&container).await?;
            let (latest, standing) = self
                .read(ehr_id, &UidBasedId::HierObjectId(container))
                .await?;
            let latest = latest.ok_or_else(|| {
                Refused::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Issue::error(IssueType::Exception)
                        .diagnosing("the CDR answered a composition with no ETag"),
                )
            })?;
            if resource
                .follows
                .as_ref()
                .is_some_and(|named| *named != latest)
            {
                return Err(Refused::of_answer(
                    &status::Answer::new(
                        status::PRECONDITION_FAILED,
                        String::from("the composition changed since the version the update names"),
                    )
                    .with_entity_tag(latest.version_tree_id().value()),
                ));
            }
            if !alone(&resource.program, &standing, &binding.entry_path)? {
                return Err(Refused::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Issue::error(IssueType::NotSupported).diagnosing(format!(
                        "the composition that holds {}/{} holds other content too, and withdrawing it would take that out of the record, so nothing is withdrawn",
                        resource.program.program().resource().as_str(),
                        id.as_str()
                    )),
                ));
            }
            versions.push(latest);
        }
        Ok(versions)
    }
}

/// Whether the entry `path` names is the only content of `standing`: the one
/// entry of `program` in it, beside entries that belong to the same resource
/// because the program maps their archetype too.
///
/// # Errors
///
/// Returns a [`Refused`] when the composition does not read back, a `404` when
/// it no longer holds the entry, and a refusal when its entries cannot be
/// named.
#[expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]
fn alone(program: &Loaded, standing: &Composition, path: &str) -> Result<bool, Refused> {
    let index = program.index();
    let whole = canonical_as(standing, index.template_id(), index.generation())?;
    let entries = entries_of(program.program(), index, &whole)?;
    let Some(entry) = entries.iter().find(|entry| entry.identity_path() == path) else {
        return Err(Refused::new(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotFound)
                .diagnosing("the composition no longer holds the entry the resource names"),
        ));
    };
    if entries.len() > 1 {
        return Ok(false);
    }
    let mut mapped = Vec::new();
    for root in program.program().roots() {
        archetypes(root.mappings(), &mut mapped);
    }
    let own = |node: &serde_json::Value, id: &str| {
        mapped.iter().any(|known| node_id_matches(known, id))
            || path != ROOT_PATH && entry.holds(&whole, node)
    };
    Ok(only(whole.value(), &own))
}

/// Whether every openEHR entry at or below `value` is one `own` knows.
#[expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]
fn only(value: &serde_json::Value, own: &impl Fn(&serde_json::Value, &str) -> bool) -> bool {
    let text = |name: &str| value.get(name).and_then(serde_json::Value::as_str);
    if text("_type").is_some_and(|class| ENTRIES.contains(&class)) {
        return own(value, text("archetype_node_id").unwrap_or_default());
    }
    match value {
        serde_json::Value::Object(members) => members.values().all(|member| only(member, own)),
        serde_json::Value::Array(items) => items.iter().all(|item| only(item, own)),
        _ => true,
    }
}

/// Collects the archetype ids on the way to every openEHR node `mappings`
/// name.
fn archetypes(mappings: &[Mapping], found: &mut Vec<String>) {
    for mapping in mappings {
        archetypes(mapping.followed_by(), found);
        match mapping.method() {
            Method::Slot { mappings, .. }
            | Method::SlotContext { mappings, .. }
            | Method::Reference { mappings, .. } => archetypes(mappings, found),
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => {}
        }
        let mut push = |target: &OpenehrTarget| {
            let path = target.node().aql_path().as_str();
            found.extend(
                path.split('[')
                    .skip(1)
                    .filter_map(|step| step.split([']', ',', ' ']).next())
                    .filter(|id| id.starts_with("openEHR-"))
                    .map(String::from),
            );
        };
        if let Some(target) = mapping.openehr() {
            push(target);
        }
        for written in mapping
            .manual()
            .iter()
            .flat_map(fhirconnect::resolve::program::manual::Manual::openehr)
        {
            if let Target::Openehr(target) = written.target() {
                push(target);
            }
        }
    }
}

/// Returns what a sender is told of a resource whose composition was
/// withdrawn.
#[must_use]
pub(crate) fn withdrawn() -> Issue {
    Issue::information(IssueType::Deleted).diagnosing(
        "the resource was entered in error, so its composition is withdrawn from the record; its earlier versions stay readable",
    )
}

#[cfg(test)]
mod tests {
    use super::only;
    use super::stated;
    use fhir_types::codec::Value;

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_resource_says_it_was_entered_in_error_in_either_status() {
        let says = |resource| stated(&Value::from_serde_json(resource));
        assert!(says(serde_json::json!({ "status": "entered-in-error" })));
        assert!(says(serde_json::json!({
            "verificationStatus": { "coding": [{ "code": "entered-in-error" }] }
        })));
        assert!(!says(serde_json::json!({ "status": "completed" })));
        assert!(!says(serde_json::json!({
            "note": [{ "text": "entered-in-error" }]
        })));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_entry_of_another_archetype_in_a_section_is_other_content() {
        let entry =
            |class: &str, id: &str| serde_json::json!({ "_type": class, "archetype_node_id": id });
        let own = |_: &serde_json::Value, id: &str| id == "a";
        let one = serde_json::json!({ "content": [entry("ACTION", "a")] });
        let two = serde_json::json!({ "content": [
            entry("ACTION", "a"),
            { "_type": "SECTION", "archetype_node_id": "s", "items": [entry("EVALUATION", "b")] }
        ] });
        assert!(only(&one, &own));
        assert!(!only(&two, &own));
    }
}
