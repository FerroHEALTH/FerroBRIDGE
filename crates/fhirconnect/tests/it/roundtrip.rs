// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The KDS diagnosis round trip: the published KDS diagnosis chain of the
//! FHIRconnect mapping library under a FerroBRIDGE project context, compiled
//! against the published `KDS_Diagnose` operational template.
//!
//! The published files load verbatim from the vendored library. Where one
//! does not load or compile strictly, its refusal is asserted here by file
//! and line and the project directory carries a stand-in that says what it
//! departs from; the library defects are recorded on #101 and #173. The two
//! lens laws run over the synthetic diagnosis chain of the testkit and over
//! the KDS chain.

use core::error::Error;
use std::path::Path;
use std::sync::Arc;

use ferrobridge_testkit::conformance::Case;
use ferrobridge_testkit::conformance::Corpus;
use ferrobridge_testkit::conformance::record;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::model::load::MappingSet;
use fhirconnect::model::load::load_set;
use fhirconnect::model::semantic::StaticMappingCodes;
use fhirconnect::resolve::compile::compile;
use fhirconnect::resolve::program::Program;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::NodeValue;
use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::paths::AqlPath;
use openehr_mapping_core::template::TemplateSource;

use crate::laws;
use crate::support::FIXTURES;
use crate::support::compiled;
use crate::support::render;
use crate::support::rows;
use crate::support::template;

/// The vendored mapping library, relative to this crate's manifest.
const CORPUS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/specs/fhirconnect-mapping-lib"
);

/// The published files the project context loads, as the library ships them.
const PUBLISHED: &[&str] = &[
    "model/evaluation/org.openehr/problem_diagnosis.v1.yml",
    "model/cluster/org.openehr/anatomical_location.v1.yml",
    "model/cluster/org.openehr/problem_qualifier.v2.yml",
    "model/cluster/org.highmed/multiple_coding_icd10gm.v1.yml",
    "model/cluster/org.openehr/case_identification.v0.yml",
    "model/composition/org.openehr/report.v1.Condition.yml",
    "projects/org.highmed/KDS/diagnose/KDS_problem_qualifier.yml",
    "projects/org.highmed/KDS/diagnose/KDS_anatomical_location.yml",
    "projects/org.highmed/KDS/diagnose/KDS_lebensphase.yml",
];

/// The project directory this crate authored for the round trip.
const PROJECT_DIR: &str = "projects/ferrobridge/kds_diagnose";

/// The files of the project directory, the context first.
const PROJECT: &[&str] = &[
    "ferrobridge_kds_diagnose.context.yml",
    "ferrobridge_kds_problem_diagnose.yml",
    "ferrobridge_kds_problem_qualifier.yml",
    "ferrobridge_lebensphase.v0.yml",
    "ferrobridge_kds_composition.Condition.yml",
];

/// The context this crate authored over the chain.
const CONTEXT: &str = "ferrobridge_kds_diagnose.context";

/// The published diagnosis extension of the chain.
const KDS_PROBLEM_DIAGNOSE: &str = "projects/org.highmed/KDS/diagnose/KDS_problem_diagnose.yml";

/// Returns the absolute path of a file of the vendored library.
fn published(file: &str) -> String {
    format!("{CORPUS}/{file}")
}

/// Returns the absolute path of a file of the project directory.
fn project(file: &str) -> String {
    format!("{FIXTURES}/{PROJECT_DIR}/{file}")
}

/// Builds the index over the published `KDS_Diagnose` template.
pub(crate) fn kds_template() -> Result<WebTemplateIndex, Box<dyn Error>> {
    let opt = openehr_its::opt14::from_xml(ferrobridge_testkit::fixtures::KDS_DIAGNOSE_OPT)?;
    Ok(WebTemplateIndex::build(&TemplateSource::Opt14(Box::new(
        opt,
    )))?)
}

/// Loads the published files and the project directory into one set.
fn kds_set() -> Result<MappingSet, Box<dyn Error>> {
    let files: Vec<String> = PUBLISHED
        .iter()
        .map(|file| published(file))
        .chain(PROJECT.iter().map(|file| project(file)))
        .collect();
    load_set(files, &StaticMappingCodes::default())
        .map_err(|diagnostics| render(&diagnostics).into())
}

