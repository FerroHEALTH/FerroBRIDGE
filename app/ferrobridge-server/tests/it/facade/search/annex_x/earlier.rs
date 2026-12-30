// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Records that an earlier release stored under the earlier version of their template, through
//! the present set (#3788): over the facade in the reference CDR and over the outbound lane,
//! both behind the `FERROBRIDGE_E2E` gate, and the refusal of a record under another major
//! version (openEHR AM Identification §4.4.2, §4.4.3).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::cdr::template::UploadOutcome;
use ferrobridge_server::facade::endpoint::Endpoints;
use ferrobridge_server::facade::search::{self, Limits};
use ferrobridge_server::facade::{Facade, programs};
use ferrobridge_server::mappings::shipped::{Library, Shipped};
use ferrobridge_server::walk;
use ferrobridge_testkit::containers;
use fhirconnect::model::load::MappingSet;
use http::{Request, StatusCode, header};
use serde_json::Value;

use super::groups::groups;
use super::written::{about, shipped_facade};
use super::{
    ANNEX_X, Group, SUBJECT, annex_x, beside, composition_of, entry_row, get, group_named, matches,
    mount_rows,
};
use crate::facade::outbound::{put, sent};
use crate::facade::stub::{mount_read, mount_version_read};
use crate::facade::{Harness, VERSION_ONE, app_over, call};
use crate::support::PATIENT_SYSTEM;

/// The templates of the set with an earlier version, which releases up to 0.0.43 shipped as
/// `v1.0.0`.
const TEMPLATES: [&str; 3] = [
    "openEHR-EHR-COMPOSITION.ferrobridge_patient_summary",
    "openEHR-EHR-COMPOSITION.ferrobridge_ehds_record",
    "openEHR-EHR-COMPOSITION.ferrobridge_ehds_administration",
];

/// `text` with the present version of each of [`TEMPLATES`] written as `version`.
fn under(text: &str, version: &str) -> String {
    let mut text = text.to_owned();
    for template in TEMPLATES {
        text = text.replace(
            &format!("{template}.v1.1.0"),
            &format!("{template}.{version}"),
        );
    }
    text
}

/// The mapping set and the three templates v0.0.43 shipped, as its tag holds them.
const RELEASED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/fhirconnect/tests/fixtures/released/annex-x-v0.0.43"
);

/// The template files the server ships, without the [`TEMPLATES`], which come from [`RELEASED`].
///
/// The name of a section in the summary of that release has no node identifier, which AOM2 asks
/// of every object node (VCOID), so `FerroEHR` refuses the file as it was. It gets the identifier
/// that the next release gave it, as a site that stored records under it had to.
fn released_templates() -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let adl = |path: &Path| walk::has_extension(path, &["adl", "adls", "adlt"]);
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/eehrxf/templates");
    let mut files = walk::files(Path::new(RELEASED), adl)?;
    let released: Vec<_> = (files.iter())
        .filter_map(|file| file.file_name().map(ToOwned::to_owned))
        .collect();
    assert_eq!(TEMPLATES.len(), released.len(), "{released:?}");
    files.extend(walk::files(&shipped, |path| {
        adl(path)
            && !path
                .file_name()
                .is_some_and(|name| released.iter().any(|one| one == name))
    })?);
    let read = |file: std::path::PathBuf| {
        let text = std::fs::read_to_string(&file)?;
        let text = if file.starts_with(RELEASED) {
            text.replace("DV_TEXT matches", "DV_TEXT[at0.1] matches")
        } else {
            text
        };
        Ok((file.display().to_string(), text))
    };
    files.into_iter().map(read).collect()
}

