// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The draft `EEHRxF` Annex X data groups as individual facade resources (draft
//! act Art 7(2)), through the `eehrxf` Annex X project: each group's resource
//! answers the IHE `QEDm` 3.0.0 PCC-44 searches its option asks for and reads
//! back by the id the search answers, with the profile its context names.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::consent::exchange::Settings as ExchangeSettings;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::endpoint::Endpoints;
use ferrobridge_server::facade::programs;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::identity::store::Store;
use ferrobridge_testkit::conformance::Case;
use ferrobridge_testkit::conformance::Corpus;
use ferrobridge_testkit::conformance::record;
use ferrobridge_testkit::fixtures::CKM_EHDS_ARCHETYPES;
use ferrobridge_testkit::fixtures::CKM_MEDICATION_ARCHETYPES;
use ferrobridge_testkit::fixtures::CKM_PATIENT_SUMMARY_ARCHETYPES;
use ferrobridge_testkit::fixtures::FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE;
use ferrobridge_testkit::fixtures::FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE_ID;
use ferrobridge_testkit::fixtures::FERROBRIDGE_EHDS_RECORD_TEMPLATE;
use ferrobridge_testkit::fixtures::FERROBRIDGE_EHDS_RECORD_TEMPLATE_ID;
use ferrobridge_testkit::fixtures::FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE;
use ferrobridge_testkit::fixtures::FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE_ID;
use ferrobridge_testkit::fixtures::FERROBRIDGE_RELATED_PERSON_ADL2;
use ferrobridge_testkit::fixtures::FERROBRIDGE_RELATED_PERSON_ID;
use ferrobridge_testkit::fixtures::FERROEHR_PATIENT_PERSON_ADL2;
use ferrobridge_testkit::fixtures::FERROEHR_PATIENT_PERSON_ID;
use ferrobridge_testkit::fixtures::FERROEHR_PROFESSIONAL_PERSON_ADL2;
use ferrobridge_testkit::fixtures::FERROEHR_PROFESSIONAL_PERSON_ID;
use ferrobridge_testkit::fixtures::ORGANISATION_OPT;
use ferrobridge_testkit::fixtures::ORGANISATION_TEMPLATE_ID;
use http::StatusCode;
use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_rm::draft::access_control::terminology::AccessDefault;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::super::EHR_ID;
use super::super::Harness;
use super::super::VERSION_ONE;
use super::super::handle;
use super::super::settings;
use super::super::stub::mount_read;
use super::SUBJECT;
use super::get;
use super::matches;
use super::mount_rows;

/// The shipped Annex X project the facade loads as its mapping directory.
const ANNEX_X: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/annex-x"
);

/// The CDR's extensions root under the stub, as the reference CDR serves it.
const EXTENSIONS: &str = "/ferroehr/rest/extensions/v1";

/// HL7 Europe Base and Core 2.0.1.
const BASE: &str = "http://hl7.eu/fhir/base/StructureDefinition";

/// Returns the canonical JSON of the ADL 2 operational template `template`
/// built over `archetypes`, as the reference CDR serves it.
fn operational<'a>(
    template: &str,
    archetypes: impl Iterator<Item = &'a (&'a str, &'a str)>,
) -> Result<String, Box<dyn Error>> {
    let mut repository = ArchetypeRepository::default();
    for (file, source) in archetypes {
        let archetype = parse_artefact(source, Dialect::Adl14)
            .map_err(|errors| format!("{file}: {errors:?}"))?;
        repository.insert(archetype);
    }
    let parsed = parse_artefact(template, Dialect::Adl2)
        .map_err(|errors| format!("the template: {errors:?}"))?;
    let raw = create_opt(&parsed, &repository)
        .map_err(|errors| format!("the operational template: {errors:?}"))?;
    Ok(openehr_its::json::to_canonical_json(&raw.template))
}

/// Returns the canonical JSON of the operational template of the ADL 2
/// demographic definition `source`, as the reference CDR serves it.
fn party_template(source: &str) -> Result<String, Box<dyn Error>> {
    let archetype =
        parse_artefact(source, Dialect::Adl2).map_err(|errors| format!("{errors:?}"))?;
    let raw = create_opt(&archetype, &ArchetypeRepository::default())?;
    Ok(openehr_its::json::to_canonical_json(&raw.template))
}