/// Compiles the project context against the published template.
pub(crate) fn kds_program() -> Result<(Arc<Program>, WebTemplateIndex), Box<dyn Error>> {
    let index = kds_template()?;
    let set = kds_set()?;
    let program = compile(
        &set,
        &MappingName::new(CONTEXT)?,
        &index,
        &SCHEMAS,
        &StaticMappingCodes::default(),
    )
    .map_err(|diagnostics| render(&diagnostics))?;
    Ok((program, index))
}

/// Compiles the project context with the text of the project file `file`
/// passed through `patch`, for a test that reproduces a defect the committed
/// file no longer carries; the patched copy lives in the returned directory.
pub(crate) fn kds_program_patched(
    file: &str,
    patch: impl FnOnce(String) -> String,
) -> Result<(Arc<Program>, WebTemplateIndex, tempfile::TempDir), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let patched = directory.path().join(file);
    std::fs::write(&patched, patch(std::fs::read_to_string(project(file))?))?;
    let files: Vec<String> = PUBLISHED
        .iter()
        .map(|published_file| published(published_file))
        .chain(PROJECT.iter().map(|project_file| {
            if *project_file == file {
                patched.to_string_lossy().into_owned()
            } else {
                project(project_file)
            }
        }))
        .collect();
    let set = load_set(files, &StaticMappingCodes::default())
        .map_err(|diagnostics| render(&diagnostics))?;
    let index = kds_template()?;
    let program = compile(
        &set,
        &MappingName::new(CONTEXT)?,
        &index,
        &SCHEMAS,
        &StaticMappingCodes::default(),
    )
    .map_err(|diagnostics| render(&diagnostics))?;
    Ok((program, index, directory))
}

/// Compiles the project context and returns it with the published files it
/// loads, relative to the vendored library.
pub(crate) fn kds_chain() -> Result<crate::support::Chain, Box<dyn Error>> {
    let (program, _) = kds_program()?;
    Ok((PUBLISHED, program))
}

/// Returns the refusals a load of `files` raises, as `file:line code` rows.
fn refusals(files: &[String]) -> Result<Vec<String>, Box<dyn Error>> {
    match load_set(files, &StaticMappingCodes::default()) {
        Ok(_) => Err("the files are expected not to load".into()),
        Err(diagnostics) => Ok(rows(&diagnostics)),
    }
}

#[test]
fn the_kds_project_context_compiles_against_the_published_template() -> Result<(), Box<dyn Error>> {
    let (program, _) = kds_program()?;
    assert_eq!(program.template().id().as_str(), "KDS_Diagnose");
    assert_eq!(program.resource().as_str(), "Condition");
    insta::assert_snapshot!("kds_program", program.to_string());
    Ok(())
}

#[test]
fn the_published_files_the_context_reaches_load_strictly() -> Result<(), Box<dyn Error>> {
    // The one project file the set needs to load them is the lebensphase
    // model stand-in, which KDS_lebensphase extends.
    let files: Vec<String> = PUBLISHED
        .iter()
        .map(|file| published(file))
        .chain([project("ferrobridge_lebensphase.v0.yml")])
        .collect();
    let set = load_set(files, &StaticMappingCodes::default()).map_err(|d| render(&d))?;
    for name in [
        "EVALUATION.problem_diagnosis.v1",
        "CLUSTER.anatomical_location.v1",
        "CLUSTER.problem_qualifier.v2",
        "CLUSTER.multiple_coding_icd10gm.v1",
        "CLUSTER.case_identification.v0",
        "COMPOSITION.report.v1.Condition",
        "KDS_problem_qualifier",
        "KDS_anatomical_location",
        "KDS_lebensphase",
    ] {
        assert!(
            set.model(&MappingName::new(name)?).is_some(),
            "{name} loaded"
        );
    }
    Ok(())
}

/// `KDS_problem_diagnose.yml` line 100 separates its `#TODO` comment from the
/// token with white space, as YAML 1.2.2 §6.6 requires of a comment, so the
/// file loads beside the published files it names. Recorded on #101.
#[test]
fn the_published_kds_problem_diagnose_loads_beside_the_files_it_names() -> Result<(), Box<dyn Error>>
{
    let files: Vec<String> = PUBLISHED
        .iter()
        .map(|file| published(file))
        .chain([
            project("ferrobridge_lebensphase.v0.yml"),
            published(KDS_PROBLEM_DIAGNOSE),
        ])
        .collect();
    let set = load_set(files, &StaticMappingCodes::default()).map_err(|d| render(&d))?;
    assert!(
        set.model(&MappingName::new("KDS_problem_diagnose")?)
            .is_some(),
        "KDS_problem_diagnose loaded"
    );
    Ok(())
}

