// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The MyHealth@EU vaccination history (`myhealth.eu.fhir.euvac`
//! 10.0.0-preview), mapped from the immunisations of FerroBRIDGE's patient
//! summary template through the component's `euvac` project and written as a
//! `bundle-euvac-myhealtheu`, held to the vendored profiles and emitted for
//! the HL7 FHIR Validator lane.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::crosswalk::vaccination::{EUVAC_IMMUNIZATION, VACCINATION};
use eehrxf::dataset::ResourceProfile;
use eehrxf::document::metadata::Attestation;
use eehrxf::document::section::Section;
use eehrxf::document::vaccination::{
    EUVAC_BUNDLE, EUVAC_COMPOSITION, EUVAC_SLOTS, VACCINATION_HISTORY_FORM,
};
use eehrxf::document::{Document, DocumentError};
use eehrxf::mapping::{Mapping, left_out};
use eehrxf::mappings::EUVAC;
use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::conform::check_resource;
use fhir_types::codec::Json;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::device::{Device, DeviceDeviceName};
use fhir_types::r4::human_name::HumanName;
use fhir_types::r4::practitioner::Practitioner;
use fhir_types::r4::resource::Resource;
use fhirconnect::engine::outcome::Loss;
use serde_json::Value;

use super::eps_mapped::{
    BASE, ENTRY, call, composition, details, patient, run, section, settings, template,
};
use super::support::{annex_iii, emit, xtehr};

/// The root context of the `euvac` project.
const ROOT: &str = "ferrobridge_myhealtheu_euvac.context";

/// The vaccine's SNOMED CT code, which MVC 10.1.0 `eHDSIVaccine` lists.
const VACCINE: &str = "836398006";

/// The LOINC code of the immunisations section and of the document type.
const IMMUNISATIONS: &str = "11369-6";

/// The immunisations section of the template.
const IMMUNISATION_LIST: (&str, &str) =
    ("Immunisations", "openEHR-EHR-SECTION.immunisation_list.v0");

/// The careflow step of a dose that was given. The country of an address has the
/// same code for its node, so a case that asks for another step replaces this.
const GIVEN: &str = r#""code_string": "at0006""#;

/// The vendored `myhealth.eu.fhir.euvac` 10.0.0-preview package, as the
/// registry serves it.
fn euvac_package() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/ehdsi-euvac/myhealth.eu.fhir.euvac-10.0.0-preview.tgz")
}

/// Reads the profile at `url` from the vendored Vaccination guide package.
fn euvac(url: &str) -> Result<ResourceProfile, Box<dyn Error>> {
    Ok(ResourceProfile::read(
        std::fs::File::open(euvac_package())?,
        url,
    )?)
}

/// The `euvac` project compiled over the patient summary template.
fn history() -> Result<Mapping, Box<dyn Error>> {
    Ok(Mapping::compile_project(&template()?, &EUVAC)?)
}

/// A medication action recording a dose of the vaccine administered, its
/// sequence number `sequence` when given.
fn administered(sequence: Option<u32>) -> String {
    recorded(sequence, &[], None)
}

/// An element `node` named `name` holding the data value `value`.
fn element(node: &str, name: &str, value: &str) -> String {
    format!(
        r#"{{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "{name}" }}, "archetype_node_id": "{node}", "value": {value} }}"#
    )
}

