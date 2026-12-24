// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `[mappings] shipped`: the mapping sets of the server itself, each with the
//! templates it maps over, which the start puts into the CDR on the published
//! routes (openEHR ITS-REST 1.1.0 `definition-codegen.openapi.yaml`,
//! `definition_template_adl1.4_upload` and `definition_template_adl2_upload`).

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::cdr::template::TemplateForm;
use ferrobridge_server::check;
use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;
use ferrobridge_server::facade::programs;
use ferrobridge_server::facade::search;
use ferrobridge_server::mappings;
use ferrobridge_server::mappings::Selection;
use ferrobridge_server::mappings::compile::TemplateEntry;
use ferrobridge_server::mappings::compile::TemplateOrigin;
use ferrobridge_server::mappings::compile::directory_templates;
use ferrobridge_server::mappings::shipped;
use ferrobridge_server::mappings::shipped::Library;
use ferrobridge_server::mappings::shipped::Shipped;
use ferrobridge_server::mappings::shipped::holds::Fault;
use ferrobridge_server::mappings::shipped::provision::Keeper;
use ferrobridge_server::mappings::tree::Tree;
use ferrobridge_testkit::containers;
use http::StatusCode;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::meta::summarize;
use openehr_adl::parse::Dialect;
use openehr_adl::validate::catalogue::Severity;
use openehr_adl::validate::validate_source_integrity;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

/// The mapping set of a site, over a template of its own.
const SITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/fixtures");

/// The template the `mpd` set maps over.
const MEDICATION: &str = "openEHR-EHR-COMPOSITION.ferrobridge_medication.v1.0.0";

/// The template of the `laboratory` set, an OPT 1.4.
const LABORATORY: &str = "ferrobridge_laborbericht.v1.0.0";

/// Returns the shipped sets called `names`.
fn named(names: &[&str]) -> Result<Vec<Shipped>, Box<dyn Error>> {
    names
        .iter()
        .map(|name| Shipped::named(name).ok_or_else(|| format!("{name} is shipped").into()))
        .collect()
}

/// Returns the templates the shipped sets called `names` map over.
fn library(names: &[&str]) -> Result<Library, Box<dyn Error>> {
    Ok(Library::of(&shipped::load(&named(names)?)?)?)
}

/// Returns a client of the CDR at `base`.
fn client(base: &str) -> Result<CdrClient, Box<dyn Error>> {
    Ok(CdrClient::new(&CdrConfig::new(base.parse()?))?)
}

/// Settles `library` in the CDR `cdr` once and returns the keeper.
async fn settled(
    library: Library,
    cdr: &MockServer,
    store: bool,
) -> Result<Keeper, Box<dyn Error>> {
    let keeper = Keeper::new(library, client(&format!("{}/", cdr.uri()))?, store);
    keeper.settle().await?;
    Ok(keeper)
}

/// Returns the directory of the shipped template sources.
fn template_sources() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/eehrxf/templates")
}

/// Returns where the Web Template nodes `before` and `after` differ in a path,
/// a name, a code, a term or a constraint, below the flat path `at`.
///
/// The conversion of an archetype into ADL 2 gives a value node an identifier
/// that ADL 1.4 leaves out, so a `nodeId` that `before` lacks is no difference.
#[expect(
    clippy::disallowed_types,
    reason = "a Web Template is compared as the JSON it is served as"
)]
fn differences(
    at: &str,
    before: &serde_json::Value,
    after: &serde_json::Value,
    found: &mut Vec<String>,
) {
    use serde_json::Value;
    match (before, after) {
        (Value::Object(old), Value::Object(new)) => {
            let at = old
                .get("id")
                .and_then(Value::as_str)
                .map_or_else(|| at.to_owned(), |id| format!("{at}/{id}"));
            let keys: std::collections::BTreeSet<&String> = old.keys().chain(new.keys()).collect();
            for key in keys {
                match (old.get(key), new.get(key)) {
                    (None, Some(_)) if key == "nodeId" => {}
                    (Some(old), Some(new)) => differences(&format!("{at}.{key}"), old, new, found),
                    (old, new) => found.push(format!("{at}.{key}: {old:?} is now {new:?}")),
                }
            }
        }
        (Value::Array(old), Value::Array(new)) if old.len() == new.len() => {
            for (old, new) in old.iter().zip(new) {
                differences(at, old, new, found);
            }
        }
        _ if before == after => {}
        _ => found.push(format!("{at}: {before} is now {after}")),
    }
}