/// `lebensphase.v0.yml` line 15 writes `mappings:` with no value, and the
/// published model schema types `mappings` as an array. Recorded on #101.
#[test]
fn the_published_lebensphase_model_is_refused_for_its_null_mappings() -> Result<(), Box<dyn Error>>
{
    let found = refusals(&[published("model/cluster/org.highmed/lebensphase.v0.yml")])?;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found
            .first()
            .is_some_and(|row| row.starts_with("lebensphase.v0.yml:")
                && row.ends_with(" fc-schema-violation")),
        "{found:?}"
    );
    Ok(())
}

/// `KDS_composition.yml` line 9 extends `COMPOSITION.report_result.v1.Condition`;
/// the library ships `COMPOSITION.report.v1.Condition`. Recorded on #101.
#[test]
fn the_published_kds_composition_extends_a_name_no_model_carries() -> Result<(), Box<dyn Error>> {
    let files = [
        published("model/composition/org.openehr/report.v1.Condition.yml"),
        published("model/cluster/org.openehr/case_identification.v0.yml"),
        published("projects/org.highmed/KDS/diagnose/KDS_composition.yml"),
    ];
    let Err(diagnostics) = load_set(&files, &StaticMappingCodes::default()) else {
        return Err("the published composition extension is expected not to load".into());
    };
    assert_eq!(
        rows(&diagnostics),
        vec!["KDS_composition.yml:9 error fc-unknown-mapping-reference"]
    );
    assert!(
        diagnostics.iter().any(|diagnostic| diagnostic
            .message()
            .contains("`COMPOSITION.report_result.v1.Condition`")),
        "{}",
        render(&diagnostics)
    );
    Ok(())
}

/// Compiling the chain as the library publishes it refuses exactly the rows
/// below. The published context itself cannot be used,
/// because its composition extension does not load, so the project context
/// lists the four published extensions and this crate's composition
/// extension in its place.
///
/// - `KDS_problem_diagnose.yml:32`: `extension` on a nested method (#101).
/// - `KDS_problem_diagnose.yml:241`: the reference slots the start model into
///   itself.
/// - `KDS_anatomical_location.yml:15`: `value` read on `CodeableConcept` under
///   the published `bodySite` slot (#173).
/// - `anatomical_location.v1.yml:33`: `Condition.coding` (#173).
/// - `multiple_coding_icd10gm.v1.yml:30, 56, 95`: `value` read on a `Coding`
///   (#101).
/// - `problem_diagnosis.v1.yml:71, 73`: `other_participations` names
///   `function` and `performer` below the EVALUATION, which the engine cannot
///   carry as one value.
/// - `problem_diagnosis.v1.yml:103` (a warning): `data[at0001]/items[at0012]`,
///   which `KDS_Diagnose` excludes.
/// - `report.v1.Condition.yml:92, 94, 96`: `null_flavour` below the
///   `DV_DATE_TIME` of `context/start_time`, in the second of two methods
///   named `contextStartTimeEmpty`, which no overwrite can reach (#101).
/// - `report.v1.Condition.yml:74` and `KDS_problem_diagnose.yml:100`: a
///   method name a sibling already carries (#101).
#[test]
fn the_kds_chain_as_published_is_refused_exactly() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let context = std::fs::read_to_string(project("ferrobridge_kds_diagnose.context.yml"))?
        .replace(
            "    - \"ferrobridge_kds_problem_diagnose\"\n",
            "    - \"KDS_problem_diagnose\"\n",
        )
        .replace(
            "    - \"ferrobridge_kds_problem_qualifier\"\n",
            "    - \"KDS_problem_qualifier\"\n",
        )
        .replace(
            "    - \"KDS_lebensphase\"\n",
            "    - \"KDS_lebensphase\"\n    - \"KDS_anatomical_location\"\n",
        );
    let context_file = directory.path().join("published.context.yml");
    std::fs::write(&context_file, context)?;
    let files: Vec<String> = PUBLISHED
        .iter()
        .map(|file| published(file))
        .chain([
            project("ferrobridge_lebensphase.v0.yml"),
            project("ferrobridge_kds_composition.Condition.yml"),
            published(KDS_PROBLEM_DIAGNOSE),
            context_file.to_string_lossy().into_owned(),
        ])
        .collect();
    let set = load_set(files, &StaticMappingCodes::default()).map_err(|d| render(&d))?;
    let diagnostics = compile(
        &set,
        &MappingName::new(CONTEXT)?,
        &kds_template()?,
        &SCHEMAS,
        &StaticMappingCodes::default(),
    )
    .err()
    .ok_or("the chain as published compiles")?;
    json_snapshot!("kds_chain_as_published", rows(&diagnostics));
    Ok(())
}