/// Mounts `template` as the CDR serves an ADL 2 template: on the `adl2`
/// route alone.
async fn mount_template(cdr: &MockServer, id: &str, template: String) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!("/definition/template/adl1.4/{id}")))
        .respond_with(ResponseTemplate::new(404))
        .mount(cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!("/definition/template/adl2/{id}")))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/json")
                .insert_header("ETag", format!("\"{id}\""))
                .set_body_string(template),
        )
        .mount(cdr)
        .await;
}

/// Mounts the CDR's list of ADL 2 templates, `held` its ids.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn mount_list(cdr: &MockServer, held: &[&str]) {
    let list: Vec<serde_json::Value> = held
        .iter()
        .map(|id| {
            serde_json::json!({
                "template_id": id,
                "concept": "Synthetic",
                "archetype_id": "openEHR-EHR-COMPOSITION.health_summary.v1",
                "created_timestamp": "2026-01-01T00:00:00Z"
            })
        })
        .collect();
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/definition/template/adl2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list))
        .with_priority(if held.is_empty() { 9 } else { 1 })
        .mount(cdr)
        .await;
}

/// Mounts the templates of the party contexts.
async fn mount_parties(cdr: &MockServer) -> Result<(), Box<dyn Error>> {
    for (id, source) in [
        (FERROEHR_PATIENT_PERSON_ID, FERROEHR_PATIENT_PERSON_ADL2),
        (
            FERROEHR_PROFESSIONAL_PERSON_ID,
            FERROEHR_PROFESSIONAL_PERSON_ADL2,
        ),
        (
            FERROBRIDGE_RELATED_PERSON_ID,
            FERROBRIDGE_RELATED_PERSON_ADL2,
        ),
    ] {
        mount_template(cdr, id, party_template(source)?).await;
    }
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/definition/template/adl1.4/{ORGANISATION_TEMPLATE_ID}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/xml")
                .set_body_string(ORGANISATION_OPT),
        )
        .mount(cdr)
        .await;
    Ok(())
}

/// Returns a harness whose facade runs the Annex X project, its subject
/// bound to the suite's EHR.
async fn annex_x() -> Result<Harness, Box<dyn Error>> {
    annex_x_with(Endpoints::default()).await
}

/// Returns the Annex X harness serving `endpoints` beside its FHIR base.
async fn annex_x_with(endpoints: Endpoints) -> Result<Harness, Box<dyn Error>> {
    annex_x_over(endpoints, None).await
}

/// Returns the Annex X harness serving `endpoints`, and the access directives
/// as `Consent` under the default access `consent` when it is set, over the
/// stub CDR's extensions root.
async fn annex_x_over(
    endpoints: Endpoints,
    consent: Option<AccessDefault>,
) -> Result<Harness, Box<dyn Error>> {
    annex_x_from(Path::new(ANNEX_X), endpoints, consent).await
}