/// Returns what the `adl2` route serves for the operational template `text`.
fn served(text: &str) -> Result<String, Box<dyn Error>> {
    let artefact = parse_artefact(text, Dialect::Adl2).map_err(|errors| format!("{errors:?}"))?;
    let Archetype::AuthoredArchetype(authored) = artefact else {
        return Err("the upload is an overlay".into());
    };
    let AuthoredArchetype::OperationalTemplate(template) = *authored else {
        return Err("the upload is no operational template".into());
    };
    Ok(openehr_its::json::to_canonical_json(&*template))
}

/// Mounts `status` on the template `id` of both read routes of `cdr`, `times`
/// times.
async fn mount_missing(cdr: &MockServer, id: &str, times: u64) {
    for route in ["adl1.4", "adl2"] {
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!("/definition/template/{route}/{id}")))
            .respond_with(ResponseTemplate::new(404))
            .up_to_n_times(times)
            .mount(cdr)
            .await;
    }
}

/// Mounts the operational template `text` on the read routes of `cdr`.
async fn mount_adl2(cdr: &MockServer, id: &str, text: &str) -> Result<(), Box<dyn Error>> {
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
                .set_body_string(served(text)?),
        )
        .mount(cdr)
        .await;
    Ok(())
}

#[test]
fn every_template_of_the_shipped_sets_is_an_upload_the_cdr_takes() -> Result<(), Box<dyn Error>> {
    let names: Vec<&str> = Shipped::all().map(Shipped::name).collect();
    let library = library(&names)?;
    let built = directory_templates(&template_sources())?;
    let mut compared = 0_usize;
    let mut refused: Vec<String> = Vec::new();
    for template in library.iter() {
        let TemplateForm::Adl2(text) = template.form() else {
            continue;
        };
        compared += 1;
        let id = template.id();
        match validate_source_integrity(text, Dialect::Adl2, None) {
            Ok(issues) => refused.extend(
                issues
                    .iter()
                    .filter(|issue| issue.severity == Severity::Error)
                    .map(|issue| format!("{id}: {} {:?}", issue.message, issue.path)),
            ),
            Err(errors) => refused.push(format!("{id}: {errors:?}")),
        }
        // openEHR AM Release-2.4.0 OPT2: what the CDR serves for the text has the paths, names,
        // codes and terms of the template over the archetypes as CKM publishes them, ADL 1.4.
        let source = built
            .indexes
            .get(id)
            .ok_or_else(|| format!("{id} is in the template directory"))?;
        let mut found = Vec::new();
        differences(
            id,
            &serde_json::to_value(&source.web_template().tree)?,
            &serde_json::to_value(&template.index().web_template().tree)?,
            &mut found,
        );
        refused.extend(found.into_iter().take(20));
    }
    assert!(refused.is_empty(), "{refused:#?}");
    assert_eq!(
        10, compared,
        "seven templates and three definitions are ADL 2"
    );
    Ok(())
}

#[test]
fn an_upload_names_the_parent_its_source_names_and_none_when_it_names_none()
-> Result<(), Box<dyn Error>> {
    let names: Vec<&str> = Shipped::all().map(Shipped::name).collect();
    let library = library(&names)?;
    let mut sources = BTreeMap::new();
    let files = ferrobridge_server::walk::files(&template_sources(), |path| {
        ferrobridge_server::walk::has_extension(path, &["adls", "adlt"])
    })?;
    for file in files {
        let source = summarize(
            &parse_artefact(&std::fs::read_to_string(&file)?, Dialect::Adl2)
                .map_err(|errors| format!("{errors:?}"))?,
        );
        sources.insert(source.archetype_id, source.parent_archetype_id);
    }
    let (mut with, mut without) = (0_usize, 0_usize);
    for template in library.iter() {
        let TemplateForm::Adl2(text) = template.form() else {
            continue;
        };
        let sent = summarize(
            &parse_artefact(text, Dialect::Adl2).map_err(|errors| format!("{errors:?}"))?,
        );
        let written = sources.get(template.id()).ok_or("the source is shipped")?;
        assert_eq!(*written, sent.parent_archetype_id, "{}", template.id());
        match written {
            Some(_) => with += 1,
            None => without += 1,
        }
    }
    assert!(
        with > 0 && without > 0,
        "{with} with a parent, {without} without"
    );
    Ok(())
}

