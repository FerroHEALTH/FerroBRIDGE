// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The natural keys of a resource's rows (`docs/architecture.md` §5.6).
//!
//! The writer keys every row by an EHR and a versioned object, which a FHIR
//! resource does not have, so both are name-based UUIDs (RFC 9562 §5.5): the
//! EHR of the reference the resource names its subject by (a `Patient` names
//! itself), and the object of the resource's `type/id`. A FHIR id is unique in
//! one server only, so the namespace of both is a UUID of the source the
//! resource was read from ([`System`]). The version is
//! `meta.versionId` when it is a positive integer and `1` otherwise, so a new
//! version of a resource replaces its rows and a re-run of the same input
//! writes the same keys. No specification governs the keys: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are read as the JSON the input holds"
)]

use omop_cdm::graph::key::{
    ArchetypeRootPath, Discriminator, MappingName, OccurrencePath, RecordKey, Source,
};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use serde_json::Value;
use uuid::Uuid;

/// The `creating_system_id` of every version the route keys a row by.
const SYSTEM_ID: &str = "ferrobridge.fhir-omop";

/// The namespace of the name-based UUIDs, a fixed random value of the
/// bridge's own, so the keys are stable across runs and installations.
const NAMESPACE: Uuid = Uuid::from_u128(0x3c8e_51a2_d94b_4f07_a6c1_2e7b_90f4_d385);

/// The system a load reads its resources from, by the name `[etl] source` gives
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct System {
    name: String,
    /// The namespace of the UUIDs of its resources.
    namespace: Uuid,
}

impl System {
    /// Names the system `name`.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        let namespace = Uuid::new_v5(&NAMESPACE, name.as_bytes());
        Self { name, namespace }
    }

    /// Returns the name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the UUID of the resource or the subject `reference` (`type/id`)
    /// of this system.
    #[must_use]
    pub fn uuid(&self, reference: &str) -> Uuid {
        Uuid::new_v5(&self.namespace, reference.as_bytes())
    }
}

/// Returns the source the rows of `resource`, of type `kind`, are keyed by,
/// or why it cannot be named.
///
/// # Errors
///
/// Returns why when the resource carries no id or names no subject.
pub fn source_of(system: &System, resource: &Value, kind: &str) -> Result<Source, String> {
    let id = resource
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("the {kind} resource carries no id"))?;
    let subject = if kind == "Patient" {
        format!("Patient/{id}")
    } else {
        ["subject", "patient"]
            .into_iter()
            .find_map(|name| resource.pointer(&format!("/{name}/reference")))
            .and_then(Value::as_str)
            .filter(|reference| !reference.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("the {kind} resource {kind}/{id} names no subject"))?
    };
    let ehr =
        HierObjectId::new(system.uuid(&subject).to_string()).map_err(|error| error.to_string())?;
    let version = resource
        .pointer("/meta/versionId")
        .and_then(Value::as_str)
        .and_then(|version| version.parse::<u32>().ok());
    source(system, &ehr, &format!("{kind}/{id}"), version)
}

/// Returns the source of the resource `reference` (`type/id`) of `system` in
/// the EHR `ehr`, at `version`, `1` when it is none or not positive.
///
/// # Errors
///
/// Returns why when the identifiers do not form.
pub fn source(
    system: &System,
    ehr: &HierObjectId,
    reference: &str,
    version: Option<u32>,
) -> Result<Source, String> {
    let object = system.uuid(reference);
    let version = version.filter(|version| *version > 0).unwrap_or(1);
    let version_uid = ObjectVersionId::new(format!("{object}::{SYSTEM_ID}::{version}"))
        .map_err(|error| error.to_string())?;
    Ok(Source::new(ehr.clone(), version_uid))
}

/// Returns the key of a row the map named `mapping` wrote for the resource
/// `root` (`type/id`) that `source` names.
///
/// `place` is the row's occurrence in the map's target, its index among the
/// map's rows and its branch, the index of its concept among those one code
/// names.
///
/// # Errors
///
/// Returns why when the resource writes more rows than a key counts or a
/// part of the key does not form.
pub fn row(
    source: &Source,
    root: &str,
    (occurrence, entry, branch): (&str, usize, usize),
    mapping: &MappingName,
) -> Result<RecordKey, String> {
    let counted =
        |index: usize| u16::try_from(index).map_err(|_many| format!("{root} writes too many rows"));
    let (entry, branch) = (counted(entry)?, counted(branch)?);
    Ok(RecordKey::new(
        source,
        ArchetypeRootPath::new(root).map_err(|error| error.to_string())?,
        OccurrencePath::new(occurrence).map_err(|error| error.to_string())?,
        Discriminator::new(mapping.clone(), entry, branch),
    ))
}

/// Returns the key of the row the map `mapping` writes for `kind`/`id` of
/// `system`.
///
/// A foreign key names that row when a map writes the resource's id into
/// it, in the EHR `ehr`. Each such map writes one row per
/// resource, so the key holds at every version of the resource.
///
/// # Errors
///
/// Returns why when the id is empty or a part of the key does not form.
pub fn referenced(
    (system, ehr): (&System, &HierObjectId),
    (kind, id): (&str, &str),
    mapping: &str,
) -> Result<RecordKey, String> {
    if id.is_empty() {
        return Err(format!("{mapping} names a {kind} with no id"));
    }
    let root = format!("{kind}/{id}");
    let mapping = MappingName::new(mapping).map_err(|error| error.to_string())?;
    row(
        &source(system, ehr, &root, None)?,
        &root,
        ("/", 0, 0),
        &mapping,
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{System, source_of};

    #[test]
    fn the_keys_are_stable_and_one_patient_holds_one_ehr() {
        let system = System::new("clinic-a");
        let source = |resource, kind| source_of(&system, &resource, kind).expect("a source");
        let patient = source(json!({"resourceType": "Patient", "id": "p1"}), "Patient");
        let condition = json!({"resourceType": "Condition", "id": "c1",
                               "subject": {"reference": "Patient/p1"}});
        let first = source(condition.clone(), "Condition");
        assert_eq!(patient.ehr_id(), first.ehr_id());
        assert_eq!(
            first.versioned_object_uid(),
            source(condition, "Condition").versioned_object_uid()
        );
        assert_ne!(patient.versioned_object_uid(), first.versioned_object_uid());
    }

    #[test]
    fn one_id_names_another_resource_and_person_in_another_system() {
        let patient = json!({"resourceType": "Patient", "id": "1"});
        let of =
            |system: &str| source_of(&System::new(system), &patient, "Patient").expect("a source");
        let (first, second) = (of("clinic-a"), of("clinic-b"));
        assert_ne!(first.ehr_id(), second.ehr_id());
        assert_ne!(first.versioned_object_uid(), second.versioned_object_uid());
        assert_eq!(first.ehr_id(), of("clinic-a").ehr_id());
    }

    #[test]
    fn a_resource_with_no_id_or_no_subject_is_refused() {
        let system = System::new("clinic-a");
        assert!(source_of(&system, &json!({"resourceType": "Patient"}), "Patient").is_err());
        assert!(
            source_of(
                &system,
                &json!({"resourceType": "Condition", "id": "c1"}),
                "Condition"
            )
            .is_err()
        );
    }
}