/// Returns the harness of [`annex_x_over`] over the mappings of `directory`.
async fn annex_x_from(
    directory: &Path,
    endpoints: Endpoints,
    consent: Option<AccessDefault>,
) -> Result<Harness, Box<dyn Error>> {
    let cdr = MockServer::start().await;
    let consent = match consent {
        Some(default_access) => Some(ExchangeSettings {
            extensions_root: url::Url::parse(&format!("{}{EXTENSIONS}", cdr.uri()))?,
            default_access,
        }),
        None => None,
    };
    mount_template(
        &cdr,
        FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE_ID,
        operational(
            FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE,
            CKM_MEDICATION_ARCHETYPES
                .iter()
                .chain(CKM_PATIENT_SUMMARY_ARCHETYPES.iter()),
        )?,
    )
    .await;
    mount_template(
        &cdr,
        FERROBRIDGE_EHDS_RECORD_TEMPLATE_ID,
        operational(
            FERROBRIDGE_EHDS_RECORD_TEMPLATE,
            CKM_MEDICATION_ARCHETYPES
                .iter()
                .chain(CKM_EHDS_ARCHETYPES.iter()),
        )?,
    )
    .await;
    mount_template(
        &cdr,
        FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE_ID,
        operational(
            FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE,
            CKM_MEDICATION_ARCHETYPES.iter(),
        )?,
    )
    .await;
    for (id, opt) in [
        (
            "KDS_Laborbericht",
            ferrobridge_testkit::fixtures::KDS_LABORBERICHT_OPT,
        ),
        (
            "KDS_Laborauftrag",
            ferrobridge_testkit::fixtures::KDS_LABORAUFTRAG_OPT,
        ),
    ] {
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!("/definition/template/adl1.4/{id}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("Content-Type", "application/xml")
                    .set_body_string(opt),
            )
            .mount(&cdr)
            .await;
    }
    mount_list(&cdr, &[]).await;
    mount_parties(&cdr).await?;
    let set = programs::read_set(directory)?;
    let base = format!("{}/", cdr.uri()).parse()?;
    let client = CdrClient::new(&CdrConfig::new(base).with_demographic(true))?;
    let templates = programs::fetch_templates(std::slice::from_ref(&set), &client, None).await?;
    let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
    let store = Arc::new(MemoryStore::default());
    programs::check_parties(&compiled, true)?;
    let built = Facade::new(compiled, handle(&store), client, served(&cdr).await);
    let catalog = ferrobridge_server::facade::search::load(directory, &built.programs())?;
    let facade = Arc::new(
        built
            .with_search(catalog, Limits::default())
            .with_endpoints(Some(endpoints))
            .with_consent(consent),
    );
    bind(&store).await?;
    Ok(Harness { cdr, store, facade })
}

/// Binds the synthetic patient's pseudonym to [`EHR_ID`] and to the party
/// [`SUBJECT`] names in `store`.
async fn bind(store: &MemoryStore) -> Result<(), Box<dyn Error>> {
    let person = PersonId::new("http://example.org/fhir", super::PSEUDONYM)?;
    store.record_ehr(&person, &EhrId::new(EHR_ID)?).await?;
    let party = SUBJECT.trim_start_matches("Patient/");
    store.record_party(party, &person).await?;
    Ok(())
}

/// The identifier system the synthetic patients' national ids are in, an
/// accepted source domain of the stub identity source.
const NATIONAL_ID: &str = "http://example.org/fhir/sid/synthetic-national-id";

/// Returns the facade settings asking the stub identity source on `cdr`,
/// which accepts the synthetic patients' national ids.
async fn served(cdr: &MockServer) -> ferrobridge_server::facade::Settings {
    let accepted = [
        crate::support::SOURCE_DOMAIN,
        NATIONAL_ID,
        "http://example.org/fhir",
    ];
    crate::support::served_identity_accepting(cdr, settings(), &accepted).await
}

/// One Annex X group served as a resource: its context, a resource it maps,
/// the `QEDm` searches its option asks for, and the profile it answers with.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
struct Group {
    /// The Annex X data group.
    name: &'static str,
    /// The context mapping that maps its resource into a composition.
    context: &'static str,
    /// The resource type the group is served as.
    resource_type: &'static str,
    /// The archetype of the entry the context starts at.
    archetype: &'static str,
    /// The profile every resource of the group claims.
    profile: String,
    /// A resource the context maps, claiming the group's profile unless it
    /// states its own.
    resource: serde_json::Value,
    /// The searches, relative to `[type]?`, each answering the resource.
    searches: &'static [&'static str],
}

mod consent;
mod dose;
mod endpoint;
mod groups;
mod party;
mod queries;
mod versions;
mod written;

use endpoint::serve_endpoint;
use groups::groups;
use party::party_groups;
use party::patient;
use party::serve_party;

/// Returns the composition `group`'s context maps its resource to.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn composition_of(harness: &Harness, group: &Group) -> serde_json::Value {
    let mut resource = group.resource.clone();
    if resource.get("meta").is_none() {
        resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    }
    harness.composition_under(group.context, &resource)
}