#[tokio::test]
async fn the_shipped_sets_compile_together_beside_the_files_of_the_site()
-> Result<(), Box<dyn Error>> {
    let sets: Vec<Shipped> = Shipped::all().collect();
    let templates = tempfile::tempdir()?;
    std::fs::write(
        templates.path().join("diagnose.opt"),
        ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
    )?;
    let own = Tree::read(ferrobridge_server::walk::mapping_files(Path::new(SITE))?)?;
    let programs = mappings::load_selection(Selection {
        own: Some((Path::new(SITE), &own)),
        shipped: &sets,
        templates: Some(templates.path()),
        cdr: None,
    })
    .await?;
    let contexts: Vec<&str> = programs
        .programs()
        .iter()
        .map(|program| program.context().as_str())
        .collect();
    for context in [
        "ferrobridge_ehds_condition.context",
        "ferrobridge_eu_eps.context",
        "ferrobridge_eu_hdr.context",
        "ferrobridge_eu_laboratory.context",
    ] {
        assert!(contexts.contains(&context), "{context}: {contexts:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_set_named_twice_over_is_a_context_name_the_check_reports() -> Result<(), Box<dyn Error>>
{
    let set = named(&["mpd"])?;
    let copy = tempfile::tempdir()?;
    for (path, bytes) in set.first().ok_or("the set is shipped")?.mappings().iter() {
        std::fs::write(
            copy.path().join(path.file_name().ok_or("a file name")?),
            bytes,
        )?;
    }
    let cdr = MockServer::start().await;
    mount_missing(&cdr, MEDICATION, 100).await;
    let client = client(&format!("{}/", cdr.uri()))?;
    let report = check::check(check::Inputs {
        fhirconnect: Some(copy.path()),
        shipped: &set,
        templates: Some(check::Templates::Cdr(&client)),
        omocl: None,
    })
    .await?;
    let codes: Vec<&str> = report
        .diagnostics()
        .iter()
        .filter(|diagnostic| {
            diagnostic.severity() == openehr_mapping_core::diagnostic::Severity::Error
        })
        .map(|diagnostic| diagnostic.code().as_str())
        .collect();
    assert_eq!(
        vec!["fb-context-name", "fb-context-name"],
        codes,
        "one per context of the copy"
    );
    Ok(())
}

#[tokio::test]
async fn a_check_before_the_first_start_compiles_against_the_shipped_template()
-> Result<(), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    mount_missing(&cdr, MEDICATION, 100).await;
    let client = client(&format!("{}/", cdr.uri()))?;
    let set = named(&["mpd"])?;
    let report = check::check(check::Inputs {
        fhirconnect: None,
        shipped: &set,
        templates: Some(check::Templates::Cdr(&client)),
        omocl: None,
    })
    .await?;
    assert!(report.is_clean(), "{report}");
    let templates = report.templates();
    assert_eq!(1, templates.len());
    assert_eq!(
        Some(&TemplateOrigin::Shipped),
        templates.first().map(TemplateEntry::origin)
    );
    Ok(())
}

#[tokio::test]
async fn a_template_the_cdr_lacks_is_stored_on_the_adl2_route() -> Result<(), Box<dyn Error>> {
    let library = library(&["mpd"])?;
    let template = library.get(MEDICATION).ok_or("the template is shipped")?;
    let TemplateForm::Adl2(text) = template.form() else {
        return Err("the template is an ADL 2 one".into());
    };
    let cdr = MockServer::start().await;
    mount_missing(&cdr, MEDICATION, 1).await;
    mount_adl2(&cdr, MEDICATION, text).await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/definition/template/adl2"))
        .and(matchers::header("Content-Type", "text/plain"))
        .and(matchers::body_string(text))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&cdr)
        .await;
    settled(library, &cdr, true).await?;
    cdr.verify().await;
    Ok(())
}

#[tokio::test]
async fn an_opt_the_cdr_lacks_is_stored_on_the_adl14_route() -> Result<(), Box<dyn Error>> {
    let library = library(&["laboratory"])?;
    let template = library.get(LABORATORY).ok_or("the template is shipped")?;
    let TemplateForm::Opt14(xml) = template.form() else {
        return Err("the template is an OPT 1.4".into());
    };
    let cdr = MockServer::start().await;
    mount_missing(&cdr, LABORATORY, 1).await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/definition/template/adl1.4/{LABORATORY}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/xml")
                .set_body_string(xml),
        )
        .mount(&cdr)
        .await;
    // 409: another replica stored it between the read and the upload.
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/definition/template/adl1.4"))
        .and(matchers::header("Content-Type", "application/xml"))
        .respond_with(ResponseTemplate::new(409))
        .expect(1)
        .mount(&cdr)
        .await;
    settled(library, &cdr, true).await?;
    cdr.verify().await;
    Ok(())
}

