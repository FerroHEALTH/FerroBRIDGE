// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which copy of a shipped template the server takes for the shipped one: the one
//! with the same signature (openEHR BASE `artefact_identification` master04
//! §Versionable 'interface' for archetypes and §Interface preservation).

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_server::cdr::template::TemplateForm;
use ferrobridge_server::mappings::shipped::Template;
use ferrobridge_server::mappings::shipped::holds::Fault;
use ferrobridge_server::mappings::shipped::provision::Keeper;
use ferrobridge_server::mappings::shipped::signature;
use ferrobridge_server::mappings::shipped::signature::Difference;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_am::v2_4::aom2::archetype::operational_template::OperationalTemplate;
use openehr_am::v2_4::aom2::constraint_model::c_attribute::CAttribute;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::beom::core::statement_set::StatementSet;
use openehr_base::v1_3::foundation_types::interval::multiplicity_interval::MultiplicityInterval;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use crate::shipped_sets::client;
use crate::shipped_sets::library;
use crate::shipped_sets::mount_served;

/// The patient's `PERSON`, a definition of the reference CDR that `annex-x` maps.
const PATIENT: &str = "openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0";

/// The terminology the reference CDR binds two codes of the sex to since 6.0.0-rc19.
const GENDER: &str = "http://hl7.org/fhir/administrative-gender";

/// The given name, which may stand once.
const GIVEN: &str = "id9";

/// Returns the operational template `template` is stored as.
fn stored(template: &Template) -> Result<OperationalTemplate, Box<dyn Error>> {
    let TemplateForm::Adl2(text) = template.form() else {
        return Err("the template is no ADL 2 one".into());
    };
    let artefact = parse_artefact(text, Dialect::Adl2).map_err(|errors| format!("{errors:?}"))?;
    let Archetype::AuthoredArchetype(authored) = artefact else {
        return Err("the text is an overlay".into());
    };
    let AuthoredArchetype::OperationalTemplate(template) = *authored else {
        return Err("the text is no operational template".into());
    };
    Ok(*template)
}

/// Returns `template` as the CDR answers it.
fn answered(template: OperationalTemplate) -> TemplateSource {
    TemplateSource::Opt2 {
        resolved_id: PATIENT.to_owned(),
        template: Box::new(template),
        prohibited_attributes: Vec::new(),
    }
}

/// Returns the first difference between the shipped patient and a copy of it
/// changed by `change`.
fn after(
    change: impl FnOnce(&mut OperationalTemplate) -> Option<()>,
) -> Result<Option<Difference>, Box<dyn Error>> {
    let library = library(&["annex-x"])?;
    let shipped = library.get(PATIENT).ok_or("the patient is shipped")?;
    let mut held = stored(shipped)?;
    change(&mut held).ok_or("the template has what the case changes")?;
    let held = answered(held);
    let index = WebTemplateIndex::build(&held)?;
    Ok(signature::difference(&index, shipped.served())
        .or_else(|| signature::rules(&held, shipped.source())))
}

/// Binds the two codes of the sex as the reference CDR does.
fn bind(template: &mut OperationalTemplate) {
    let codes = [("at10", "male"), ("at11", "female")]
        .into_iter()
        .map(|(code, bound)| (code.to_owned(), format!("{GENDER}/id/{bound}")))
        .collect();
    template
        .terminology
        .term_bindings
        .get_or_insert_with(BTreeMap::new)
        .insert(GENDER.to_owned(), codes);
}

/// Returns the attributes of `object`.
fn attributes(object: &mut CComplexObject) -> Option<&mut Vec<CAttribute>> {
    match object {
        CComplexObject::CArchetypeRoot(root) => root.attributes.as_mut(),
        CComplexObject::CComplexObject(data) => data.attributes.as_mut(),
    }
}

/// Whether `object` is the node `id`.
fn is_node(object: &CObject, id: &str) -> bool {
    matches!(
        object,
        CObject::CComplexObject(CComplexObject::CComplexObject(data)) if data.node_id == id
    )
}

/// Returns the siblings among which the node `id` below `object` stands.
fn siblings<'a>(object: &'a mut CComplexObject, id: &str) -> Option<&'a mut Vec<CObject>> {
    attributes(object)?
        .iter_mut()
        .filter_map(|attribute| attribute.children.as_mut())
        .find_map(|children| {
            if children.iter().any(|child| is_node(child, id)) {
                return Some(children);
            }
            children.iter_mut().find_map(|child| match child {
                CObject::CComplexObject(object) => siblings(object, id),
                _ => None,
            })
        })
}

/// Makes the given name mandatory.
fn require(template: &mut OperationalTemplate) -> Option<()> {
    let node = siblings(&mut template.definition, GIVEN)?
        .iter_mut()
        .find(|child| is_node(child, GIVEN))?;
    if let CObject::CComplexObject(CComplexObject::CComplexObject(data)) = node {
        data.occurrences = Some(MultiplicityInterval {
            lower: Some(1),
            upper: Some(1),
            lower_unbounded: false,
            upper_unbounded: false,
            lower_included: true,
            upper_included: true,
        });
    }
    Some(())
}