/// Returns the record `group` is read from.
///
/// A context that only reads builds none, so its record is built by the same
/// rows with their `unidirectional` taken off.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn record_of(harness: &Harness, group: &Group) -> Result<serde_json::Value, Box<dyn Error>> {
    if group.name != "EHDSBodyStructure" {
        return Ok(composition_of(harness, group));
    }
    let directory = tempfile::tempdir()?;
    for entry in std::fs::read_dir(ANNEX_X)? {
        let entry = entry?;
        let name = entry.file_name();
        let mut text = std::fs::read_to_string(entry.path())?;
        if name == "ferrobridge_anatomical_location.v1.BodyStructure.yml" {
            text = text.replace("    unidirectional: \"openEHR->fhir\"\n", "");
        }
        std::fs::write(directory.path().join(name), text)?;
    }
    let both = annex_x_from(directory.path(), Endpoints::default(), None).await?;
    Ok(composition_of(&both, group))
}

/// Returns the first node of `archetype` in `value`, at any depth.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn node_of<'a>(value: &'a serde_json::Value, archetype: &str) -> Option<&'a serde_json::Value> {
    // NOTE: an ADL 2 template's data names the archetype with its full version,
    // `<id>.v2.0.0`, which the major version `<id>.v2` identifies.
    if value["archetype_node_id"]
        .as_str()
        .and_then(|id| id.strip_prefix(archetype))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    {
        return Some(value);
    }
    match value {
        serde_json::Value::Object(members) => {
            members.values().find_map(|child| node_of(child, archetype))
        }
        serde_json::Value::Array(items) => items.iter().find_map(|child| node_of(child, archetype)),
        _ => None,
    }
}

/// Returns the row of `composition` whose bound nodes, as many as a search
/// of the suite binds, are each its entry of `archetype`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn entry_row(
    composition: &serde_json::Value,
    archetype: &str,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let entry =
        node_of(composition, archetype).ok_or(format!("no {archetype} entry in {composition}"))?;
    Ok(serde_json::json!([
        EHR_ID,
        VERSION_ONE,
        composition,
        entry,
        entry,
        entry
    ]))
}

/// Returns the resource type of `group`.
const fn type_of(group: &Group) -> &'static str {
    group.resource_type
}

/// The 33 data groups of draft `EEHRxF` Annex X, in the order of its tables.
const ANNEX_X_GROUPS: [&str; 33] = [
    "EHDSAddress",
    "EHDSAdministeredDosage",
    "EHDSAdvanceDirective",
    "EHDSAlert",
    "EHDSAllergyIntolerance",
    "EHDSAttachment",
    "EHDSBodyStructure",
    "EHDSCarePlan",
    "EHDSCondition",
    "EHDSCurrentPregnancyStatus",
    "EHDSDevice",
    "EHDSDeviceUse",
    "EHDSDosage",
    "EHDSEncounter",
    "EHDSEndpoint",
    "EHDSHealthProfessional",
    "EHDSHumanName",
    "EHDSImmunisation",
    "EHDSLaboratoryObservation",
    "EHDSLocation",
    "EHDSMedicationAdministration",
    "EHDSMedication",
    "EHDSMedicationUse",
    "EHDSObservation",
    "EHDSOrganisation",
    "EHDSPatient",
    "EHDSPregnancyHistory",
    "EHDSProcedure",
    "EHDSRelatedPerson",
    "EHDSServiceRequest",
    "EHDSSpecimen",
    "EHDSTelecom",
    "EHDSTravelHistory",
];

/// Fails with `reason` unless `holds`.
fn ensure(holds: bool, reason: impl FnOnce() -> String) -> Result<(), Box<dyn Error>> {
    if holds { Ok(()) } else { Err(reason().into()) }
}

/// Holds every search of `group` to one answer with the group's profile, and
/// returns that resource as it reads back by its id.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn serve(group: &Group) -> Result<serde_json::Value, Box<dyn Error>> {
    let harness = annex_x().await?;
    let composition = record_of(&harness, group).await?;
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let resource_type = type_of(group);
    let mut ids = Vec::new();
    for search in group.searches {
        let (status, body) = get(&harness, &format!("{resource_type}?{search}")).await?;
        ensure(status == StatusCode::OK, || {
            format!("{search} answered {status}: {body}")
        })?;
        let found = matches(&body);
        ensure(found.len() == 1, || {
            format!("{search} answered {} matches", found.len())
        })?;
        let profile = &found[0]["resource"]["meta"]["profile"];
        ensure(*profile == serde_json::json!([group.profile]), || {
            format!("{search} answered the profile {profile}")
        })?;
        ids.push(
            found[0]["resource"]["id"]
                .as_str()
                .ok_or("an id")?
                .to_owned(),
        );
    }
    ids.dedup();
    ensure(ids.len() == 1, || {
        format!("the searches answered the ids {ids:?}")
    })?;
    let id = ids.first().ok_or("an id")?.clone();
    let (status, read) = get(&harness, &format!("{resource_type}/{id}")).await?;
    ensure(status == StatusCode::OK, || {
        format!("the read answered {status}: {read}")
    })?;
    ensure(
        read["meta"]["profile"] == serde_json::json!([group.profile]),
        || format!("the read answered the profile {}", read["meta"]["profile"]),
    )?;
    Ok(read)
}