/// A plain text.
fn text(value: &str) -> String {
    format!(r#"{{ "_type": "DV_TEXT", "value": "{value}" }}"#)
}

/// A medication action recording a dose of the vaccine administered, its
/// sequence number `sequence` when given, the items `extra` after the
/// sequence number in its description, and the protocol items `protocol`
/// when given.
fn recorded(sequence: Option<u32>, extra: &[String], protocol: Option<&[String]>) -> String {
    let sequence = sequence.map_or_else(String::new, |number| {
        format!(
            r#", {{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "Sequence number" }}, "archetype_node_id": "at0025", "value": {{ "_type": "DV_COUNT", "magnitude": {number} }} }}"#
        )
    });
    let extra = extra.iter().fold(String::new(), |mut held, item| {
        held.push_str(", ");
        held.push_str(item);
        held
    });
    let protocol = protocol.map_or_else(String::new, |items| {
        format!(
            r#",
  "protocol": {{ "_type": "ITEM_TREE", "name": {{ "_type": "DV_TEXT", "value": "Tree" }}, "archetype_node_id": "at0030", "items": [{}] }}"#,
            items.join(",")
        )
    });
    format!(
        r#"{{
  "_type": "ACTION",
  "name": {{ "_type": "DV_TEXT", "value": "Vaccination administered" }},
  {details},
  {ENTRY},
  "time": {{ "_type": "DV_DATE_TIME", "value": "2026-09-15T09:30:00Z" }},
  "ism_transition": {{
    "_type": "ISM_TRANSITION",
    "current_state": {{ "_type": "DV_CODED_TEXT", "value": "active", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "openehr" }}, "code_string": "245" }} }},
    "careflow_step": {{ "_type": "DV_CODED_TEXT", "value": "Dose administered", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "local" }}, "code_string": "at0006" }} }}
  }},
  "description": {{
    "_type": "ITEM_TREE",
    "name": {{ "_type": "DV_TEXT", "value": "Tree" }},
    "archetype_node_id": "at0017",
    "items": [
      {{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "Medication item" }}, "archetype_node_id": "at0020", "value": {{ "_type": "DV_CODED_TEXT", "value": "Streptococcus pneumoniae antigen-containing vaccine product", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "http://snomed.info/sct" }}, "code_string": "{VACCINE}" }} }} }}{sequence}{extra}
    ]
  }}{protocol}
}}"#,
        details = details("openEHR-EHR-ACTION.medication.v1"),
    )
}

/// The composition holding one administered dose of the vaccine in its
/// immunisations section.
fn vaccinated(sequence: Option<u32>) -> String {
    composition(&[section(IMMUNISATION_LIST, &[administered(sequence)])])
}

/// A composition written in the Netherlands (its territory is `NL`) that records
/// one dose of a named batch given in Morocco.
fn abroad() -> String {
    composition(&[section(
        IMMUNISATION_LIST,
        &[recorded(
            Some(2),
            &[product(&[element(
                "at0150",
                "Batch ID",
                &text("SYN-LOT-1"),
            )])],
            Some(&[clinic_abroad()]),
        )],
    )])
}

/// A clinic in Morocco as the place of a vaccination.
fn clinic_abroad() -> String {
    place(
        &[element("at0001", "Name", &text("Synthetic clinic abroad"))],
        &[element("at0006", "Country", &text("MA"))],
    )
}

/// The administration details cluster holding the items `items`.
fn administration(items: &[String]) -> String {
    format!(
        r#"{{ "_type": "CLUSTER", "name": {{ "_type": "DV_TEXT", "value": "Administration details" }}, "archetype_node_id": "at0140", "items": [{}] }}"#,
        items.join(",")
    )
}

/// The route and the comment, the elements of the action beside the vaccine,
/// the time and the sequence number that the project carries.
fn carried() -> Vec<String> {
    vec![
        administration(&[element("at0147", "Route", &text("Intramuscular"))]),
        element("at0024", "Comment", &text("A synthetic comment")),
    ]
}

/// A cluster of the archetype `id`, named `name`, holding the items `items`.
fn cluster(id: &str, name: &str, items: &[String]) -> String {
    format!(
        r#"{{ "_type": "CLUSTER", "name": {{ "_type": "DV_TEXT", "value": "{name}" }}, {details}, "items": [{}] }}"#,
        items.join(","),
        details = details(id),
    )
}

/// The details of the vaccine given: the elements `items`.
fn product(items: &[String]) -> String {
    cluster(
        "openEHR-EHR-CLUSTER.medication.v2",
        "Vaccine details",
        items,
    )
}

