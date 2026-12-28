// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory report that came in over HL7 v2, read back as FHIR through the
//! shipped set (#3079): what a reader needs of each result comes back.
//!
//! Every number and result is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeSet;
use std::error::Error;

use base64::Engine as _;
use serde_json::{Value, json};

use super::hl7v2_laboratory::{PROJECT, TEMPLATES, bundle, quantity, result, stored};
use super::laboratory::{run_to_fhir, to_fhir_in};

/// The Observations of the report `results` make, stored and read back.
fn read_back(results: &[Value]) -> Result<Vec<Value>, Box<dyn Error>> {
    observations_of(&stored(&bundle(results, json!({}), &[]))?)
}

/// The Observations a FHIR read of the report `composition` gives.
pub(crate) fn observations_of(composition: &Value) -> Result<Vec<Value>, Box<dyn Error>> {
    Ok(answered(composition)?
        .into_iter()
        .filter(|resource| resource["resourceType"] == "Observation")
        .collect())
}

/// The resources `composition` is read back as.
pub(crate) fn answered(composition: &Value) -> Result<Vec<Value>, Box<dyn Error>> {
    let answer = to_fhir_in(
        (PROJECT, TEMPLATES, "ferrobridge_laboratory_report.opt"),
        "ferrobridge_hl7v2_laboratory.context",
        composition,
    )?
    .map_err(|error| ferrohealth_server::run::chain(&error))?;
    let answer =
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?;
    Ok(answer["entry"]
        .as_array()
        .ok_or("the answer has entries")?
        .iter()
        .map(|entry| entry["resource"].clone())
        .collect())
}

#[test]
fn a_composition_maps_to_its_report_when_the_whole_set_is_loaded() -> Result<(), Box<dyn Error>> {
    // The set has a context for a single result too, which the report encloses (#3090).
    let programs =
        ferrobridge_server::mappings::load(&ferrobridge_server::config::MappingSettings {
            directory: PROJECT.into(),
            templates: TEMPLATES.into(),
        })?;
    assert_eq!(2, programs.programs().len(), "the report and the result");
    let more = json!({"valueQuantity": quantity(5.4, "mmol/L")});
    let stored = stored(&bundle(
        &[result("2339-0", "Glucose", more)],
        json!({}),
        &[],
    ))?;
    let answer =
        run_to_fhir(&programs, &stored)?.map_err(|error| ferrohealth_server::run::chain(&error))?;
    let answer =
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?;
    let of = |kind: &str| {
        answer["entry"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| entry["resource"]["resourceType"] == kind)
            .count()
    };
    assert_eq!(
        (1, 1),
        (of("DiagnosticReport"), of("Observation")),
        "{answer}"
    );
    Ok(())
}

#[test]
fn a_result_comes_back_with_its_value_range_flag_and_time() -> Result<(), Box<dyn Error>> {
    let observations = read_back(&[result(
        "2339-0",
        "Glucose",
        json!({"valueQuantity": quantity(5.4, "mmol/L"),
            "referenceRange": [{"text": "3.5-5.6",
                "low": quantity(3.5, "mmol/L"), "high": quantity(5.6, "mmol/L")}],
            "interpretation": [{"coding": [{"code": "N",
                "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
                "display": "Normal"}]}]}),
    )])?;
    let [one] = observations.as_slice() else {
        return Err(format!("{} results, not one", observations.len()).into());
    };
    for (path, wanted) in [
        ("/code/coding/0/code", json!("2339-0")),
        ("/code/coding/0/system", json!("http://loinc.org")),
        ("/status", json!("final")),
        ("/valueQuantity/value", json!(5.4)),
        ("/valueQuantity/unit", json!("mmol/L")),
        ("/referenceRange/0/low/value", json!(3.5)),
        ("/referenceRange/0/high/value", json!(5.6)),
        ("/referenceRange/0/high/unit", json!("mmol/L")),
        ("/interpretation/0/coding/0/code", json!("N")),
    ] {
        assert_eq!(Some(&wanted), one.pointer(path), "{path}: {one}");
    }
    Ok(())
}

