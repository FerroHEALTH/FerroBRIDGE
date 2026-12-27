// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Annex X project compiled against the templates of a stub CDR, once for
//! every harness of a process.

use std::error::Error;
use std::path::Path;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::programs;
use ferrobridge_server::facade::programs::Programs;
use ferrobridge_server::mappings::shipped::Library;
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
use ferrobridge_testkit::fixtures::FERROEHR_FIRST_PATIENT_PERSON_ADL2;
use ferrobridge_testkit::fixtures::FERROEHR_FIRST_PATIENT_PERSON_ID;
use ferrobridge_testkit::fixtures::FERROEHR_PATIENT_PERSON_ADL2;
use ferrobridge_testkit::fixtures::FERROEHR_PATIENT_PERSON_ID;
use ferrobridge_testkit::fixtures::FERROEHR_PROFESSIONAL_PERSON_ADL2;
use ferrobridge_testkit::fixtures::FERROEHR_PROFESSIONAL_PERSON_ID;
use ferrobridge_testkit::fixtures::ORGANISATION_OPT;
use ferrobridge_testkit::fixtures::ORGANISATION_TEMPLATE_ID;
use fhirconnect::model::load::MappingSet;
use openehr_adl::adl14::convert::ConvertConfig;
use openehr_adl::adl14::convert::parse_and_convert;
use openehr_adl::adl14::log::ConversionLog;
use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use tokio::sync::OnceCell;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::ANNEX_X;

/// Reads the source of an ADL 1.4 archetype into the form a template is built over.
pub(super) type Read = fn(&str) -> Result<Archetype, Box<dyn Error>>;

/// Reads an archetype as it is published, where an object that states no
/// occurrences is taken as optional.
pub(super) fn published(source: &str) -> Result<Archetype, Box<dyn Error>> {
    let read = parse_artefact(source, Dialect::Adl14);
    read.map_err(|errors| format!("{errors:?}").into())
}

/// Reads an archetype in the ADL 2 form the reference CDR stores, where an object
/// that states no occurrences is mandatory (ADL 1.4, cADL, Occurrences).
fn stored(source: &str) -> Result<Archetype, Box<dyn Error>> {
    let (config, mut log) = (ConvertConfig::default(), ConversionLog::default());
    Ok(parse_and_convert(source, &config, &mut log)?)
}