/// The mapping set v0.0.43 shipped, of the files `keep` names, with the directory it is read from.
fn released_set(
    keep: impl Fn(&str) -> bool,
) -> Result<(tempfile::TempDir, MappingSet), Box<dyn Error>> {
    let mapping = tempfile::tempdir()?;
    for file in std::fs::read_dir(Path::new(RELEASED))? {
        let file = file?;
        let name = file.file_name();
        let name = name.to_str().ok_or("a name")?;
        if keep(name) && !walk::has_extension(&file.path(), &["adlt"]) {
            let text = std::fs::read_to_string(file.path())?;
            std::fs::write(mapping.path().join(name), text)?;
        }
    }
    let set = programs::read_set(mapping.path())?;
    Ok((mapping, set))
}

/// The templates `set` maps over, as v0.0.43 built them. Each of [`TEMPLATES`] is a `v1.0.0`.
fn released_library(set: &MappingSet) -> Result<Library, Box<dyn Error>> {
    let files = released_templates()?;
    let files = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()));
    let library = Library::over(std::slice::from_ref(set), files)?;
    for template in library.iter() {
        let is_present = TEMPLATES
            .iter()
            .any(|one| template.id() == format!("{one}.v1.1.0"));
        assert!(!is_present, "{}", template.id());
    }
    Ok(library)
}

/// A facade of v0.0.43: the set and the templates of that release, over the CDR and the
/// identity map of `present`.
async fn of_an_earlier_release(
    cdr: &containers::Cdr,
    present: &Facade,
) -> Result<Arc<Facade>, Box<dyn Error>> {
    let client = CdrClient::new(&CdrConfig::new(cdr.base_url().parse()?))?;
    let parties: Vec<&str> = Shipped::named("annex-x")
        .ok_or("the set is shipped")?
        .with_parties(false)
        .left_out()
        .collect();
    let (mapping, set) = released_set(|name| !parties.contains(&name))?;
    let library = released_library(&set)?;
    let mut templates = BTreeMap::new();
    let mut refused = Vec::new();
    for template in library.iter() {
        if TEMPLATES.iter().any(|one| template.id().starts_with(one))
            && let UploadOutcome::Refused(answered) =
                client.upload_template(template.form()).await?
        {
            refused.push(format!("{}: {}", template.id(), answered.body()));
        }
        templates.insert(template.id().to_owned(), Arc::clone(template.index()));
    }
    assert!(refused.is_empty(), "the CDR refuses {refused:#?}");
    let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
    let catalog = search::load(mapping.path(), &compiled)?;
    let settings = present.settings().clone();
    Ok(Arc::new(
        Facade::new(compiled, present.store_handle(), client, settings)
            .with_search(catalog, Limits::default()),
    ))
}

/// What `facade` answers to a GET of `path`.
async fn got(facade: &Arc<Facade>, path: &str) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let request = Request::get(format!("/fhir/{path}")).body(Body::empty())?;
    call(app_over(facade), request).await
}

/// The template the latest version of the composition at `source` stands under.
async fn template_of(cdr: &containers::Cdr, source: &str) -> Result<String, Box<dyn Error>> {
    let (_, held) = source.split_once("/ehr/").ok_or("the EHR of the record")?;
    let (container, _) = held.split_once("::").ok_or("a version")?;
    let base = cdr.base_url().trim_end_matches('/');
    let answered = reqwest::Client::new()
        .get(format!("{base}/ehr/{container}"))
        .header("Accept", "application/json")
        .send()
        .await?;
    let composition: Value = answered.error_for_status()?.json().await?;
    let id = &composition["archetype_details"]["template_id"]["value"];
    Ok(id.as_str().ok_or("the template")?.to_owned())
}

/// The members of `before` and `after` that differ.
fn differing(before: &Value, after: &Value) -> Vec<String> {
    let names = [before, after].map(Value::as_object).into_iter().flatten();
    let all: BTreeSet<&String> = names.flat_map(|members| members.keys()).collect();
    let differs = |name: &&String| before[*name] != after[*name];
    let shown = |name: &String| format!("{name}: {} / {}", before[name], after[name]);
    all.into_iter().filter(differs).map(shown).collect()
}

/// Where a composition says in which setting of care it was made.
const SETTING: &str = "/context/setting";