#[test]
fn a_missing_result_comes_back_with_its_reason() -> Result<(), Box<dyn Error>> {
    let reason = "http://terminology.hl7.org/CodeSystem/data-absent-reason";
    let observations = read_back(&[result(
        "2339-0",
        "Glucose",
        json!({"dataAbsentReason": {"coding": [{"system": reason, "code": "error"}]}}),
    )])?;
    let [one] = observations.as_slice() else {
        return Err(format!("{} results, not one", observations.len()).into());
    };
    assert_eq!(
        json!([{"system": reason, "code": "error"}]),
        one["dataAbsentReason"]["coding"],
        "{one}"
    );
    assert!(
        one.get("referenceRange").is_none(),
        "no range is made up: {one}"
    );
    Ok(())
}

/// One kind of value a result can have: its name, what the result holds, and
/// what a reader finds at each pointer.
type Kind = (&'static str, Value, Vec<(&'static str, Value)>);

/// Every kind of value a result of the set can have.
fn kinds() -> Vec<Kind> {
    let mut bounded = quantity(5.0, "mg/L");
    bounded["comparator"] = json!("<");
    let ratio = |numerator: Value| json!({"valueRatio": {"numerator": numerator, "denominator": {"value": 128}}});
    let positive = json!({"coding": [{"system": "http://snomed.info/sct", "code": "10828004",
        "display": "Positive"}]});
    vec![
        (
            "a number",
            json!({"valueQuantity": quantity(5.4, "mmol/L")}),
            vec![
                ("/valueQuantity/value", json!(5.4)),
                ("/valueQuantity/unit", json!("mmol/L")),
            ],
        ),
        (
            "a bound",
            json!({"valueQuantity": bounded}),
            vec![
                ("/valueQuantity/value", json!(5.0)),
                ("/valueQuantity/comparator", json!("<")),
            ],
        ),
        (
            "a text",
            json!({"valueString": "No growth"}),
            vec![("/valueString", json!("No growth"))],
        ),
        (
            "a code",
            json!({"valueCodeableConcept": positive}),
            vec![
                ("/valueCodeableConcept/coding/0/code", json!("10828004")),
                (
                    "/valueCodeableConcept/coding/0/system",
                    json!("http://snomed.info/sct"),
                ),
            ],
        ),
        (
            "a titre",
            ratio(json!({"value": 1})),
            vec![
                ("/valueRatio/numerator/value", json!(1.0)),
                ("/valueRatio/denominator/value", json!(128.0)),
            ],
        ),
        (
            "a titre below a bound",
            ratio(json!({"value": 1, "comparator": "<"})),
            vec![
                ("/valueRatio/numerator/value", json!(1.0)),
                ("/valueRatio/numerator/comparator", json!("<")),
                ("/valueRatio/denominator/value", json!(128.0)),
            ],
        ),
        (
            "a range",
            json!({"valueRange": {"low": quantity(2.0, "mmol/L"), "high": quantity(4.0, "mmol/L")}}),
            vec![
                ("/valueRange/low/value", json!(2.0)),
                ("/valueRange/high/value", json!(4.0)),
            ],
        ),
        (
            "a moment",
            json!({"valueDateTime": "2026-09-29T07:00:00+02:00"}),
            vec![("/valueDateTime", json!("2026-09-29T07:00:00+02:00"))],
        ),
        (
            "a time of the day",
            json!({"valueTime": "07:30:00"}),
            vec![("/valueTime", json!("07:30:00"))],
        ),
        (
            "an absent value",
            json!({"dataAbsentReason": {"coding": [{"code": "error",
                "system": "http://terminology.hl7.org/CodeSystem/data-absent-reason"}]}}),
            vec![("/dataAbsentReason/coding/0/code", json!("error"))],
        ),
    ]
}