/// Returns the canonical JSON of the ADL 2 operational template `template`
/// built over `archetypes`, each read by `read`.
pub(super) fn operational<'a>(
    template: &str,
    archetypes: impl Iterator<Item = &'a (&'a str, &'a str)>,
    read: Read,
) -> Result<String, Box<dyn Error>> {
    let mut repository = ArchetypeRepository::default();
    for (file, source) in archetypes {
        let archetype = read(source).map_err(|error| format!("{file}: {error}"))?;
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
pub(super) async fn mount_template(cdr: &MockServer, id: &str, template: String) {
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
pub(super) async fn mount_list(cdr: &MockServer, held: &[&str]) {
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

/// The Annex X project compiled once for every harness of a process, since the
/// compile takes seconds and a case may start a harness per group.
pub(super) struct Compiled {
    /// The ADL 2 operational templates the stub CDR serves, each by its id.
    pub(super) templates: Vec<(&'static str, String)>,
    /// The compiled contexts, with those that read a party of an earlier definition.
    pub(super) programs: Programs,
}

/// Returns the Annex X project compiled against the templates a stub CDR
/// serves, compiling it on the first call of the process.
pub(super) async fn compiled() -> Result<&'static Compiled, Box<dyn Error>> {
    static COMPILED: OnceCell<Compiled> = OnceCell::const_new();
    COMPILED
        .get_or_try_init(|| async {
            let set = programs::read_set(Path::new(ANNEX_X))?;
            over(operational_templates(published)?, &set, None).await
        })
        .await
}

/// Returns the project compiled as the server compiles it, against the templates it
/// ships, for a case about what a template requires. The stub CDR serves the same
/// templates over the archetypes as the reference CDR stores them.
pub(super) async fn as_stored() -> Result<&'static Compiled, Box<dyn Error>> {
    static COMPILED: OnceCell<Compiled> = OnceCell::const_new();
    COMPILED
        .get_or_try_init(|| async {
            let set = programs::read_set(Path::new(ANNEX_X))?;
            let library = Library::of(std::slice::from_ref(&set))?;
            over(operational_templates(stored)?, &set, Some(&library)).await
        })
        .await
}

/// Builds the operational templates of the Annex X project over the archetypes as
/// `read` gives them, each with its id.
fn operational_templates(read: Read) -> Result<Vec<(&'static str, String)>, Box<dyn Error>> {
    Ok(vec![
        (
            FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE_ID,
            operational(
                FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE,
                CKM_MEDICATION_ARCHETYPES
                    .iter()
                    .chain(CKM_PATIENT_SUMMARY_ARCHETYPES.iter()),
                read,
            )?,
        ),
        (
            FERROBRIDGE_EHDS_RECORD_TEMPLATE_ID,
            operational(
                FERROBRIDGE_EHDS_RECORD_TEMPLATE,
                CKM_MEDICATION_ARCHETYPES
                    .iter()
                    .chain(CKM_EHDS_ARCHETYPES.iter()),
                read,
            )?,
        ),
        (
            FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE_ID,
            operational(
                FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE,
                CKM_MEDICATION_ARCHETYPES
                    .iter()
                    .chain(CKM_EHDS_ARCHETYPES.iter()),
                read,
            )?,
        ),
        (
            FERROEHR_PATIENT_PERSON_ID,
            party_template(FERROEHR_PATIENT_PERSON_ADL2)?,
        ),
        (
            FERROEHR_FIRST_PATIENT_PERSON_ID,
            party_template(FERROEHR_FIRST_PATIENT_PERSON_ADL2)?,
        ),
        (
            FERROEHR_PROFESSIONAL_PERSON_ID,
            party_template(FERROEHR_PROFESSIONAL_PERSON_ADL2)?,
        ),
        (
            FERROBRIDGE_RELATED_PERSON_ID,
            party_template(FERROBRIDGE_RELATED_PERSON_ADL2)?,
        ),
    ])
}

/// Compiles `set` against `templates`, fetched from a stub CDR, but for those `library`
/// ships.
async fn over(
    templates: Vec<(&'static str, String)>,
    set: &MappingSet,
    library: Option<&Library>,
) -> Result<Compiled, Box<dyn Error>> {
    let cdr = MockServer::start().await;
    mount_templates(&cdr, &templates).await;
    let sets = std::slice::from_ref(set);
    let indexes = programs::fetch_templates(sets, &client_of(&cdr)?, library).await?;
    let programs = programs::compile_sets(sets, &indexes)?;
    Ok(Compiled {
        templates,
        programs,
    })
}

/// Returns a client of the stub `cdr`, its Demographic API included.
pub(super) fn client_of(cdr: &MockServer) -> Result<CdrClient, Box<dyn Error>> {
    let base = format!("{}/", cdr.uri()).parse()?;
    Ok(CdrClient::new(
        &CdrConfig::new(base).with_demographic(true),
    )?)
}

/// Mounts every template of the Annex X project: `adl2`, and the ADL 1.4 ones
/// as they are vendored.
pub(super) async fn mount_templates(cdr: &MockServer, adl2: &[(&str, String)]) {
    for (id, template) in adl2 {
        mount_template(cdr, id, template.clone()).await;
    }
    for (id, opt) in [
        (
            "KDS_Laborbericht",
            ferrobridge_testkit::fixtures::KDS_LABORBERICHT_OPT,
        ),
        (
            "KDS_Laborauftrag",
            ferrobridge_testkit::fixtures::KDS_LABORAUFTRAG_OPT,
        ),
        (ORGANISATION_TEMPLATE_ID, ORGANISATION_OPT),
    ] {
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!("/definition/template/adl1.4/{id}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("Content-Type", "application/xml")
                    .set_body_string(opt),
            )
            .mount(cdr)
            .await;
    }
    mount_list(cdr, &[]).await;
}