/// Returns the synthetic Condition of the testkit with a date of onset.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn synthetic_condition() -> Result<serde_json::Value, Box<dyn Error>> {
    let mut resource: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION)?;
    if let Some(object) = resource.as_object_mut() {
        object.insert(
            String::from("onsetDateTime"),
            serde_json::Value::String(String::from("2026-09-12T09:00:00+02:00")),
        );
    }
    Ok(resource)
}

/// Builds a composition of the synthetic diagnosis template, the problem
/// name and its date of onset.
fn synthetic_composition(index: &WebTemplateIndex) -> Result<CanonicalComposition, Box<dyn Error>> {
    let root = "/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]";
    let values = vec![
        NodeValue::new(
            index.node(&AqlPath::new("/composer"))?,
            "FerroBRIDGE".into(),
        )
        .with_datum("name"),
        NodeValue::new(index.node(&AqlPath::new("/language"))?, "de".into()).with_datum("code"),
        NodeValue::new(index.node(&AqlPath::new("/territory"))?, "DE".into()).with_datum("code"),
        NodeValue::new(
            index.node(&AqlPath::new(format!("{root}/items[at0002]/value")))?,
            "a synthetic problem name".into(),
        )
        .with_datum("value"),
        NodeValue::new(
            index.node(&AqlPath::new(format!("{root}/items[at0077]/value")))?,
            "2026-09-12T09:00:00+02:00".into(),
        ),
    ];
    Ok(index.build_composition(&values, laws::NOW)?)
}

#[test]
fn putget_holds_on_the_synthetic_diagnosis_chain() -> Result<(), Box<dyn Error>> {
    let program = compiled("ferrobridge_diagnose_minimal")?;
    let declared = laws::putget(
        &program,
        &template()?,
        &synthetic_condition()?,
        &laws::untouched,
    )?;
    json_snapshot!("synthetic_putget", declared);
    Ok(())
}

#[test]
fn getput_holds_on_the_synthetic_diagnosis_chain() -> Result<(), Box<dyn Error>> {
    let program = compiled("ferrobridge_diagnose_minimal")?;
    let index = template()?;
    let declared = laws::getput(
        &program,
        &index,
        &synthetic_composition(&index)?,
        &laws::untouched,
    )?;
    json_snapshot!("synthetic_getput", declared);
    Ok(())
}

#[test]
fn a_coding_flipped_between_the_putget_legs_breaks_the_law() -> Result<(), Box<dyn Error>> {
    let program = compiled("ferrobridge_diagnose_minimal")?;
    let index = template()?;
    let resource = synthetic_condition()?;
    let clean = laws::putget(&program, &index, &resource, &laws::untouched)?;
    let flipped = laws::putget(&program, &index, &resource, &|composition| {
        ferrobridge_testkit::laws::replace_first(composition, "SYN-001", "SYN-FLIPPED")
    })?;
    assert_ne!(clean, flipped, "a changed coding went unnoticed");
    assert_eq!(
        flipped["changed"],
        serde_json::json!(["code.coding[0].code: \"SYN-001\" became \"SYN-FLIPPED\""]),
        "the flipped coding is named: {flipped}"
    );
    Ok(())
}

#[test]
fn a_value_flipped_between_the_getput_legs_breaks_the_law() -> Result<(), Box<dyn Error>> {
    let program = compiled("ferrobridge_diagnose_minimal")?;
    let index = template()?;
    let composition = synthetic_composition(&index)?;
    let clean = laws::getput(&program, &index, &composition, &laws::untouched)?;
    let flipped = laws::getput(&program, &index, &composition, &|resource| {
        ferrobridge_testkit::laws::replace_first(
            resource,
            "a synthetic problem name",
            "another name",
        )
    })?;
    assert_ne!(clean, flipped, "a changed value went unnoticed");
    Ok(())
}

/// Returns the synthetic Condition shaped like the MII Diagnose profile.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn kds_condition() -> Result<serde_json::Value, Box<dyn Error>> {
    Ok(serde_json::from_str(
        ferrobridge_testkit::fixtures::KDS_DIAGNOSE_CONDITION,
    )?)
}