/// Whether the tag of `resource` names the setting of care as what the record holds beside it.
fn names_the_setting(resource: &Value) -> bool {
    let tags = resource["meta"]["tag"].as_array().into_iter().flatten();
    let mut held = tags.filter_map(|tag| tag["extension"].as_array()).flatten();
    held.any(|one| one["valueString"] == SETTING)
}

/// The resource of `group` with what v0.0.43 had a place for: it kept no status of a medicine and
/// one category of a directive, and stored the rest without a word of them.
fn as_held(mut group: Group) -> Group {
    match group.name {
        "EHDSMedicationUse" => group.resource["status"] = serde_json::json!("unknown"),
        "EHDSAdvanceDirective" => {
            let category = group.resource["category"][0].clone();
            group.resource["category"] = serde_json::json!([category]);
        }
        _ => {}
    }
    group
}

/// The members of `before`, a read of `group` through the earlier release, that `read`, the same
/// read through `now`, gives in another way and without a word.
async fn changed(
    now: &Arc<Facade>,
    group: &Group,
    (before, read): (&Value, &Value),
) -> Result<Vec<String>, Box<dyn Error>> {
    let (mut before, mut after) = (before.clone(), read.clone());
    // v0.0.43 kept the class of a visit and the category of an administration in the setting.
    if ["EHDSEncounter", "EHDSMedicationAdministration"].contains(&group.name) {
        if !names_the_setting(read) {
            return Ok(vec![format!("the setting is not named: {read}")]);
        }
        for resource in [&mut before, &mut after] {
            resource["meta"]["tag"].take();
            resource["class"].take();
            resource["category"].take();
        }
    }
    // The device of a statement and the medicine of an order have another id since each is a
    // resource of its own, and the id from before answers `404`.
    for member in ["device", "medicationReference"] {
        let ids = [read, &before].map(|one| one[member]["reference"].as_str());
        if let [Some(present), Some(earlier)] = ids {
            let (status, _) = got(now, present).await?;
            let (gone, _) = got(now, earlier).await?;
            if (status, gone) == (StatusCode::OK, StatusCode::NOT_FOUND) {
                before[member].take();
                after[member].take();
            }
        }
    }
    // R4 `ppc-1` asks for a policy or a rule, so a directive without one says that it is unknown.
    let unknown = serde_json::json!({ "extension": [{
        "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
        "valueCode": "unknown"
    }] });
    let is_unstated = before.get("policyRule").is_none() && read["policyRule"] == unknown;
    if group.name == "EHDSAdvanceDirective" && is_unstated {
        after["policyRule"].take();
    }
    Ok(differing(&before, &after))
}