#[tokio::test]
async fn another_template_under_the_same_id_is_never_replaced() -> Result<(), Box<dyn Error>> {
    let library = library(&["laboratory"])?;
    let cdr = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/definition/template/adl1.4/{LABORATORY}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/xml")
                .set_body_string(ferrobridge_testkit::fixtures::DIAGNOSE_OPT),
        )
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("POST"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&cdr)
        .await;
    let keeper = settled(library, &cdr, true).await?;
    let held = keeper
        .holds()
        .of(LABORATORY)
        .ok_or("the template is held")?;
    assert_eq!(Fault::Differs, held.fault);
    assert!(held.detail.contains(LABORATORY), "{}", held.detail);
    cdr.verify().await;
    Ok(())
}

#[tokio::test]
async fn a_missing_template_is_named_and_not_stored_unless_the_operator_allows_it()
-> Result<(), Box<dyn Error>> {
    let library = library(&["laboratory"])?;
    let cdr = MockServer::start().await;
    mount_missing(&cdr, LABORATORY, 100).await;
    Mock::given(matchers::method("POST"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&cdr)
        .await;
    let keeper = settled(library, &cdr, false).await?;
    let held = keeper
        .holds()
        .of(LABORATORY)
        .ok_or("the template is held")?;
    assert_eq!(Fault::Missing, held.fault);
    let rendered = held.detail;
    assert!(
        rendered.contains("mapping templates") && rendered.contains("store_templates"),
        "the refusal says what to do: {rendered}"
    );
    cdr.verify().await;
    Ok(())
}

#[test]
fn the_templates_are_written_as_the_files_the_two_routes_take() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let directory = root.path().join("templates");
    let written = library(&["laboratory", "mpd"])?.write_to(&directory)?;
    assert_eq!(
        vec![
            directory.join(format!("{LABORATORY}.opt")),
            directory.join(format!("{MEDICATION}.opt2")),
        ],
        written
    );
    assert!(
        served(&std::fs::read_to_string(
            directory.join(format!("{MEDICATION}.opt2"))
        )?)
        .is_ok()
    );
    Ok(())
}

#[tokio::test]
async fn a_cdr_that_refuses_a_template_is_named_with_its_answer() -> Result<(), Box<dyn Error>> {
    let library = library(&["laboratory"])?;
    let cdr = MockServer::start().await;
    mount_missing(&cdr, LABORATORY, 1).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/definition/template/adl1.4"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&cdr)
        .await;
    let keeper = settled(library, &cdr, true).await?;
    let held = keeper
        .holds()
        .of(LABORATORY)
        .ok_or("the template is held")?;
    assert_eq!(Fault::Refused, held.fault);
    assert!(held.detail.contains("400"), "{}", held.detail);
    Ok(())
}