/// Settles the templates of `annex-x` once in a CDR that serves `patient` as its
/// patient and every other one as shipped, and that no template may be sent to.
async fn beside(
    patient: impl FnOnce(&mut OperationalTemplate) -> Option<()>,
    store: bool,
) -> Result<Keeper, Box<dyn Error>> {
    let library = library(&["annex-x"])?;
    let cdr = MockServer::start().await;
    let mut change = Some(patient);
    for template in library.iter() {
        let mut held = match template.form() {
            TemplateForm::Adl2(_) => stored(template)?,
            TemplateForm::Opt14(xml) => {
                Mock::given(matchers::method("GET"))
                    .and(matchers::path(format!(
                        "/definition/template/adl1.4/{}",
                        template.id()
                    )))
                    .respond_with(
                        ResponseTemplate::new(200)
                            .insert_header("Content-Type", "application/xml")
                            .set_body_string(xml),
                    )
                    .mount(&cdr)
                    .await;
                continue;
            }
        };
        if template.id() == PATIENT {
            let change = change.take().ok_or("there is one patient")?;
            change(&mut held).ok_or("the template has what the case changes")?;
        }
        let body = openehr_its::json::to_canonical_json(&held);
        mount_served(&cdr, template.id(), body).await;
    }
    assert!(change.is_none(), "the patient is among the templates");
    Mock::given(matchers::method("POST"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&cdr)
        .await;
    let keeper = Keeper::new(library, client(&format!("{}/", cdr.uri()))?, store);
    keeper.settle().await?;
    cdr.verify().await;
    Ok(keeper)
}

#[tokio::test]
async fn a_definition_with_more_bindings_is_the_shipped_one_and_is_not_replaced()
-> Result<(), Box<dyn Error>> {
    for store in [false, true] {
        let keeper = beside(
            |template| {
                bind(template);
                Some(())
            },
            store,
        )
        .await?;
        let held = keeper.holds().all();
        assert!(held.is_empty(), "store_templates {store}: {held:?}");
    }
    Ok(())
}

#[tokio::test]
async fn another_definition_beside_the_bindings_is_held_and_names_what_differs()
-> Result<(), Box<dyn Error>> {
    for store in [false, true] {
        let keeper = beside(
            |template| {
                bind(template);
                require(template)
            },
            store,
        )
        .await?;
        let all = keeper.holds().all();
        assert_eq!(vec![PATIENT], all.keys().collect::<Vec<_>>());
        let held = keeper.holds().of(PATIENT).ok_or("the patient is held")?;
        assert_eq!(Fault::Differs, held.fault, "store_templates {store}");
        assert!(
            held.detail.contains("the occurrences of `") && held.detail.contains(GIVEN),
            "{}",
            held.detail
        );
    }
    Ok(())
}

#[test]
fn the_bindings_stand_in_the_web_template_that_is_compared() -> Result<(), Box<dyn Error>> {
    let library = library(&["annex-x"])?;
    let shipped = library.get(PATIENT).ok_or("the patient is shipped")?;
    let mut held = stored(shipped)?;
    bind(&mut held);
    let index = WebTemplateIndex::build(&answered(held))?;
    let tree = |index: &WebTemplateIndex| serde_json::to_string(&index.web_template().tree);
    assert!(tree(&index)?.contains("/id/female"));
    assert_ne!(tree(shipped.served())?, tree(&index)?);
    Ok(())
}

#[test]
fn a_translation_and_a_description_change_no_signature() -> Result<(), Box<dyn Error>> {
    let found = after(|template| {
        let terms = &mut template.terminology.term_definitions;
        let mut translated = terms.get("en")?.clone();
        for term in translated.values_mut() {
            term.text.push_str(" (nl)");
        }
        terms.insert(String::from("nl"), translated);
        let term = terms.get_mut("en")?.get_mut("at10")?;
        term.description = String::from("Recorded as male.");
        Some(())
    })?;
    assert_eq!(None, found);
    Ok(())
}

#[test]
fn a_code_with_another_meaning_is_another_template() -> Result<(), Box<dyn Error>> {
    let found = after(|template| {
        let terms = template.terminology.term_definitions.get_mut("en")?;
        terms.get_mut("at10")?.text = String::from("Female");
        terms.get_mut("at11")?.text = String::from("Male");
        Some(())
    })?;
    assert!(
        matches!(&found, Some(Difference::Part { part, .. }) if *part == "constraint on the values"),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn a_node_the_cdr_lacks_is_named() -> Result<(), Box<dyn Error>> {
    let found = after(|template| {
        siblings(&mut template.definition, GIVEN)?.retain(|child| !is_node(child, GIVEN));
        Some(())
    })?;
    assert!(
        matches!(&found, Some(Difference::Lacks { path }) if path.contains(GIVEN)),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn a_node_the_cdr_adds_is_named() -> Result<(), Box<dyn Error>> {
    let library = library(&["annex-x"])?;
    let whole = library.get(PATIENT).ok_or("the patient is shipped")?;
    let mut fewer = stored(whole)?;
    siblings(&mut fewer.definition, GIVEN)
        .ok_or("the given name is a node")?
        .retain(|child| !is_node(child, GIVEN));
    let fewer = WebTemplateIndex::build(&answered(fewer))?;
    let found = signature::difference(whole.served(), &fewer);
    assert!(
        matches!(&found, Some(Difference::Adds { path }) if path.contains(GIVEN)),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn other_rules_are_another_template() -> Result<(), Box<dyn Error>> {
    let found = after(|template| {
        template.rules = Some(vec![StatementSet {
            statement: None,
            name: Some(String::from("adult")),
        }]);
        Some(())
    })?;
    assert_eq!(Some(Difference::Rules), found);
    Ok(())
}