/// Stores the resource of `group` through `old`, and reads and updates it through `now`.
/// Returns what went another way than for a record of the present release.
async fn carried(
    cdr: &containers::Cdr,
    (old, now): (&Arc<Facade>, &Arc<Facade>),
    group: &Group,
) -> Result<Vec<String>, Box<dyn Error>> {
    let number = format!("SYN-EARLIER-{}", group.name);
    let mut resource = about(as_held(group_named(group.name)?).resource, &number);
    if resource.get("meta").is_none() {
        resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    }
    let posted = resource["resourceType"].as_str().ok_or("a type")?;
    let request = Request::post(format!("/fhir/{posted}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(resource.to_string()))?;
    let (status, created) = call(app_over(old), request).await?;
    if status != StatusCode::CREATED {
        return Err(format!("the earlier release answers the create {status}: {created}").into());
    }
    let person = crate::support::pseudonym_of(PATIENT_SYSTEM, &number);
    let search = format!("{}?patient=Patient/{person}", group.resource_type);
    let (_, body) = got(old, &search).await?;
    let ids: Vec<String> = (matches(&body).iter())
        .filter_map(|one| one["resource"]["id"].as_str().map(str::to_owned))
        .collect();
    let [id] = ids.as_slice() else {
        return Err(format!("the earlier release finds {ids:?}: {body}").into());
    };
    let path = format!("{}/{id}", group.resource_type);
    let (status, before) = got(old, &path).await?;
    if status != StatusCode::OK {
        return Err(format!("the earlier release answers the read {status}: {before}").into());
    }
    let source = before["meta"]["source"].as_str().ok_or("a source")?;
    let stood = template_of(cdr, source).await?;

    let mut failed = Vec::new();
    for path in [path.clone(), format!("{path}/_history/1")] {
        let (status, read) = got(now, &path).await?;
        let other = changed(now, group, (&before, &read)).await?;
        if status != StatusCode::OK || !other.is_empty() {
            failed.push(format!("read {path}: {status} {other:?}"));
        }
    }
    let (status, body) = got(now, &search).await?;
    let found: Vec<&str> = (matches(&body).iter())
        .filter_map(|one| one["resource"]["id"].as_str())
        .collect();
    if status != StatusCode::OK || found != [id.as_str()] {
        failed.push(format!("search: {status} {body}"));
    }

    // The update says all the sender knows, what the earlier release did not store among it.
    let mut sent = about(group.resource.clone(), &number);
    sent["meta"] = resource["meta"].clone();
    sent["id"] = created["id"].clone();
    let updated = format!("/{posted}/{}", created["id"].as_str().ok_or("an id")?);
    let (mut status, mut answer) = beside::send(now, "PUT", &updated, &sent).await?;
    // R4 does not require the category of an administration, so it is refused by name and the
    // sender leaves it out.
    if group.name == "EHDSMedicationAdministration" {
        if status != StatusCode::UNPROCESSABLE_ENTITY || !names_both(&answer, TEMPLATES[2]) {
            failed.push(format!("update with a category: {status} {answer}"));
        }
        sent["category"].take();
        (status, answer) = beside::send(now, "PUT", &updated, &without_nulls(sent)).await?;
    }
    if status != StatusCode::OK {
        failed.push(format!("update: {status} {answer}"));
        return Ok(failed);
    }
    let (status, after) = got(now, &path).await?;
    if status != StatusCode::OK || after["meta"]["versionId"] != "2" {
        failed.push(format!("read after the update: {status} {after}"));
        return Ok(failed);
    }
    if group.name == "EHDSEncounter" && !names_the_setting(&after) {
        failed.push(format!("the setting after the update: {after}"));
    }
    let stands = template_of(cdr, source).await?;
    if stands != stood {
        failed.push(format!("stood under {stood} and stands under {stands}"));
    }
    Ok(failed)
}

/// `resource` without its members that are `null`, which no FHIR JSON has.
fn without_nulls(mut resource: Value) -> Value {
    if let Some(members) = resource.as_object_mut() {
        members.retain(|_, value| !value.is_null());
    }
    resource
}

/// Whether an issue of `outcome` names `template` in its earlier and its present version.
fn names_both(outcome: &Value, template: &str) -> bool {
    let mut issues = outcome["issue"].as_array().into_iter().flatten();
    issues.any(|issue| {
        let said = issue["diagnostics"].as_str().unwrap_or_default();
        ["v1.0.0", "v1.1.0"]
            .iter()
            .all(|version| said.contains(&format!("{template}.{version}")))
    })
}

#[tokio::test]
async fn a_record_of_an_earlier_release_is_read_found_and_updated() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, now) = shipped_facade(&cdr).await?;
    let old = of_an_earlier_release(&cdr, &now).await?;
    let mut failed = Vec::new();
    // A body structure is a part of a diagnosis and is never created on its own (`structures`).
    for group in groups()
        .into_iter()
        .filter(|group| group.name != "EHDSBodyStructure")
    {
        match carried(&cdr, (&old, &now), &group).await {
            Ok(lines) => failed.extend(
                lines
                    .into_iter()
                    .map(|line| format!("{}: {line}", group.name)),
            ),
            Err(error) => failed.push(format!("{}: {error}", group.name)),
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    Ok(())
}

#[tokio::test]
async fn a_record_of_an_earlier_release_goes_out_when_it_changes() -> Result<(), Box<dyn Error>> {
    for name in [
        "EHDSCondition",
        "EHDSEncounter",
        "EHDSMedicationAdministration",
    ] {
        let group = group_named(name)?;
        let harness = annex_x().await?;
        let present = composition_of(&harness, &group).to_string();
        let earlier = under(&present, "v1.0.0");
        assert_ne!(present, earlier, "{name} names its template");
        let Some(bundle) = sent(harness, &serde_json::from_str(&earlier)?).await? else {
            return Ok(());
        };
        assert_eq!(1, put(&bundle, group.resource_type).len(), "{bundle}");
    }
    Ok(())
}

/// A site whose own set maps the diagnoses of a record, over the earlier version of the template,
/// sends its procedures through the shipped set, which reads that version.
#[tokio::test]
async fn a_type_that_the_own_set_of_a_site_does_not_map_goes_out_as_well()
-> Result<(), Box<dyn Error>> {
    let condition = "ferrobridge_ehds_condition.context.yml";
    let (_mapping, own) = released_set(|name| {
        name == condition || !(name.ends_with(".context.yml") || name.ends_with(".search.yml"))
    })?;
    let present = programs::read_set(Path::new(ANNEX_X))?;
    let mut templates = BTreeMap::new();
    for library in [
        Library::of(std::slice::from_ref(&present))?,
        released_library(&own)?,
    ] {
        let indexes = library.iter();
        templates.extend(indexes.map(|one| (one.id().to_owned(), Arc::clone(one.index()))));
    }
    let mut loaded = programs::compile_sets(std::slice::from_ref(&present), &templates)?
        .loaded()
        .to_vec();
    loaded.extend_from_slice(programs::compile_sets(&[own], &templates)?.loaded());
    let compiled = super::compiled::Compiled {
        templates: super::compiled::compiled().await?.templates.clone(),
        programs: programs::Programs::new(loaded),
    };
    let harness = super::annex_x_over(&compiled, Endpoints::default(), None).await?;

    let group = group_named("EHDSCondition")?;
    let mut record = composition_of(&harness, &group);
    let procedure = composition_of(&harness, &group_named("EHDSProcedure")?);
    let sections = record["content"].as_array_mut().ok_or("the sections")?;
    sections.extend(procedure["content"].as_array().cloned().unwrap_or_default());
    let record = serde_json::from_str(&under(&record.to_string(), "v1.0.0"))?;
    let Some(bundle) = sent(harness, &record).await? else {
        return Ok(());
    };
    for kind in ["Condition", "Procedure"] {
        assert_eq!(1, put(&bundle, kind).len(), "{kind}: {bundle}");
    }
    Ok(())
}

#[tokio::test]
async fn an_update_of_one_entry_keeps_the_record_under_its_template() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, now) = shipped_facade(&cdr).await?;
    let old = of_an_earlier_release(&cdr, &now).await?;
    let address = beside::stored(&old, &as_held(group_named("EHDSMedicationUse")?)).await?;
    let stood = beside::composition(&address).await?;
    let named = |held: &Value| held["archetype_details"]["template_id"]["value"].clone();
    assert_eq!(format!("{}.v1.0.0", TEMPLATES[0]), named(&stood));
    let medicines = beside::read(&now, "MedicationStatement", &address).await?;
    assert_eq!(2, medicines.len(), "the medicines beside the diagnosis");
    let diagnoses = beside::read(&now, "Condition", &address).await?;
    let id = diagnoses.first().and_then(|one| one["id"].as_str());
    let id = id.ok_or("the diagnosis has an id")?;

    let mut corrected = beside::resource(&group_named("EHDSCondition")?);
    corrected["id"] = serde_json::json!(id);
    corrected["onsetDateTime"] = serde_json::json!("2026-01-12");
    let path = format!("/Condition/{id}");
    let (status, body) = beside::send(&now, "PUT", &path, &corrected).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!("2026-01-12", body["onsetDateTime"], "{body}");
    let stands = beside::composition(&address).await?;
    assert_eq!(named(&stood), named(&stands), "the RM keeps the root id");
    assert_eq!(stood["archetype_node_id"], stands["archetype_node_id"]);
    beside::kept(&stood, &stands);
    let after = beside::read(&now, "MedicationStatement", &address).await?;
    assert_eq!(medicines, after, "the medicines stand as they stood");
    Ok(())
}

