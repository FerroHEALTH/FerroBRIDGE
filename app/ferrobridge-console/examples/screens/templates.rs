// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The templates' fixture, after the canvas: the operational templates of
//! the running set, named by the contexts and OMOCL files of the mappings'
//! fixture. Every id is invented.

use ferrobridge_operator_api::templates::{OperationalTemplate, TemplateSource, TemplateState};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// One template: its id, the template file of one read from the directory,
/// its archetypes, the contexts and OMOCL files that name it, and its state.
type Fixture = (
    &'static str,
    Option<&'static str>,
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
    TemplateState,
);

/// The templates of the running set.
const TEMPLATES: [Fixture; 7] = [
    (
        "acme.allergies.v1",
        Some("templates/allergies.opt"),
        &["openEHR-EHR-EVALUATION.adverse_reaction_risk.v1"],
        &["allergy"],
        &[],
        TemplateState::Compiled,
    ),
    (
        "acme.demographics.v1",
        None,
        &[
            "openEHR-EHR-ADMIN_ENTRY.person_data.v0",
            "openEHR-EHR-CLUSTER.address.v1",
        ],
        &[],
        &["person"],
        TemplateState::Compiled,
    ),
    (
        "acme.encounter.v1",
        None,
        &[
            "openEHR-EHR-COMPOSITION.encounter.v1",
            "openEHR-EHR-CLUSTER.location.v1",
        ],
        &["encounter"],
        &[],
        TemplateState::Compiled,
    ),
    (
        "acme.lab_report.v2",
        None,
        &[
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
            "openEHR-EHR-CLUSTER.specimen.v1",
            "openEHR-EHR-OBSERVATION.laboratory_test_result.v1",
        ],
        &[],
        &["lab_result"],
        TemplateState::Warnings,
    ),
    (
        "acme.medication.v1",
        None,
        &[
            "openEHR-EHR-CLUSTER.dosage.v2",
            "openEHR-EHR-CLUSTER.medication.v2",
            "openEHR-EHR-INSTRUCTION.medication_order.v3",
        ],
        &["medication_order"],
        &[],
        TemplateState::Compiled,
    ),
    (
        "acme.problem_list.v1",
        Some("templates/problem_list.opt"),
        &[
            "openEHR-EHR-COMPOSITION.problem_list.v2",
            "openEHR-EHR-EVALUATION.problem_diagnosis.v1",
        ],
        &["problem_list"],
        &[],
        TemplateState::Compiled,
    ),
    (
        "acme.vital_signs.v1",
        None,
        &[
            "openEHR-EHR-OBSERVATION.blood_pressure.v2",
            "openEHR-EHR-OBSERVATION.body_temperature.v2",
            "openEHR-EHR-OBSERVATION.pulse.v2",
            "openEHR-EHR-OBSERVATION.pulse_oximetry.v1",
        ],
        &["vital_signs"],
        &["body_temperature"],
        TemplateState::Compiled,
    ),
];

/// Every template as `GET /operator/templates` lists it.
fn templates() -> Vec<OperationalTemplate> {
    let owned = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
    TEMPLATES
        .iter()
        .map(
            |&(id, file, archetypes, contexts, mappings, state)| OperationalTemplate {
                id: id.to_owned(),
                source: Some(if file.is_some() {
                    TemplateSource::Directory
                } else {
                    TemplateSource::Cdr
                }),
                file: file.map(str::to_owned),
                archetypes: owned(archetypes),
                contexts: owned(contexts),
                mappings: owned(mappings),
                state,
                held: None,
            },
        )
        .collect()
}

/// Mounts the templates on `bridge`.
pub(super) async fn mount(bridge: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/operator/templates"))
        .respond_with(ResponseTemplate::new(200).set_body_json(templates()))
        .mount(bridge)
        .await;
}