/// The place of a vaccination: the elements `items` of it and `address` of its
/// address.
fn place(items: &[String], address: &[String]) -> String {
    let mut held = items.to_vec();
    held.push(cluster(
        "openEHR-EHR-CLUSTER.address.v1",
        "Address",
        address,
    ));
    cluster(
        "openEHR-EHR-CLUSTER.organisation.v1",
        "Place of vaccination",
        &held,
    )
}

/// An element of one of the archetype's own codes `code`.
fn local(node: &str, name: &str, code: &str) -> String {
    element(
        node,
        name,
        &format!(
            r#"{{ "_type": "DV_CODED_TEXT", "value": "{code}", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "local" }}, "code_string": "{code}" }} }}"#
        ),
    )
}

/// An element holding the quantity `magnitude` of `unit`.
fn quantity(node: &str, name: &str, magnitude: &str, unit: &str) -> String {
    element(
        node,
        name,
        &format!(r#"{{ "_type": "DV_QUANTITY", "magnitude": {magnitude}, "units": "{unit}" }}"#),
    )
}

/// Every element of the vaccine details, the batch the project carries among them.
fn every_detail() -> String {
    product(&[
        element("at0132", "Name", &text("A synthetic vaccine")),
        element("at0071", "Form", &text("A synthetic form")),
        local("at0142", "Category", "at0145"),
        format!(
            r#"{{ "_type": "CLUSTER", "name": {{ "_type": "DV_TEXT", "value": "Strength" }}, "archetype_node_id": "at0152", "items": [{}, {}] }}"#,
            quantity("at0153", "Strength numerator", "5.0", "mg"),
            quantity("at0157", "Strength denominator", "1.0", "ml"),
        ),
        quantity("at0115", "Strength", "5.0", "mg/ml"),
        element("at0151", "Manufacturer", &text("A synthetic maker")),
        element("at0150", "Batch ID", &text("SYN-LOT-1")),
        element(
            "at0003",
            "Expiry",
            r#"{ "_type": "DV_DATE_TIME", "value": "2027-06-30T00:00:00Z" }"#,
        ),
        quantity("at0139", "Amount", "0.5", "ml"),
        quantity("at0148", "Alternate amount", "1.0", "1"),
        local("at0127", "Role", "at0080"),
        element("at0133", "Description", &text("A synthetic description")),
    ])
}

/// Every element of the place, the name and the country the project carries
/// among them.
fn every_place() -> String {
    let said = |node: &str, name: &str| element(node, name, &text("Synthetic"));
    place(
        &[
            said("at0001", "Name"),
            said("at0003", "Identifier"),
            said("at0004", "Role"),
            said("at0019", "Comment"),
        ],
        &[
            said("at0001", "Address line"),
            said("at0002", "City/Town"),
            said("at0003", "District/County"),
            said("at0004", "State/Territory/Province"),
            said("at0005", "Postal code"),
            element("at0006", "Country", &text("MA")),
            said("at0021", "Geolocation code"),
            quantity("at0007", "Latitude", "31.0", "deg"),
            quantity("at0008", "Longitude", "-8.0", "deg"),
            quantity("at0009", "Altitude", "450.0", "m"),
            said("at0019", "Map URL"),
            local("at0010", "Type", "at0011"),
            local("at0014", "Use", "at0015"),
            said("at0018", "Comment"),
        ],
    )
}

/// A composition whose one administered dose records every element of the
/// medication action in the template: each the project carries and each it
/// leaves out.
fn fully_recorded() -> String {
    let instant = |value: &str| format!(r#"{{ "_type": "DV_DATE_TIME", "value": "{value}" }}"#);
    let description = [
        element(
            "at0156",
            "Clinical indication",
            &text("A synthetic indication"),
        ),
        element(
            "at0132",
            "Substitution",
            r#"{ "_type": "DV_CODED_TEXT", "value": "Substitution not performed", "defining_code": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" }, "code_string": "at0139" } }"#,
        ),
        element("at0133", "Substitution reason", &text("A synthetic reason")),
        element(
            "at0043",
            "Original scheduled date/time",
            &instant("2026-09-14T09:30:00Z"),
        ),
        element(
            "at0154",
            "Restart date/time",
            &instant("2026-09-16T09:30:00Z"),
        ),
        element(
            "at0155",
            "Restart criterion",
            &text("A synthetic criterion"),
        ),
        element("at0021", "Reason", &text("A synthetic reason to vaccinate")),
        administration(&[
            element("at0147", "Route", &text("Intramuscular")),
            element("at0141", "Body site", &text("A synthetic body site")),
            element(
                "at0143",
                "Administration method",
                &text("A synthetic method"),
            ),
        ]),
        element("at0033", "Patient guidance", &text("A synthetic guidance")),
        element(
            "at0149",
            "Double-checked?",
            r#"{ "_type": "DV_BOOLEAN", "value": true }"#,
        ),
        element("at0024", "Comment", &text("A synthetic comment")),
        every_detail(),
    ];
    let protocol = [
        element(
            "at0103",
            "Order ID",
            r#"{ "_type": "DV_IDENTIFIER", "id": "synthetic-order-1" }"#,
        ),
        every_place(),
    ];
    composition(&[section(
        IMMUNISATION_LIST,
        &[recorded(Some(1), &description, Some(&protocol))],
    )])
}

/// A composition whose one administered dose, given at a place it names,
/// records the reason and the body site, two elements the project leaves out.
fn with_left_out() -> String {
    let extra = [
        element("at0021", "Reason", &text("A synthetic reason to vaccinate")),
        administration(&[element(
            "at0141",
            "Body site",
            &text("A synthetic body site"),
        )]),
    ];
    composition(&[section(
        IMMUNISATION_LIST,
        &[recorded(Some(1), &extra, Some(&[clinic_abroad()]))],
    )])
}

/// The narrative `div` of the one section of the written `bundle`.
fn immunisations_narrative(bundle: &Bundle) -> Result<String, Box<dyn Error>> {
    let root = serde_json::to_value(bundle)?;
    let sections = root["entry"][0]["resource"]["section"]
        .as_array()
        .ok_or("the sections")?;
    let [immunisations] = sections.as_slice() else {
        return Err(format!("{} sections", sections.len()).into());
    };
    Ok(immunisations["text"]["div"]
        .as_str()
        .ok_or("the narrative")?
        .to_owned())
}

/// The FHIR JSON of the resources of `resources` of the type `name`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn objects(resources: &[Resource], name: &str) -> Result<Vec<Value>, Box<dyn Error>> {
    let mut found = Vec::new();
    for resource in resources {
        let object = serde_json::to_value(resource)?;
        if object["resourceType"] == name {
            found.push(object);
        }
    }
    Ok(found)
}

/// The vaccination history of `composition`, written as a document.
fn written(composition: &str) -> Result<Bundle, Box<dyn Error>> {
    let mut document = Document::of(
        &VACCINATION_HISTORY_FORM,
        BASE,
        String::from("urn:uuid:4f5c1d1e-0000-4000-8000-000000002168"),
        String::from("2026-10-06T10:00:00Z"),
        String::from("Vaccination history"),
    );
    let subject = document.with_patient(patient())?;
    let device = document.with_author(&Resource::Device(Box::new(Device {
        id: Some(String::from("gateway")),
        device_name: vec![DeviceDeviceName {
            name: "Synthetic gateway".into(),
            r#type: "user-friendly-name".into(),
            ..DeviceDeviceName::default()
        }],
        ..Device::default()
    })))?;
    let authenticator = document.with_author(&Resource::Practitioner(Box::new(Practitioner {
        id: Some(String::from("authenticator")),
        name: vec![HumanName {
            text: Some("Synthetic Authenticator".into()),
            ..HumanName::default()
        }],
        ..Practitioner::default()
    })))?;
    let (answer, warnings) =
        history()?.to_fhir_with_warnings(composition, &settings(), call(&subject, &device))?;
    for mapped in document.with_mapped_composition(answer.bundle())? {
        document.with_section(
            mapped
                .into_section(vec![String::from("One synthetic vaccine.")])
                .with_left_out(left_out(&warnings)),
        )?;
    }
    document.with_metadata(
        annex_iii(IMMUNISATIONS).with_legal_authentication(Attestation::new(
            authenticator,
            String::from("2026-10-06T10:00:00Z"),
        )),
    );
    Ok(document.into_bundle()?)
}

#[test]
fn the_vaccination_crosswalk_holds_against_the_pinned_packages() -> Result<(), Box<dyn Error>> {
    let defects = VACCINATION.check(
        xtehr()?.dataset(VACCINATION.root)?,
        &euvac(VACCINATION.profile)?,
    );
    assert!(defects.is_empty(), "{defects:#?}");
    Ok(())
}

#[test]
fn the_project_compiles_its_one_root_context() -> Result<(), Box<dyn Error>> {
    assert_eq!(EUVAC.contexts(), [ROOT]);
    history()?;
    Ok(())
}

#[test]
fn an_administered_dose_maps_to_a_euvac_vaccination() -> Result<(), Box<dyn Error>> {
    let resources = run(
        &history()?,
        &abroad(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let immunizations = objects(&resources, "Immunization")?;
    let [immunization] = immunizations.as_slice() else {
        return Err(format!("{} immunizations", immunizations.len()).into());
    };
    assert_eq!(immunization["meta"]["profile"][0], EUVAC_IMMUNIZATION);
    assert_eq!(immunization["status"], "completed");
    assert_eq!(immunization["vaccineCode"]["coding"][0]["code"], VACCINE);
    assert_eq!(immunization["occurrenceDateTime"], "2026-09-15T09:30:00Z");
    assert_eq!(
        immunization["protocolApplied"][0]["doseNumberPositiveInt"],
        2
    );
    assert_eq!(immunization["lotNumber"], "SYN-LOT-1");
    let locations = objects(&resources, "Location")?;
    let [location] = locations.as_slice() else {
        return Err(format!("{} locations", locations.len()).into());
    };
    assert_eq!(
        location["address"]["country"], "MA",
        "where the dose was given, and never the territory the record was written in"
    );
    assert_eq!(
        immunization["location"]["reference"],
        format!("Location/{}", location["id"].as_str().unwrap_or_default())
    );
    let object = Json::to_json(&serde_json::from_value::<Resource>(immunization.clone())?)?;
    check_resource(&euvac(EUVAC_IMMUNIZATION)?, "Immunization", &object)?;
    Ok(())
}

#[test]
fn a_dose_given_in_part_and_one_never_given_are_told_apart() -> Result<(), Box<dyn Error>> {
    for (step, name, status, partial) in [
        ("at0158", "Dose administration aborted", "completed", true),
        ("at0018", "Dose administration omitted", "not-done", false),
    ] {
        let resources = run(
            &history()?,
            &abroad()
                .replace(GIVEN, &GIVEN.replace("at0006", step))
                .replace("Dose administered", name),
            call("Patient/synthetic-subject", "Device/gateway"),
        )?;
        let immunizations = objects(&resources, "Immunization")?;
        let [immunization] = immunizations.as_slice() else {
            return Err(format!("{name}: {} immunizations", immunizations.len()).into());
        };
        assert_eq!(immunization["status"], status, "{name}");
        assert_eq!(
            immunization["isSubpotent"].as_bool(),
            partial.then_some(true),
            "{name}"
        );
        assert_eq!(
            immunization["subpotentReason"][0]["coding"][0]["code"].as_str(),
            partial.then_some("partial"),
            "{name}"
        );
        let object = Json::to_json(&serde_json::from_value::<Resource>(immunization.clone())?)?;
        check_resource(&euvac(EUVAC_IMMUNIZATION)?, "Immunization", &object)?;
    }
    Ok(())
}

#[test]
fn a_dose_whose_record_names_no_country_states_its_place_absent() -> Result<(), Box<dyn Error>> {
    let (answer, warnings) = history()?.to_fhir_with_warnings(
        &vaccinated(Some(1)),
        &settings(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    assert!(
        warnings.iter().any(
            |warning| matches!(warning.loss(), Loss::Absent { reason } if reason == "unknown")
        ),
        "the run declares the absent place: {warnings:?}"
    );
    let resources: Vec<Resource> = answer
        .bundle()
        .entry
        .iter()
        .filter_map(|entry| entry.resource.clone())
        .collect();
    assert!(
        objects(&resources, "Location")?.is_empty(),
        "no place is made up from the territory"
    );
    let immunizations = objects(&resources, "Immunization")?;
    let [immunization] = immunizations.as_slice() else {
        return Err(format!("{} immunizations", immunizations.len()).into());
    };
    let absent = &immunization["location"]["extension"][0];
    assert_eq!(
        absent["url"],
        "http://hl7.org/fhir/StructureDefinition/data-absent-reason"
    );
    assert_eq!(absent["valueCode"], "unknown");
    let object = Json::to_json(&serde_json::from_value::<Resource>(immunization.clone())?)?;
    check_resource(&euvac(EUVAC_IMMUNIZATION)?, "Immunization", &object)?;
    Ok(())
}

#[test]
fn a_place_without_a_country_is_absent_and_its_name_is_named_as_left_out()
-> Result<(), Box<dyn Error>> {
    let record = composition(&[section(
        IMMUNISATION_LIST,
        &[recorded(
            Some(1),
            &[],
            Some(&[cluster(
                "openEHR-EHR-CLUSTER.organisation.v1",
                "Place of vaccination",
                &[element("at0001", "Name", &text("Synthetic clinic"))],
            )]),
        )],
    )]);
    let (answer, warnings) = history()?.to_fhir_with_warnings(
        &record,
        &settings(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let named = left_out(&warnings);
    assert!(
        matches!(named.as_slice(), [one] if one.contains("CLUSTER.organisation.v1]/items[at0001]")),
        "the name of the place: {named:?}"
    );
    let resources: Vec<Resource> = answer
        .bundle()
        .entry
        .iter()
        .filter_map(|entry| entry.resource.clone())
        .collect();
    assert!(
        objects(&resources, "Location")?.is_empty(),
        "no country, no place"
    );
    Ok(())
}

#[test]
fn a_refused_dose_says_why_and_a_given_one_claims_no_refusal() -> Result<(), Box<dyn Error>> {
    let given = composition(&[section(
        IMMUNISATION_LIST,
        &[recorded(
            Some(1),
            &[element("at0021", "Reason", &text("A synthetic reason"))],
            Some(&[clinic_abroad()]),
        )],
    )]);
    let refused = given
        .replace(GIVEN, &GIVEN.replace("at0006", "at0018"))
        .replace("Dose administered", "Dose administration omitted");
    for (record, status, reason) in [
        (&refused, "not-done", Some("A synthetic reason")),
        (&given, "completed", None),
    ] {
        let resources = run(
            &history()?,
            record,
            call("Patient/synthetic-subject", "Device/gateway"),
        )?;
        let immunizations = objects(&resources, "Immunization")?;
        let [immunization] = immunizations.as_slice() else {
            return Err(format!("{} immunizations", immunizations.len()).into());
        };
        assert_eq!(immunization["status"], status);
        assert_eq!(
            immunization["statusReason"]["text"].as_str(),
            reason,
            "{status}: {immunization}"
        );
        let object = Json::to_json(&serde_json::from_value::<Resource>(immunization.clone())?)?;
        check_resource(&euvac(EUVAC_IMMUNIZATION)?, "Immunization", &object)?;
    }
    Ok(())
}

#[test]
fn a_dose_with_no_sequence_number_states_its_number_absent() -> Result<(), Box<dyn Error>> {
    let (answer, warnings) = history()?.to_fhir_with_warnings(
        &vaccinated(None),
        &settings(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    assert!(
        warnings.iter().any(
            |warning| matches!(warning.loss(), Loss::Absent { reason } if reason == "unknown")
        ),
        "the run declares the absent dose number: {warnings:?}"
    );
    let resources: Vec<Resource> = answer
        .bundle()
        .entry
        .iter()
        .filter_map(|entry| entry.resource.clone())
        .collect();
    let immunizations = objects(&resources, "Immunization")?;
    let [immunization] = immunizations.as_slice() else {
        return Err(format!("{} immunizations", immunizations.len()).into());
    };
    let applied = &immunization["protocolApplied"][0];
    assert!(applied.get("doseNumberPositiveInt").is_none(), "{applied}");
    assert_eq!(
        applied["_doseNumberString"]["extension"][0]["url"],
        "http://hl7.org/fhir/StructureDefinition/data-absent-reason"
    );
    assert_eq!(
        applied["_doseNumberString"]["extension"][0]["valueCode"],
        "unknown"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_vaccination_history_validates_against_the_euvac_profiles() -> Result<(), Box<dyn Error>> {
    let bundle = written(&with_left_out())?;
    let text = serde_json::to_string(&bundle)?;
    let received = ReceivedDocument::read(&text)?;
    received.check(&euvac(EUVAC_BUNDLE)?, &euvac(EUVAC_COMPOSITION)?)?;
    let root: Value = serde_json::from_str(&text)?;
    let composition = &root["entry"][0]["resource"];
    assert_eq!(composition["type"]["coding"][0]["code"], IMMUNISATIONS);
    assert_eq!(composition["attester"][0]["mode"], "legal");
    let sections = composition["section"].as_array().ok_or("the sections")?;
    let [immunisations] = sections.as_slice() else {
        return Err(format!("{} sections", sections.len()).into());
    };
    assert_eq!(immunisations["code"]["coding"][0]["code"], IMMUNISATIONS);
    assert_eq!(immunisations["entry"].as_array().map(Vec::len), Some(1));
    assert!(
        immunisations["text"]["div"]
            .as_str()
            .is_some_and(|div| div.matches("which this document does not carry").count() == 2),
        "the history validates with the two left-out elements named: {immunisations}"
    );
    emit("eehrxf-euvac-vaccination-history", &text)?;
    Ok(())
}

#[test]
fn the_project_declares_every_element_of_the_action_it_leaves_out() -> Result<(), Box<dyn Error>> {
    let (_, warnings) = history()?.to_fhir_with_warnings(
        &fully_recorded(),
        &settings(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let named = left_out(&warnings);
    let declared = EUVAC.left_out();
    assert_eq!(
        named.len(),
        declared.len(),
        "the run leaves out exactly the elements the project declares: {named:#?}"
    );
    for element in declared {
        let at = format!("[{}]/{}", element.archetype, element.path);
        assert!(
            named
                .iter()
                .any(|path| path.ends_with(&at) || path.contains(&format!("{at}/"))),
            "{at} is declared and the run names it: {named:#?}"
        );
    }
    let carried = history()?.to_fhir_with_warnings(
        &composition(&[section(
            IMMUNISATION_LIST,
            &[recorded(Some(1), &carried(), None)],
        )]),
        &settings(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    assert!(left_out(&carried.1).is_empty(), "{:?}", carried.1);
    Ok(())
}

#[test]
fn a_left_out_element_is_named_by_its_path_in_the_immunisation_narrative()
-> Result<(), Box<dyn Error>> {
    let (_, warnings) = history()?.to_fhir_with_warnings(
        &with_left_out(),
        &settings(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let named = left_out(&warnings);
    assert_eq!(
        named,
        [
            "/content[openEHR-EHR-SECTION.immunisation_list.v0]/items[openEHR-EHR-ACTION.medication.v1]/description[at0017]/items[at0021]/value",
            "/content[openEHR-EHR-SECTION.immunisation_list.v0]/items[openEHR-EHR-ACTION.medication.v1]/description[at0017]/items[at0140]/items[at0141]/value",
        ],
        "the reason and the body site: {warnings:?}"
    );
    let narrative = immunisations_narrative(&written(&with_left_out())?)?;
    for path in &named {
        assert!(
            narrative.contains(&format!(
                "<p>The source record holds the element {path}, which this document does not carry.</p>"
            )),
            "the narrative names {path}: {narrative}"
        );
    }
    assert!(
        !narrative.contains("A synthetic reason to vaccinate")
            && !narrative.contains("A synthetic body site"),
        "the narrative names no value: {narrative}"
    );
    // What only the narrative says must not be dropped as generated (#3442).
    for (held, status) in [
        (with_left_out(), "additional"),
        (
            composition(&[section(
                IMMUNISATION_LIST,
                &[recorded(Some(1), &carried(), None)],
            )]),
            "generated",
        ),
    ] {
        let bundle = serde_json::to_value(written(&held)?)?;
        let section = &bundle["entry"][0]["resource"]["section"][0];
        assert_eq!(section["text"]["status"], status, "{section}");
    }
    Ok(())
}

#[test]
fn a_fully_mapped_history_names_nothing() -> Result<(), Box<dyn Error>> {
    let composition = composition(&[section(
        IMMUNISATION_LIST,
        &[recorded(Some(1), &carried(), None)],
    )]);
    let bundle = written(&composition)?;
    let narrative = immunisations_narrative(&bundle)?;
    assert_eq!(
        narrative,
        r#"<div xmlns="http://www.w3.org/1999/xhtml"><h3>Immunisations</h3><p>One synthetic vaccine.</p></div>"#
    );
    let text = serde_json::to_string(&bundle)?;
    ReceivedDocument::read(&text)?.check(&euvac(EUVAC_BUNDLE)?, &euvac(EUVAC_COMPOSITION)?)?;
    Ok(())
}

#[test]
fn a_history_with_no_immunisation_is_refused() -> Result<(), Box<dyn Error>> {
    let mut document = Document::of(
        &VACCINATION_HISTORY_FORM,
        BASE,
        String::from("urn:uuid:4f5c1d1e-0000-4000-8000-000000002169"),
        String::from("2026-10-06T10:00:00Z"),
        String::from("Vaccination history"),
    );
    document.with_patient(patient())?;
    let slot = EUVAC_SLOTS.first().ok_or("the immunisations slot")?;
    document.with_section(Section::new(
        slot,
        vec![String::from("No vaccine recorded.")],
    ))?;
    assert!(matches!(
        document.into_bundle(),
        Err(DocumentError::Unentered {
            entry: "immunisation",
            slice: "immunisations"
        })
    ));
    Ok(())
}

#[test]
fn a_history_with_no_legal_authentication_is_refused() -> Result<(), Box<dyn Error>> {
    let mut document = Document::of(
        &VACCINATION_HISTORY_FORM,
        BASE,
        String::from("urn:uuid:4f5c1d1e-0000-4000-8000-000000002170"),
        String::from("2026-10-06T10:00:00Z"),
        String::from("Vaccination history"),
    );
    let subject = document.with_patient(patient())?;
    let answer = history()?.to_fhir_with(
        &vaccinated(Some(1)),
        &settings(),
        call(&subject, "Device/gateway"),
    )?;
    for mapped in document.with_mapped_composition(answer.bundle())? {
        document.with_section(mapped.into_section(vec![String::from("One synthetic vaccine.")]))?;
    }
    assert!(matches!(
        document.into_bundle(),
        Err(DocumentError::MissingMetadata {
            element: "legalAuthentication"
        })
    ));
    Ok(())
}

// NOTE: openEHR RM EHR IM, ACTION.ism_transition is mandatory: a dose that was not given would come
// in with a state nobody stated.
#[test]
fn a_received_history_is_refused_and_no_dose_loses_that_it_was_not_given()
-> Result<(), Box<dyn Error>> {
    let text = serde_json::to_string(&written(&vaccinated(Some(1)))?)?;
    let refused = history()?.to_openehr(&ReceivedDocument::read(&text)?, &settings());
    let Err(eehrxf::receive::openehr::ReceiveMappingError::Run { source }) = refused else {
        return Err(format!("the history is taken in: {refused:?}").into());
    };
    assert!(
        matches!(
            *source,
            fhirconnect::operations::error::OperationError::ReadOnly { .. }
        ),
        "{source}"
    );
    Ok(())
}