/// A transaction that updates an administration under the earlier template beside a new diagnosis
/// says at the entry of the administration which version its record stands under, and stores
/// neither.
#[tokio::test]
async fn a_refused_transaction_names_the_entry_and_the_version_its_record_stands_under()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, now) = shipped_facade(&cdr).await?;
    let old = of_an_earlier_release(&cdr, &now).await?;
    let mut given = beside::resource(&group_named("EHDSMedicationAdministration")?);
    let (status, stored) = beside::send(&old, "POST", "/MedicationAdministration", &given).await?;
    assert_eq!(StatusCode::CREATED, status, "{stored}");
    let id = stored["id"].as_str().ok_or("an id")?;
    given["id"] = serde_json::json!(id);
    let entries = [
        "urn:uuid:7e4c2a52-0c2b-4b5e-9d5f-0a4d6c3b1e01",
        "urn:uuid:7e4c2a52-0c2b-4b5e-9d5f-0a4d6c3b1e02",
    ];
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            {
                "fullUrl": entries[0],
                "resource": beside::resource(&group_named("EHDSCondition")?),
                "request": { "method": "POST", "url": "Condition" }
            },
            {
                "fullUrl": entries[1],
                "resource": given,
                "request": { "method": "PUT", "url": format!("MedicationAdministration/{id}") }
            }
        ]
    });
    let (status, body) = beside::send(&now, "POST", "", &bundle).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let issues = body["issue"].as_array().ok_or("issues")?;
    let named: Vec<&Value> = issues
        .iter()
        .filter(|one| one["code"] == "not-supported")
        .collect();
    assert_eq!(
        1,
        named.len(),
        "the diagnosis stands under no earlier version: {body}"
    );
    assert!(names_both(&body, TEMPLATES[2]), "{body}");
    let refused = issues.iter().find(|one| one["code"] == "invalid");
    let refused = refused.and_then(|one| one["diagnostics"].as_str());
    let refused = refused.ok_or_else(|| format!("the refusal of the CDR: {body}"))?;
    assert!(refused.contains("reason_for_encounter"), "{body}");
    for value in ["387517004", "Paracetamol", "One gram"] {
        assert!(!body.to_string().contains(value), "{value}: {body}");
    }
    assert_eq!(
        serde_json::json!([entries[1]]),
        named[0]["location"],
        "{body}"
    );
    let (status, held) = got(&now, &format!("MedicationAdministration/{id}")).await?;
    assert_eq!(StatusCode::OK, status, "{held}");
    assert_eq!("1", held["meta"]["versionId"], "nothing is changed: {held}");
    Ok(())
}