#[tokio::test]
async fn a_held_template_holds_back_its_own_programs_until_the_cdr_serves_it()
-> Result<(), Box<dyn Error>> {
    let sets = shipped::load(&named(&["mpd", "test-report"])?)?;
    let library = Library::of(&sets)?;
    let template = library.get(MEDICATION).ok_or("the template is shipped")?;
    let TemplateForm::Adl2(medication) = template.form() else {
        return Err("the template is an ADL 2 one".into());
    };
    let medication = medication.to_owned();
    let report = library
        .iter()
        .find(|template| template.id() != MEDICATION)
        .ok_or("the report template is shipped")?;
    let TemplateForm::Adl2(text) = report.form() else {
        return Err("the template is an ADL 2 one".into());
    };
    let report_id = report.id().to_owned();
    let cdr = MockServer::start().await;
    mount_missing(&cdr, MEDICATION, 1).await;
    mount_adl2(&cdr, &report_id, text).await?;
    let keeper = Keeper::new(library, client(&format!("{}/", cdr.uri()))?, false);
    let templates = programs::fetch_templates(
        &sets,
        &client(&format!("{}/", cdr.uri()))?,
        Some(keeper.library()),
    )
    .await?;
    let compiled = programs::compile_sets(&sets, &templates)?
        .with_holds(std::sync::Arc::clone(keeper.holds()));

    keeper.settle().await?;
    let refused = compiled
        .template_ready(MEDICATION)
        .err()
        .ok_or("the medication programs wait")?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, refused.status());
    let waiting: Vec<&str> = compiled
        .loaded()
        .iter()
        .filter(|loaded| compiled.ready(loaded).is_err())
        .map(|loaded| loaded.program().template().id().as_str())
        .collect();
    assert_eq!(vec![MEDICATION, MEDICATION], waiting, "the reports run");

    // Somebody loads the template into the CDR: the programs run, with no restart.
    mount_adl2(&cdr, MEDICATION, &medication).await?;
    keeper.settle().await?;
    assert!(compiled.template_ready(MEDICATION).is_ok());
    assert!(keeper.holds().all().is_empty());
    Ok(())
}

#[tokio::test]
async fn a_cdr_that_is_down_holds_nothing_and_is_asked_again() -> Result<(), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&cdr)
        .await;
    let config = CdrConfig::new(format!("{}/", cdr.uri()).parse()?);
    let keeper = Keeper::new(library(&["laboratory"])?, CdrClient::new(&config)?, true);
    let error = keeper
        .settle()
        .await
        .err()
        .ok_or("a CDR that is down says nothing about its templates")?;
    assert!(
        ferrobridge_server::boot::not_ready(&anyhow::Error::new(error)),
        "the start is tried again"
    );
    assert!(keeper.holds().all().is_empty());
    Ok(())
}

#[test]
fn a_set_the_server_does_not_ship_and_a_set_named_twice_refuse_the_configuration()
-> Result<(), Box<dyn Error>> {
    for shipped in ["[\"annex-y\"]", "[\"mpd\", \"mpd\"]"] {
        let text = format!("[auth]\nenabled = false\n\n[mappings]\nshipped = {shipped}\n");
        let error = Config::from_sources(Some(&text), &BTreeMap::new())?
            .resolve(Process::Server)
            .err()
            .ok_or("the configuration is refused")?;
        let rendered = error.to_string();
        assert!(
            rendered.contains("mappings.shipped") && rendered.contains("annex-x, eps, euvac"),
            "{rendered}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_real_cdr_takes_every_shipped_template_and_the_facade_runs_the_annex_x_set()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let client = client(cdr.base_url())?;
    let names: Vec<&str> = Shipped::all().map(Shipped::name).collect();
    let library = library(&names)?;
    let keeper = Keeper::new(library, client.clone(), true);
    // The second pass finds each template in the CDR and stores none.
    for pass in ["first", "second"] {
        keeper.settle().await?;
        assert!(
            keeper.holds().all().is_empty(),
            "{pass}: {:?}",
            keeper.holds().all()
        );
    }

    let annex_x = named(&["annex-x"])?;
    let sets = programs::read_sets(&annex_x, None)?;
    let templates = programs::fetch_templates(&sets, &client, Some(keeper.library())).await?;
    let compiled = programs::compile_sets(&sets, &templates)?;
    let searches = search::load_sets(&annex_x, None, &compiled)?;
    for resource_type in [
        "AllergyIntolerance",
        "Condition",
        "MedicationStatement",
        "Observation",
    ] {
        assert!(compiled.supports(resource_type), "{resource_type}");
        assert!(
            !searches.of_type(resource_type).is_empty(),
            "{resource_type} is searched"
        );
    }
    Ok(())
}