/// What `found` holds otherwise than `wanted`, a number compared as a number.
fn differs(found: &Value, wanted: &[(&'static str, Value)]) -> Vec<String> {
    wanted
        .iter()
        .filter(|(path, value)| {
            let held = found.pointer(path);
            let same = match value.as_f64() {
                Some(number) => held.and_then(Value::as_f64) == Some(number),
                None => held == Some(value),
            };
            !same
        })
        .map(|(path, value)| format!("{path} is not {value}: {found}"))
        .collect()
}

#[test]
fn every_kind_of_value_comes_back_with_its_time_and_category() {
    // R4 Observation: a client that reads one result on its own sees when it was measured and that
    // it is a laboratory result.
    let own = [
        ("/effectiveDateTime", json!("2026-09-30T08:15:00+02:00")),
        ("/category/0/coding/0/code", json!("laboratory")),
        (
            "/category/0/coding/0/system",
            json!("http://terminology.hl7.org/CodeSystem/observation-category"),
        ),
        ("/code/coding/0/code", json!("2339-0")),
        ("/status", json!("final")),
    ];
    let mut wrong = Vec::new();
    for (kind, sent, wanted) in kinds() {
        match read_back(&[result("2339-0", "Synthetic", sent)]).as_deref() {
            Ok([one]) => wrong.extend(
                differs(one, &wanted)
                    .into_iter()
                    .chain(differs(one, &own))
                    .map(|what| format!("{kind}: {what}")),
            ),
            Ok(several) => wrong.push(format!("{kind}: {} results, not one", several.len())),
            Err(refused) => wrong.push(format!("{kind}: {refused}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_titre_stands_in_its_report_beside_the_other_results() -> Result<(), Box<dyn Error>> {
    let results: Vec<Value> = kinds()
        .into_iter()
        .map(|(kind, sent, _)| result("", kind, sent))
        .collect();
    let read = read_back(&results)?;
    let names: Vec<&str> = read
        .iter()
        .filter_map(|one| one["code"]["text"].as_str())
        .collect();
    let sent: Vec<&str> = kinds().iter().map(|(kind, _, _)| *kind).collect();
    assert_eq!(sent, names, "every result of the report comes back");
    Ok(())
}

// NOTE: openEHR RM data_types §DV_QUANTIFIED: magnitude_status is one of "=", "<", ">", "<=", ">=" and
// "~", and R4 quantity-comparator has the middle four alone.
#[test]
fn a_ratio_of_another_application_keeps_what_its_status_says() -> Result<(), Box<dyn Error>> {
    let titre = json!({"valueRatio": {"numerator": {"value": 1}, "denominator": {"value": 128}}});
    let composition = stored(&bundle(&[result("", "Titre", titre)], json!({}), &[]))?;
    let held = |status: &str| -> Result<Value, Box<dyn Error>> {
        let text = composition.to_string();
        let marked = text.replace(
            "\"_type\":\"DV_PROPORTION\"",
            &format!("\"_type\":\"DV_PROPORTION\",\"magnitude_status\":\"{status}\""),
        );
        assert_ne!(text, marked, "the composition holds the ratio");
        let read = observations_of(&serde_json::from_str(&marked)?)?;
        read.first()
            .cloned()
            .ok_or_else(|| "the result comes back".into())
    };
    let exact = held("=")?;
    assert_eq!(
        Vec::<String>::new(),
        differs(
            &exact,
            &[
                ("/valueRatio/numerator/value", json!(1.0)),
                ("/valueRatio/denominator/value", json!(128.0)),
            ]
        )
    );
    assert!(
        exact.pointer("/valueRatio/numerator/comparator").is_none(),
        "R4 has no comparator for a plain value: {exact}"
    );
    let several = observations_of(&serde_json::from_str(
        &stored(&bundle(
            &[result(
                "",
                "Titres",
                json!({"component": [
                    {"code": {"text": "Titres"}, "valueQuantity": quantity(5.1, "mmol/L")},
                    {"code": {"text": "Titres"}, "valueRatio":
                        {"numerator": {"value": 1}, "denominator": {"value": 128}}}]}),
            )],
            json!({}),
            &[],
        ))?
        .to_string()
        .replace(
            "\"_type\":\"DV_PROPORTION\"",
            "\"_type\":\"DV_PROPORTION\",\"magnitude_status\":\"~\"",
        ),
    )?)?;
    let one = several.first().ok_or("the result comes back")?;
    assert_eq!(
        Vec::<String>::new(),
        differs(
            one,
            &[
                (
                    "/component/1/dataAbsentReason/coding/0/code",
                    json!("unsupported")
                ),
                ("/component/0/valueQuantity/value", json!(5.1)),
            ]
        )
    );
    assert!(one.pointer("/component/1/valueRatio").is_none(), "{one}");
    assert!(
        one.pointer("/component/0/dataAbsentReason").is_none(),
        "the exact value beside it is not missing: {one}"
    );
    let approximate = held("~")?;
    assert!(
        approximate.get("valueRatio").is_none(),
        "an approximate titre is never an exact one: {approximate}"
    );
    assert_eq!(
        Vec::<String>::new(),
        differs(
            &approximate,
            &[("/dataAbsentReason/coding/0/code", json!("unsupported"))]
        )
    );
    Ok(())
}

/// A range the face reads from OBX-7: its words, and its limit in mmol/L where
/// it is a number, marked where the limit is outside the range.
fn range(words: &str, limit: Option<(&str, f64, bool)>) -> Value {
    let mut range = json!({"text": words});
    if let Some((side, number, included)) = limit {
        range[side] = quantity(number, "mmol/L");
        if !included {
            range["extension"] = json!([{
                "url": "https://ferrobridge.eu/fhir/StructureDefinition/limit-included",
                "valueBoolean": false}]);
        }
    }
    range
}

#[test]
fn a_range_in_words_comes_back_as_the_range_and_never_as_the_comment() -> Result<(), Box<dyn Error>>
{
    let remark = "Sample slightly haemolytic";
    let number = |range: Value| {
        json!({"valueQuantity": quantity(5.0, "mmol/L"), "referenceRange": [range],
            "note": [{"text": remark}]})
    };
    let mut wrong = Vec::new();
    for (sent, words, limit) in [
        (
            number(range("<5.0", Some(("high", 5.0, false)))),
            "<5.0",
            Some(("high", 5.0)),
        ),
        (
            number(range("<=5.0", Some(("high", 5.0, true)))),
            "<=5.0",
            Some(("high", 5.0)),
        ),
        (
            number(range(">60", Some(("low", 60.0, false)))),
            ">60",
            Some(("low", 60.0)),
        ),
        (number(range("see report", None)), "see report", None),
        (
            json!({"valueString": "4.85", "referenceRange": [range("3.5-5.0", None)],
                "note": [{"text": remark}]}),
            "3.5-5.0",
            None,
        ),
        (
            json!({"valueRatio": {"numerator": {"value": 1}, "denominator": {"value": 128}},
                "referenceRange": [range("<1:80", None)], "note": [{"text": remark}]}),
            "<1:80",
            None,
        ),
        (
            json!({"dataAbsentReason": {"coding": [{"code": "error",
                "system": "http://terminology.hl7.org/CodeSystem/data-absent-reason"}]},
                "referenceRange": [range("see report", None)], "note": [{"text": remark}]}),
            "see report",
            None,
        ),
    ] {
        let read = read_back(&[result("2339-0", "Synthetic", sent)])?;
        let one = read.first().ok_or("the result comes back")?;
        let mut wanted = vec![
            ("/referenceRange/0/text", json!(words)),
            ("/note/0/text", json!(remark)),
        ];
        match limit {
            Some(("high", number)) => wanted.push(("/referenceRange/0/high/value", json!(number))),
            Some((_, number)) => wanted.push(("/referenceRange/0/low/value", json!(number))),
            None => {}
        }
        wrong.extend(differs(one, &wanted));
        for (element, count) in [("referenceRange", 1), ("note", 1)] {
            if one[element].as_array().map(Vec::len) != Some(count) {
                wrong.push(format!("{words}: not one {element}: {one}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

#[test]
fn several_answers_come_back_as_the_components_they_were() -> Result<(), Box<dyn Error>> {
    let answer = |value: Value| {
        let mut component = json!({"code": {"coding": [{"system": "http://loinc.org",
            "code": "2339-0", "display": "Synthetic"}]}});
        if let (Some(component), Value::Object(value)) = (component.as_object_mut(), value) {
            component.extend(value);
        }
        component
    };
    let coded = |code: &str| {
        answer(
            json!({"valueCodeableConcept": {"coding": [{"system": "http://snomed.info/sct",
            "code": code, "display": "Synthetic answer"}]}}),
        )
    };
    let number = |value: f64| answer(json!({"valueQuantity": quantity(value, "mmol/L")}));
    let absent = answer(json!({"dataAbsentReason": {"coding": [{"code": "error",
        "system": "http://terminology.hl7.org/CodeSystem/data-absent-reason"}]}}));
    let mut wrong = Vec::new();
    for (name, answers, wanted) in [
        (
            "two codes",
            vec![coded("1111111"), coded("2222222")],
            vec![
                (
                    "/component/0/valueCodeableConcept/coding/0/code",
                    json!("1111111"),
                ),
                (
                    "/component/1/valueCodeableConcept/coding/0/code",
                    json!("2222222"),
                ),
                ("/component/0/code/coding/0/code", json!("2339-0")),
                ("/component/1/code/coding/0/code", json!("2339-0")),
            ],
        ),
        (
            "two numbers",
            vec![number(5.1), number(5.3)],
            vec![
                ("/component/0/valueQuantity/value", json!(5.1)),
                ("/component/0/valueQuantity/unit", json!("mmol/L")),
                ("/component/1/valueQuantity/value", json!(5.3)),
            ],
        ),
        (
            "one of two absent",
            vec![number(5.1), absent],
            vec![
                ("/component/0/valueQuantity/value", json!(5.1)),
                (
                    "/component/1/dataAbsentReason/coding/0/code",
                    json!("error"),
                ),
            ],
        ),
        (
            "a number beside a ratio",
            vec![
                number(5.1),
                answer(json!({"valueRatio":
                    {"numerator": {"value": 1}, "denominator": {"value": 128}}})),
                number(5.3),
            ],
            vec![
                ("/component/0/valueQuantity/value", json!(5.1)),
                ("/component/1/valueRatio/denominator/value", json!(128.0)),
                ("/component/2/valueQuantity/value", json!(5.3)),
            ],
        ),
        (
            "one alone",
            vec![number(5.1)],
            vec![("/component/0/valueQuantity/value", json!(5.1))],
        ),
    ] {
        let count = answers.len();
        let sent = json!({"component": answers, "referenceRange": [{"text": "see report"}]});
        let read = read_back(&[result("2339-0", "Synthetic", sent)])?;
        let one = read.first().ok_or("the result comes back")?;
        wrong.extend(
            differs(one, &wanted)
                .into_iter()
                .chain(differs(
                    one,
                    &[("/referenceRange/0/text", json!("see report"))],
                ))
                .map(|what| format!("{name}: {what}")),
        );
        if one["component"].as_array().map(Vec::len) != Some(count)
            || one
                .as_object()
                .is_some_and(|one| one.keys().any(|key| key.starts_with("value")))
        {
            wrong.push(format!("{name}: not {count} components alone: {one}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

// NOTE: FHIR R4 DiagnosticReport.presentedForm; versions.html names the extension of the result.
#[test]
fn a_file_among_results_comes_back_whole_with_its_type() -> Result<(), Box<dyn Error>> {
    // Every byte there is, so nothing that reads the data as a text passes.
    let bytes: Vec<u8> = (0..=u8::MAX).cycle().take(3000).collect();
    let file = json!({
        "contentType": "application/pdf",
        "data": base64::engine::general_purpose::STANDARD.encode(bytes),
        "title": "Laboratory report",
    });
    let read = answered(&stored(&bundle(
        &[
            result(
                "2339-0",
                "Glucose",
                json!({"valueQuantity": quantity(5.4, "mmol/L")}),
            ),
            result(
                "11502-2",
                "Laboratory report",
                json!({"extension": [{
                "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value",
                "valueAttachment": file}]}),
            ),
        ],
        json!({}),
        &[],
    ))?)?;
    let same = |found: &Value| {
        ["contentType", "data", "title"]
            .into_iter()
            .all(|member| found[member] == file[member])
    };
    let [report] = read
        .iter()
        .filter(|one| one["resourceType"] == "DiagnosticReport")
        .collect::<Vec<_>>()[..]
    else {
        return Err("one report".into());
    };
    let forms = report["presentedForm"].as_array().ok_or("a form")?;
    assert!(matches!(forms.as_slice(), [one] if same(one)), "{forms:?}");
    let files: Vec<(&Value, Vec<&Value>)> = read
        .iter()
        .filter(|one| one["resourceType"] == "Observation")
        .map(|one| {
            let extensions = one["extension"].as_array().into_iter().flatten();
            let files = extensions.map(|extension| &extension["valueAttachment"]);
            let code = &one["code"]["coding"][0]["code"];
            (code, files.filter(|file| file.is_object()).collect())
        })
        .collect();
    assert!(
        matches!(files.as_slice(), [(glucose, none), (named, one)]
            if *glucose == "2339-0" && none.is_empty()
                && *named == "11502-2" && matches!(one.as_slice(), [one] if same(one))),
        "{files:?}"
    );
    Ok(())
}

/// The report a result makes that is a file of the type `media`, read back with its result.
fn of_a_file(media: &str) -> Result<[Value; 2], Box<dyn Error>> {
    let file = json!({"contentType": media, "data": "JVBERi0xLjcKJSVFT0Y=", "title": "Curve"});
    let read = answered(&stored(&bundle(
        &[result(
            "2865-4",
            "Curve",
            json!({"extension": [{
            "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value",
            "valueAttachment": file}]}),
        )],
        json!({}),
        &[],
    ))?)?;
    let of = |kind: &str| {
        let mut found = read.iter().filter(|one| one["resourceType"] == kind);
        found.next().cloned().ok_or_else(|| format!("a {kind}"))
    };
    Ok([of("DiagnosticReport")?, of("Observation")?])
}

// NOTE: FHIR R4 DiagnosticReport.presentedForm: the "entire result as issued".
#[test]
fn an_image_of_one_test_is_no_form_of_the_whole_report() -> Result<(), Box<dyn Error>> {
    for (media, is_report) in [
        ("image/png", false),
        ("application/pdf", true),
        ("text/html", true),
    ] {
        let [report, result] = of_a_file(media)?;
        let form = report.pointer("/presentedForm/0/contentType");
        assert_eq!(is_report.then(|| json!(media)).as_ref(), form, "{report}");
        let extensions = result["extension"].as_array().into_iter().flatten();
        let mut files = extensions.filter_map(|one| one.pointer("/valueAttachment/contentType"));
        assert_eq!(Some(&json!(media)), files.next(), "{result}");
    }
    Ok(())
}

// Each order of the two, since the form is asked of each file and not of the first.
#[test]
fn a_pdf_beside_an_image_is_the_one_form_of_the_report() -> Result<(), Box<dyn Error>> {
    let file = |media: &str, code: &str| {
        let file = json!({"contentType": media, "data": "JVBERi0xLjcKJSVFT0Y=", "title": code});
        result(
            code,
            code,
            json!({"extension": [{
            "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value",
            "valueAttachment": file}]}),
        )
    };
    let pdf = || file("application/pdf", "11502-2");
    let image = || file("image/png", "2865-4");
    for (results, case) in [
        ([pdf(), image()], "the PDF first"),
        ([image(), pdf()], "the image first"),
    ] {
        let read = answered(&stored(&bundle(&results, json!({}), &[]))?)?;
        let mut reports = read
            .iter()
            .filter(|one| one["resourceType"] == "DiagnosticReport");
        let report = reports.next().ok_or("a report")?;
        let forms = report["presentedForm"].as_array().ok_or("a form")?;
        assert!(
            matches!(forms.as_slice(), [one]
                if one["contentType"] == "application/pdf" && one["title"] == "11502-2"),
            "{case}: {forms:?}"
        );
        let held: BTreeSet<(&str, &str)> = read
            .iter()
            .filter(|one| one["resourceType"] == "Observation")
            .filter_map(|one| {
                let code = one["code"]["coding"][0]["code"].as_str()?;
                let mut extensions = one["extension"].as_array()?.iter();
                let media = extensions.find_map(|one| one.pointer("/valueAttachment/contentType"));
                Some((code, media?.as_str()?))
            })
            .collect();
        let both = [("11502-2", "application/pdf"), ("2865-4", "image/png")];
        assert_eq!(BTreeSet::from(both), held, "{case}");
    }
    Ok(())
}

// An R4 reader that does not know the extension would find a final result without a value.
#[test]
fn a_result_that_is_a_file_says_why_it_shows_no_value() -> Result<(), Box<dyn Error>> {
    let [_, result] = of_a_file("image/png")?;
    assert_eq!(
        json!([{"system": "http://terminology.hl7.org/CodeSystem/data-absent-reason",
            "code": "unsupported"}]),
        result["dataAbsentReason"]["coding"],
        "{result}"
    );
    Ok(())
}

// The reason says that the file is no value of R4, and nothing of the record.
#[test]
fn a_file_that_comes_back_with_its_reason_is_stored_without_a_missing_value()
-> Result<(), Box<dyn Error>> {
    let mut file = json!({"extension": [{
        "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value",
        "valueAttachment": {"contentType": "application/pdf", "data": "JVBERi0xLjcKJSVFT0Y=",
            "title": "Report"}}]});
    let missing = |file: &Value| -> Result<usize, Box<dyn Error>> {
        let results = [result("11502-2", "Laboratory report", file.clone())];
        let composition = stored(&bundle(&results, json!({}), &[]))?;
        Ok(composition.to_string().matches("\"null_flavour\"").count())
    };
    let without = missing(&file)?;
    file["dataAbsentReason"] = json!({"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/data-absent-reason",
        "code": "unsupported"}]});
    assert_eq!(without, missing(&file)?);
    Ok(())
}

// Only a file takes the place of a value there: beside anything else the reason is the record's own.
#[test]
fn a_reason_beside_a_value_of_r5_that_is_no_file_is_stored() -> Result<(), Box<dyn Error>> {
    let reason = json!([{"system": "http://terminology.hl7.org/CodeSystem/data-absent-reason",
        "code": "error"}]);
    let observations = read_back(&[result(
        "2339-0",
        "Glucose",
        json!({"dataAbsentReason": {"coding": reason}, "extension": [{
            "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value",
            "valueString": "See the report"}]}),
    )])?;
    let [one] = observations.as_slice() else {
        return Err(format!("{} results, not one", observations.len()).into());
    };
    assert_eq!(reason, one["dataAbsentReason"]["coding"], "{one}");
    Ok(())
}

/// Gives each result in `composition` that is a quantity the value `held` instead, as another
/// application can store a bleeding time.
pub(crate) fn revalued(composition: &mut Value, held: &Value) {
    match composition {
        Value::Object(members) => {
            let is_quantity = members
                .get("value")
                .is_some_and(|value| value["_type"] == "DV_QUANTITY");
            if members.get("archetype_node_id") == Some(&json!("at0001")) && is_quantity {
                members.insert(String::from("value"), held.clone());
                return;
            }
            members
                .values_mut()
                .for_each(|member| revalued(member, held));
        }
        Value::Array(items) => items.iter_mut().for_each(|item| revalued(item, held)),
        _ => {}
    }
}

// NOTE: R4 `Observation.value[x]` has no `Duration`, and `obs-6` has a reason stand only where no
// value does.
#[test]
fn a_duration_goes_alone_with_its_reason_and_the_other_results_stay() -> Result<(), Box<dyn Error>>
{
    let minutes = |status: &str| json!({"_type": "DV_DURATION", "value": "PT4M30S", "magnitude_status": status});
    let texts = [
        (
            "=",
            "The record holds 4 minutes 30 seconds, which FHIR R4 has no form for here",
        ),
        (
            "<",
            "The record holds < 4 minutes 30 seconds, which FHIR R4 has no form for here",
        ),
    ];
    for (status, text) in texts {
        let mut composition = stored(&bundle(
            &[
                result(
                    "",
                    "Bleeding time",
                    json!({"valueQuantity": quantity(270.0, "s"), "referenceRange": [{"text": "2 to 9 min"}]}),
                ),
                result("", "Culture", json!({"valueString": "No growth"})),
            ],
            json!({}),
            &[],
        ))?;
        revalued(&mut composition, &minutes(status));
        let read = answered(&composition)?;
        let of = |name: &str| read.iter().find(|one| one["code"]["text"] == name);
        let bleeding = of("Bleeding time").ok_or("the result comes back")?;
        assert_eq!(
            Vec::<String>::new(),
            differs(
                bleeding,
                &[
                    ("/dataAbsentReason/coding/0/code", json!("unsupported")),
                    ("/dataAbsentReason/text", json!(text)),
                    ("/referenceRange/0/text", json!("2 to 9 min")),
                    ("/status", json!("final")),
                ]
            )
        );
        let has_value = bleeding
            .as_object()
            .is_some_and(|members| members.keys().any(|name| name.starts_with("value")));
        assert!(!has_value, "no other value is made of it: {bleeding}");
        let culture = of("Culture").ok_or("the other result comes back")?;
        assert_eq!(json!("No growth"), culture["valueString"], "{culture}");
        assert!(culture.get("dataAbsentReason").is_none(), "{culture}");
        let told = read
            .iter()
            .find(|one| one["resourceType"] == "OperationOutcome")
            .ok_or("the reader is told")?
            .to_string();
        assert!(told.contains("Observation.value"), "{told}");
        assert!(told.contains("at0001"), "{told}");
        assert!(
            !told.contains("4 minutes") && !told.contains("PT4M30S"),
            "what is told holds no value: {told}"
        );
    }
    Ok(())
}

#[test]
fn a_duration_among_several_answers_goes_alone_in_its_component() -> Result<(), Box<dyn Error>> {
    let mut composition = stored(&bundle(
        &[result(
            "",
            "Times",
            json!({"component": [
                {"code": {"text": "Times"}, "valueString": "Clotted"},
                {"code": {"text": "Times"}, "valueQuantity": quantity(270.0, "s")}]}),
        )],
        json!({}),
        &[],
    ))?;
    revalued(
        &mut composition,
        &json!({"_type": "DV_DURATION", "value": "PT4M30S"}),
    );
    let read = observations_of(&composition)?;
    let one = read.first().ok_or("the result comes back")?;
    assert_eq!(
        Vec::<String>::new(),
        differs(
            one,
            &[
                ("/component/0/valueString", json!("Clotted")),
                (
                    "/component/1/dataAbsentReason/coding/0/code",
                    json!("unsupported")
                ),
            ]
        )
    );
    assert!(
        one.pointer("/component/0/dataAbsentReason").is_none(),
        "{one}"
    );
    assert!(one.get("dataAbsentReason").is_none(), "{one}");
    Ok(())
}