/// The composition of `group` as v0.0.43 stored it: under the earlier version, without the entry
/// that only the present one has, and with the `setting` that somebody stated or nobody did.
fn with_setting(
    harness: &Harness,
    group: &Group,
    (code, is_stated): (&str, bool),
) -> Result<Value, Box<dyn Error>> {
    let composition = composition_of(harness, group).to_string();
    let mut held: Value = serde_json::from_str(&under(&composition, "v1.0.0"))?;
    let content = held["content"].as_array_mut().ok_or("the content")?;
    content.retain(|one| {
        super::node_of(one, "openEHR-EHR-EVALUATION.reason_for_encounter.v1").is_none()
    });
    if content.is_empty() {
        held.as_object_mut().ok_or("an object")?.remove("content");
    }
    let setting = &mut held["context"]["setting"]["defining_code"]["code_string"];
    assert!(setting.is_string(), "the setting is filled in");
    *setting = serde_json::json!(code);
    if is_stated {
        let filled = held["feeder_audit"]["feeder_system_item_ids"].as_array_mut();
        let filled = filled.ok_or("what was filled in")?;
        let before = filled.len();
        filled.retain(|one| one["id"] != SETTING);
        assert_eq!(before, filled.len() + 1, "the setting is among them");
    }
    Ok(held)
}