/// Returns the FLAT fixture of the synthetic `KDS_Diagnose` composition.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn kds_flat() -> Result<serde_json::Map<String, serde_json::Value>, Box<dyn Error>> {
    let text = std::fs::read_to_string(Path::new(&project("kds_diagnose.flat.json")))?;
    Ok(serde_json::from_str(&text)?)
}

/// Builds the synthetic `KDS_Diagnose` composition from its FLAT fixture.
fn kds_composition(index: &WebTemplateIndex) -> Result<CanonicalComposition, Box<dyn Error>> {
    Ok(index.build_from_flat(&kds_flat()?, laws::NOW)?)
}

#[test]
fn the_kds_flat_fixture_builds_a_composition_the_template_admits() -> Result<(), Box<dyn Error>> {
    let index = kds_template()?;
    let composition = kds_composition(&index)?;
    assert_eq!(composition.template_id(), "KDS_Diagnose");
    Ok(())
}

#[test]
fn putget_holds_on_the_kds_condition() -> Result<(), Box<dyn Error>> {
    let (program, index) = kds_program()?;
    let declared = laws::putget(&program, &index, &kds_condition()?, &laws::untouched)?;
    json_snapshot!("kds_putget", declared);
    Ok(())
}

#[test]
fn getput_holds_on_the_kds_composition() -> Result<(), Box<dyn Error>> {
    let (program, index) = kds_program()?;
    let declared = laws::getput(
        &program,
        &index,
        &kds_composition(&index)?,
        &laws::untouched,
    )?;
    json_snapshot!("kds_getput", declared);
    Ok(())
}

/// Returns the declared set a reviewed snapshot pins, named `<module>__<snapshot>`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn reviewed(name: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let text = std::fs::read_to_string(format!(
        "{}/tests/it/snapshots/it__{name}.snap",
        env!("CARGO_MANIFEST_DIR")
    ))?;
    let body = text
        .splitn(3, "---\n")
        .nth(2)
        .ok_or_else(|| format!("the {name} snapshot has no body"))?;
    Ok(serde_json::from_str(body)?)
}

/// Returns the verdict on one law run: it holds when the run completes and
/// its declared set is the reviewed one.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn holds(
    law: &str,
    snapshot: &str,
    run: Result<serde_json::Value, Box<dyn Error>>,
) -> Result<Option<String>, Box<dyn Error>> {
    let expected = reviewed(snapshot)?;
    Ok(match run {
        Err(error) => Some(format!("{law} did not run: {error}")),
        Ok(declared) if declared == expected => None,
        Ok(declared) => Some(format!(
            "{law} declared another set than the reviewed one: {declared}"
        )),
    })
}

/// Returns the verdict on one chain from its two laws.
fn chain_case(id: &str, putget: Option<String>, getput: Option<String>) -> Case {
    match putget.or(getput) {
        Some(reason) => Case::fail(id, reason),
        None => Case::pass(id),
    }
}