/// A group served as the resource another group's resource references and
/// its run creates: included by that group's search and read by its id.
struct Included {
    /// The group whose resource references it.
    by: &'static str,
    /// The `_include` value, `[type]:[parameter]`.
    include: &'static str,
    /// The resource type it is served as.
    resource_type: &'static str,
    /// The profile it answers with.
    profile: String,
}

/// Returns the groups served as included resources, by name.
fn included_groups() -> Vec<(&'static str, Included)> {
    vec![
        (
            "EHDSMedication",
            Included {
                by: "EHDSMedicationUse",
                include: "MedicationStatement:medication",
                resource_type: "Medication",
                profile: format!("{BASE}/medication-eu-core"),
            },
        ),
        (
            "EHDSDevice",
            Included {
                by: "EHDSDeviceUse",
                include: "DeviceUseStatement:device",
                resource_type: "Device",
                profile: String::from("http://hl7.eu/fhir/eps/StructureDefinition/device-eu-eps"),
            },
        ),
    ]
}

/// A data-type group, asserted in a served resource that carries it.
struct Embedded {
    /// The group whose resource carries it.
    by: &'static str,
    /// The JSON pointer of the element in that resource.
    pointer: &'static str,
}

/// Returns the data-type groups the suite asserts, by name.
const fn embedded_groups() -> [(&'static str, Embedded); 3] {
    [
        (
            "EHDSDosage",
            Embedded {
                by: "EHDSMedicationUse",
                pointer: "/dosage/0/text",
            },
        ),
        (
            "EHDSAdministeredDosage",
            Embedded {
                by: "EHDSMedicationAdministration",
                pointer: "/dosage/dose/value",
            },
        ),
        (
            "EHDSAttachment",
            Embedded {
                by: "EHDSAdvanceDirective",
                pointer: "/sourceAttachment/url",
            },
        ),
    ]
}

/// The data-type groups asserted in the served `Patient`, by name, with the
/// JSON pointer of the element.
const PATIENT_PARTS: [(&str, &str); 3] = [
    ("EHDSHumanName", "/name/0/family"),
    ("EHDSAddress", "/address/0/city"),
    ("EHDSTelecom", "/telecom/0/system"),
];

/// Returns the served group named `name`.
fn group_named(name: &str) -> Result<Group, Box<dyn Error>> {
    groups()
        .into_iter()
        .find(|group| group.name == name)
        .ok_or_else(|| format!("no served group {name}").into())
}

/// Serves an included group: the search of the group that references it
/// includes it, and it reads back by its id with its profile.
async fn serve_included(included: &Included) -> Result<(), Box<dyn Error>> {
    let group = group_named(included.by)?;
    let harness = annex_x().await?;
    let composition = composition_of(&harness, &group);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(
        &harness,
        &format!(
            "{}?patient={SUBJECT}&_include={}",
            group.resource_type, included.include
        ),
    )
    .await?;
    ensure(status == StatusCode::OK, || {
        format!("the search answered {status}: {body}")
    })?;
    let id = body["entry"]
        .as_array()
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry["search"]["mode"] == "include")
        })
        .and_then(|entry| entry["resource"]["id"].as_str())
        .ok_or_else(|| format!("the search includes no {}", included.resource_type))?
        .to_owned();
    let (status, read) = get(&harness, &format!("{}/{id}", included.resource_type)).await?;
    ensure(status == StatusCode::OK, || {
        format!("the read answered {status}: {read}")
    })?;
    ensure(
        read["meta"]["profile"] == serde_json::json!([included.profile]),
        || format!("the read answered the profile {}", read["meta"]["profile"]),
    )
}