/// v0.0.43 kept the class of a visit and the category of an administration in the setting of
/// care. The present set reads neither from there, so each read names where the record says it. A
/// setting that nobody stated says nothing, and neither does it of a diagnosis.
#[tokio::test]
async fn a_stated_setting_of_an_earlier_release_is_named_and_a_filled_one_is_not()
-> Result<(), Box<dyn Error>> {
    for (name, setting, is_named) in [
        ("EHDSEncounter", ("232", true), true),
        ("EHDSEncounter", ("232", false), false),
        ("EHDSEncounter", ("225", true), false),
        ("EHDSMedicationAdministration", ("232", true), true),
        ("EHDSMedicationAdministration", ("238", true), true),
        ("EHDSMedicationAdministration", ("238", false), false),
        ("EHDSCondition", ("232", true), false),
    ] {
        let group = group_named(name)?;
        let harness = annex_x().await?;
        let held = with_setting(&harness, &group, setting)?;
        mount_rows(&harness.cdr, &[entry_row(&held, group.archetype)?]).await;
        mount_read(&harness.cdr, VERSION_ONE, &held).await;
        mount_version_read(&harness.cdr, VERSION_ONE, &held).await;
        let search = format!("{}?patient={SUBJECT}", group.resource_type);
        let (status, body) = get(&harness, &search).await?;
        assert_eq!(StatusCode::OK, status, "{name}: {body}");
        let found = matches(&body);
        let found = &found.first().ok_or("one is found")?["resource"];
        let path = format!(
            "{}/{}",
            group.resource_type,
            found["id"].as_str().ok_or("an id")?
        );
        let mut answers = vec![(*found).clone()];
        for path in [path.clone(), format!("{path}/_history/1")] {
            let (status, body) = get(&harness, &path).await?;
            assert_eq!(StatusCode::OK, status, "{path}: {body}");
            answers.push(body);
        }
        for read in answers {
            assert_eq!(
                is_named,
                names_the_setting(&read),
                "{name} {setting:?}: {read}"
            );
            assert!(
                read["category"].is_null() || name == "EHDSCondition",
                "{read}"
            );
            let class = (setting.0 == "225").then_some("HH");
            assert_eq!(
                class,
                read["class"]["code"].as_str(),
                "{name} {setting:?}: {read}"
            );
        }
    }
    Ok(())
}

/// Finds the diagnosis of a harness, then has its record stand under `version` of its template,
/// and returns the harness with the path of the diagnosis.
async fn standing_under(version: &str) -> Result<(Harness, String), Box<dyn Error>> {
    let group = group_named("EHDSCondition")?;
    let harness = annex_x().await?;
    let composition = composition_of(&harness, &group);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    let search = format!("Condition?patient={SUBJECT}");
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let id = found.first().and_then(|one| one["resource"]["id"].as_str());
    let path = format!("Condition/{}", id.ok_or("one is found")?);
    let other: Value = serde_json::from_str(&under(&composition.to_string(), version))?;
    mount_read(&harness.cdr, VERSION_ONE, &other).await;
    mount_version_read(&harness.cdr, VERSION_ONE, &other).await;
    Ok((harness, path))
}

/// The diagnosis of the group with the id and the profile an update of `path` sends.
fn diagnosis_at(path: &str) -> Result<Value, Box<dyn Error>> {
    let group = group_named("EHDSCondition")?;
    let (_, id) = path.split_once('/').ok_or("an id")?;
    let mut sent = group.resource;
    sent["id"] = serde_json::json!(id);
    sent["meta"] = serde_json::json!({ "profile": [group.profile] });
    Ok(sent)
}