/// The conformance verdict on every round-trip chain.
///
/// A chain passes when both lens laws hold on it: `PutGet` over its FHIR
/// resource and `GetPut` over its composition, each equal to its input modulo
/// the reviewed declared set. No specification governs this: our own design.
#[test]
fn conformance_the_round_trip_chains_hold_their_pass_list() -> Result<(), Box<dyn Error>> {
    let synthetic = {
        let program = compiled("ferrobridge_diagnose_minimal")?;
        let index = template()?;
        let putget = laws::putget(&program, &index, &synthetic_condition()?, &laws::untouched);
        let getput = laws::getput(
            &program,
            &index,
            &synthetic_composition(&index)?,
            &laws::untouched,
        );
        chain_case(
            "ferrobridge_diagnose_minimal",
            holds("PutGet", "roundtrip__synthetic_putget", putget)?,
            holds("GetPut", "roundtrip__synthetic_getput", getput)?,
        )
    };
    let kds = {
        let (program, index) = kds_program()?;
        let putget = laws::putget(&program, &index, &kds_condition()?, &laws::untouched);
        let getput = laws::getput(
            &program,
            &index,
            &kds_composition(&index)?,
            &laws::untouched,
        );
        chain_case(
            "kds_diagnose",
            holds("PutGet", "roundtrip__kds_putget", putget)?,
            holds("GetPut", "roundtrip__kds_getput", getput)?,
        )
    };
    let kds_person = {
        let (program, index) = crate::person::kds_person_program()?;
        let putget = laws::putget(
            &program,
            &index,
            &crate::person::kds_patient()?,
            &laws::untouched,
        );
        let getput = laws::getput(
            &program,
            &index,
            &crate::person::kds_person_composition(&index)?,
            &laws::untouched,
        );
        chain_case(
            "kds_person",
            holds("PutGet", "person__kds_person_putget", putget)?,
            holds("GetPut", "person__kds_person_getput", getput)?,
        )
    };
    let kds_laborauftrag = chain_case(
        "kds_laborauftrag",
        holds(
            "PutGet",
            "laborauftrag__kds_laborauftrag_organization_putget",
            crate::laborauftrag::organization_putget(),
        )?,
        holds(
            "GetPut",
            "laborauftrag__kds_laborauftrag_getput",
            crate::laborauftrag::laborauftrag_getput(),
        )?,
    );
    let observation_events = {
        let index = crate::events::events_template()?;
        let program = crate::events::events_program(&index)?;
        let putget = laws::putget(
            &program,
            &index,
            &crate::events::reading("2026-09-12T08:30:00+02:00", 70),
            &laws::untouched,
        );
        let getput = crate::events::readings(&index, &[("2026-09-12T08:30:00+02:00", 70)])
            .and_then(|composition| laws::getput(&program, &index, &composition, &laws::untouched));
        chain_case(
            "ferrobridge_observation_events",
            holds("PutGet", "events__observation_events_putget", putget)?,
            holds("GetPut", "events__observation_events_getput", getput)?,
        )
    };
    let outcome = record(
        Corpus::Roundtrip,
        &[
            synthetic,
            kds,
            kds_person,
            kds_laborauftrag,
            observation_events,
        ],
    )?;
    assert!(
        outcome.regressed.is_empty(),
        "cases the pass list records no longer pass: {:?}",
        outcome.regressed
    );
    Ok(())
}

/// An `overwrite` of `contextStartTimeEmpty`, a name two methods of the
/// published `COMPOSITION.report.v1.Condition` share, is refused in the
/// diagnose chain too, although no slot of that chain reaches the model:
/// "the name … apart from being used when referenced in extension methods
/// … serve no deeper meaning" (`basics/body.adoc`), so an edit that
/// addresses two methods has no single target whatever the chain reaches,
/// and `KDS_Todesursache` refuses the same edit
/// (`todesursache::the_kds_todesursache_chain_as_published_is_refused_exactly`).
#[test]
fn an_overwrite_of_a_shared_name_is_refused_although_the_chain_never_reaches_it()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let extension = directory.path().join("ferrobridge_shared_name.yml");
    std::fs::write(
        &extension,
        "grammar: FHIRConnect/v1.0.0\ntype: extension\nmetadata:\n  name: ferrobridge_shared_name\n  \
         version: 1.0.0\nspec:\n  system: FHIR\n  version: R4\n  extends: \
         COMPOSITION.report.v1.Condition\n\nmappings:\n  - name: \"contextStartTimeEmpty\"\n    \
         extension: \"overwrite\"\n    with:\n      fhir: \"$resource\"\n      openehr: \
         \"$composition/context\"\n      type: \"NONE\"\n",
    )?;
    let context = std::fs::read_to_string(project("ferrobridge_kds_diagnose.context.yml"))?
        .replace(
            "    - \"ferrobridge_kds_composition.Condition\"\n",
            "    - \"ferrobridge_kds_composition.Condition\"\n    - \"ferrobridge_shared_name\"\n",
        );
    let context_file = directory.path().join("shared.context.yml");
    std::fs::write(&context_file, context)?;
    let files: Vec<String> = PUBLISHED
        .iter()
        .map(|file| published(file))
        .chain(
            PROJECT
                .iter()
                .filter(|file| !file.ends_with(".context.yml"))
                .map(|file| project(file)),
        )
        .chain([
            extension.to_string_lossy().into_owned(),
            context_file.to_string_lossy().into_owned(),
        ])
        .collect();
    let set = load_set(files, &StaticMappingCodes::default()).map_err(|d| render(&d))?;
    let diagnostics = compile(
        &set,
        &MappingName::new(CONTEXT)?,
        &kds_template()?,
        &SCHEMAS,
        &StaticMappingCodes::default(),
    )
    .err()
    .ok_or("the overwrite of a shared name compiled")?;
    let refused: Vec<String> = rows(&diagnostics)
        .into_iter()
        .filter(|row| row.contains(" error "))
        .collect();
    assert_eq!(
        refused,
        ["ferrobridge_shared_name.yml:12 error fc-duplicate-method-name"],
        "{diagnostics:?}"
    );
    Ok(())
}