/// Serves a data-type group: the served resource that carries it reads back
/// with the element.
async fn serve_embedded(embedded: &Embedded) -> Result<(), Box<dyn Error>> {
    let group = group_named(embedded.by)?;
    let read = serve(&group).await?;
    ensure(read.pointer(embedded.pointer).is_some(), || {
        format!("{} answered no {}: {read}", group.name, embedded.pointer)
    })
}

/// Serves `EHDSLocation`: the context of an encounter composition, searched
/// by its location's name and read back by the id the search answers.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn serve_location() -> Result<serde_json::Value, Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, &group_named("EHDSEncounter")?);
    composition["context"]["location"] = serde_json::json!("Ward 3");
    composition["context"]["health_care_facility"] = serde_json::json!({
        "_type": "PARTY_IDENTIFIED",
        "name": "Synthetic Hospital"
    });
    mount_rows(
        &harness.cdr,
        &[entry_row(
            &composition,
            "openEHR-EHR-COMPOSITION.ferrobridge_ehds_record.v1",
        )?],
    )
    .await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(&harness, "Location?name=Ward").await?;
    ensure(status == StatusCode::OK, || {
        format!("the search answered {status}: {body}")
    })?;
    let found = matches(&body);
    ensure(found.len() == 1, || {
        format!("the search answered {} matches: {body}", found.len())
    })?;
    let id = found[0]["resource"]["id"]
        .as_str()
        .ok_or("an id")?
        .to_owned();
    let (status, read) = get(&harness, &format!("Location/{id}")).await?;
    ensure(status == StatusCode::OK, || {
        format!("the read answered {status}: {read}")
    })?;
    ensure(
        read["meta"]["profile"] == serde_json::json!([format!("{BASE}/location-eu-core")])
            && read["name"] == "Ward 3"
            && read["managingOrganization"]["display"] == "Synthetic Hospital",
        || format!("the read answered {read}"),
    )?;
    Ok(read)
}

/// Returns the verdict on the Annex X group `name`.
async fn verdict(name: &str) -> Result<(), Box<dyn Error>> {
    if name == "EHDSEndpoint" {
        return serve_endpoint().await;
    }
    if name == "EHDSLocation" {
        return serve_location().await.map(drop);
    }
    if let Some((_, party)) = party_groups().into_iter().find(|(held, _)| *held == name) {
        return serve_party(&party).await.map(drop);
    }
    if let Some((_, pointer)) = PATIENT_PARTS.iter().find(|(held, _)| *held == name) {
        let read = serve_party(&patient()).await?;
        return ensure(read.pointer(pointer).is_some(), || {
            format!("EHDSPatient answered no {pointer}: {read}")
        });
    }
    if let Ok(group) = group_named(name) {
        return serve(&group).await.map(drop);
    }
    if let Some((_, included)) = included_groups()
        .into_iter()
        .find(|(held, _)| *held == name)
    {
        return serve_included(&included).await;
    }
    if let Some((_, embedded)) = embedded_groups()
        .into_iter()
        .find(|(held, _)| *held == name)
    {
        return serve_embedded(&embedded).await;
    }
    Err("the facade serves no resource of this group yet".into())
}

#[tokio::test]
async fn conformance_the_annex_x_groups_hold_their_pass_list() -> Result<(), Box<dyn Error>> {
    let served = groups();
    let mut cases = Vec::with_capacity(ANNEX_X_GROUPS.len());
    for name in ANNEX_X_GROUPS {
        cases.push(match verdict(name).await {
            Ok(()) => Case::pass(name),
            Err(reason) => Case::fail(name, reason.to_string()),
        });
    }
    let outcome = record(Corpus::EehrxfAnnexX, &cases)?;
    assert!(
        outcome.regressed.is_empty(),
        "groups the {} pass list records are no longer served: {:?}",
        Corpus::EehrxfAnnexX,
        outcome.regressed
    );
    for group in &served {
        assert!(
            cases
                .iter()
                .any(|case| case.id() == group.name && case.failure().is_none()),
            "{} is not served: {:?}",
            group.name,
            cases.iter().find(|case| case.id() == group.name)
        );
    }
    Ok(())
}