/// Holds the update of the diagnosis at `path`, under `version`, to a `422` that names both
/// templates and to no write.
async fn never_written(
    harness: &Harness,
    (path, version): (&str, &str),
) -> Result<(), Box<dyn Error>> {
    let sent = diagnosis_at(path)?;
    let request = Request::put(format!("/fhir/{path}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(sent.to_string()))?;
    let (status, body) = call(app_over(&harness.facade), request).await?;
    named_as_refused(status, &body, version)?;
    let asked = harness.cdr.received_requests().await.ok_or("requests")?;
    let written = asked.iter().any(|one| one.method == http::Method::PUT);
    assert!(!written, "nothing is written");
    Ok(())
}

/// Holds an answer to a `422` that names the template of the record, of `version`, and the
/// present one.
fn named_as_refused(status: StatusCode, body: &Value, version: &str) -> Result<(), Box<dyn Error>> {
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let issue = &body["issue"][0];
    assert_eq!("not-supported", issue["code"], "{body}");
    let said = issue["diagnostics"].as_str().ok_or("a text")?;
    for version in [version, "v1.1.0"] {
        let template = format!("{}.{version}", TEMPLATES[0]);
        assert!(said.contains(&template), "{template}: {said}");
    }
    Ok(())
}

#[tokio::test]
async fn a_record_under_another_major_version_is_refused_by_its_template()
-> Result<(), Box<dyn Error>> {
    let (harness, path) = standing_under("v2.0.0").await?;
    for path in [path.clone(), format!("{path}/_history/1")] {
        let (status, body) = get(&harness, &path).await?;
        named_as_refused(status, &body, "v2.0.0")?;
    }
    never_written(&harness, (&path, "v2.0.0")).await
}

#[tokio::test]
async fn a_record_of_a_newer_release_is_read_and_never_written() -> Result<(), Box<dyn Error>> {
    let (harness, path) = standing_under("v1.2.0").await?;
    let (status, body) = get(&harness, &path).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    never_written(&harness, (&path, "v1.2.0")).await
}

#[tokio::test]
async fn what_only_a_later_version_holds_is_named_by_its_place() -> Result<(), Box<dyn Error>> {
    let group = group_named("EHDSCondition")?;
    let harness = annex_x().await?;
    let composition = composition_of(&harness, &group).to_string();
    let mut later: Value = serde_json::from_str(&under(&composition, "v1.2.0"))?;
    let entry = super::node_of(&later, group.archetype).ok_or("the diagnosis")?;
    let mut added = entry.clone();
    let items = added
        .pointer_mut("/data/items")
        .and_then(Value::as_array_mut);
    items.ok_or("the items")?.push(serde_json::json!({
        "_type": "ELEMENT",
        "archetype_node_id": "at0999",
        "name": { "_type": "DV_TEXT", "value": "Synthetic addition" },
        "value": { "_type": "DV_TEXT", "value": "synthetic-value-of-a-later-version" }
    }));
    let text = later
        .to_string()
        .replace(&entry.to_string(), &added.to_string());
    later = serde_json::from_str(&text)?;
    mount_rows(&harness.cdr, &[entry_row(&later, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &later).await;
    mount_version_read(&harness.cdr, VERSION_ONE, &later).await;

    let (status, body) = get(&harness, &format!("Condition?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let found = &found.first().ok_or("one is found")?["resource"];
    let path = format!("Condition/{}", found["id"].as_str().ok_or("an id")?);
    let mut answers = vec![(String::from("search"), (*found).clone())];
    for path in [path.clone(), format!("{path}/_history/1")] {
        let (status, body) = get(&harness, &path).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        answers.push((path, body));
    }
    for (name, resource) in answers {
        let tag = &resource["meta"]["tag"][0];
        assert_eq!("SUBSETTED", tag["code"], "{name}: {resource}");
        let place = tag["extension"][0]["valueString"]
            .as_str()
            .ok_or("a place")?;
        assert!(place.ends_with("/items[at0999]"), "{name}: {place}");
        assert!(!resource.to_string().contains("synthetic-value"), "{name}");
    }
    Ok(())
}
