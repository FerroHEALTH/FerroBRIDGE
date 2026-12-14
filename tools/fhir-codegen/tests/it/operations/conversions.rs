// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The generated `Parameters` conversions: exact to the declared set.

use fhir_types::operation::ParametersError;
use fhir_types::r4b::coding::Coding;
use fhir_types::r4b::operations::code_system_lookup::{
    CodeSystemLookupResponse, CodeSystemLookupResponseDesignation, CodeSystemLookupResponseProperty,
};
use fhir_types::r4b::operations::code_system_validate_code::CodeSystemValidateCodeRequest;
use fhir_types::r4b::parameters::{Parameters, ParametersParameter, ParametersParameterValue};

fn param(name: &str, value: ParametersParameterValue) -> ParametersParameter {
    ParametersParameter {
        name: name.into(),
        value: Some(value),
        ..Default::default()
    }
}

#[test]
fn a_lookup_response_round_trips_through_parameters() {
    let response = CodeSystemLookupResponse {
        name: "SNOMED CT".into(),
        version: Some("http://snomed.info/sct/900000000000207008/version/20260101".into()),
        display: "Heart".into(),
        designation: vec![CodeSystemLookupResponseDesignation {
            extension: Vec::new(),
            language: Some("nl".into()),
            r#use: Some(Coding {
                system: Some("http://snomed.info/sct".into()),
                code: Some("900000000000013009".into()),
                ..Default::default()
            }),
            value: "Hart".into(),
        }],
        property: vec![CodeSystemLookupResponseProperty {
            extension: Vec::new(),
            code: "inactive".into(),
            value: Some(ParametersParameterValue::Boolean(false.into())),
            description: None,
            subproperty: Vec::new(),
            designation: Vec::new(),
        }],
        code: None,
        system: None,
        r#abstract: None,
        used_supplement: Vec::new(),
        warning: vec!["The display is in English: WHO publishes no translation in zxx".into()],
    };
    let parameters = response.clone().into_parameters();
    let names: Vec<&str> = parameters
        .parameter
        .iter()
        .filter_map(|p| p.name.value.as_deref())
        .collect();
    assert_eq!(
        names,
        [
            "name",
            "version",
            "display",
            "designation",
            "property",
            "warning"
        ]
    );
    assert_eq!(
        parameters.parameter[3].part.len(),
        3,
        "language, use, value"
    );
    let back = CodeSystemLookupResponse::from_parameters(&parameters).expect("reads back");
    assert_eq!(back, response);
}

#[test]
fn r4b_validate_code_refuses_the_undeclared_system_parameter() {
    // The R4B definition declares `url`, not `system`, although its prose
    // says "code+system": strict means exactly the declared set.
    let parameters = Parameters {
        parameter: vec![
            param(
                "system",
                ParametersParameterValue::Uri("http://snomed.info/sct".into()),
            ),
            param("code", ParametersParameterValue::Code("80146002".into())),
        ],
        ..Default::default()
    };
    assert_eq!(
        CodeSystemValidateCodeRequest::from_parameters(&parameters),
        Err(ParametersError::Undeclared {
            operation: "CodeSystem/$validate-code",
            name: String::from("system"),
        })
    );
}

#[test]
fn repeated_missing_unnamed_and_wrongly_typed_parameters_are_refused() {
    let twice = Parameters {
        parameter: vec![
            param("code", ParametersParameterValue::Code("1".into())),
            param("code", ParametersParameterValue::Code("2".into())),
        ],
        ..Default::default()
    };
    assert_eq!(
        CodeSystemValidateCodeRequest::from_parameters(&twice),
        Err(ParametersError::Repeated {
            operation: "CodeSystem/$validate-code",
            name: "code",
        })
    );
    let missing = Parameters {
        parameter: vec![param(
            "display",
            ParametersParameterValue::String("Heart".into()),
        )],
        ..Default::default()
    };
    assert_eq!(
        CodeSystemLookupResponse::from_parameters(&missing),
        Err(ParametersError::Missing {
            operation: "CodeSystem/$lookup",
            name: "name",
        })
    );
    let unnamed = Parameters {
        parameter: vec![ParametersParameter::default()],
        ..Default::default()
    };
    assert_eq!(
        CodeSystemValidateCodeRequest::from_parameters(&unnamed),
        Err(ParametersError::Unnamed {
            operation: "CodeSystem/$validate-code",
        })
    );
    let wrong = Parameters {
        parameter: vec![param(
            "code",
            ParametersParameterValue::Boolean(true.into()),
        )],
        ..Default::default()
    };
    assert_eq!(
        CodeSystemValidateCodeRequest::from_parameters(&wrong),
        Err(ParametersError::WrongType {
            operation: "CodeSystem/$validate-code",
            name: "code",
            expected: "Code",
        })
    );
    let valueless = Parameters {
        parameter: vec![ParametersParameter {
            name: "code".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(
        CodeSystemValidateCodeRequest::from_parameters(&valueless),
        Err(ParametersError::MissingValue {
            operation: "CodeSystem/$validate-code",
            name: "code",
        })
    );
}

#[test]
fn a_part_error_names_the_dotted_path() {
    let parameters = Parameters {
        parameter: vec![
            param("name", ParametersParameterValue::String("x".into())),
            param("display", ParametersParameterValue::String("y".into())),
            ParametersParameter {
                name: "designation".into(),
                part: vec![param(
                    "colour",
                    ParametersParameterValue::String("red".into()),
                )],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert_eq!(
        CodeSystemLookupResponse::from_parameters(&parameters),
        Err(ParametersError::Undeclared {
            operation: "CodeSystem/$lookup",
            name: String::from("designation.colour"),
        })
    );
}

/// A `$lookup` answer whose designation carries the
/// `structuredefinition-standards-status` extension on its parameter, the
/// marker the terminology ecosystem IG puts on an inactive designation.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn withdrawn_designation() -> serde_json::Value {
    serde_json::json!({
        "resourceType": "Parameters",
        "parameter": [
            { "name": "name", "valueString": "SNOMED CT" },
            { "name": "display", "valueString": "Heart" },
            {
                "name": "designation",
                "extension": [{
                    "url": "http://hl7.org/fhir/StructureDefinition/structuredefinition-standards-status",
                    "valueCode": "withdrawn"
                }],
                "part": [
                    { "name": "language", "valueCode": "nl" },
                    { "name": "value", "valueString": "Hart" }
                ]
            }
        ]
    })
}

macro_rules! designation_extension_round_trips {
    ($test:ident, $version:ident) => {
        #[test]
        fn $test() {
            use fhir_types::$version::extension::ExtensionValue;
            use fhir_types::$version::operations::code_system_lookup::CodeSystemLookupResponse;
            use fhir_types::$version::parameters::Parameters;

            let wire = withdrawn_designation();
            let parameters: Parameters = serde_json::from_value(wire.clone()).expect("decodes");
            let response = CodeSystemLookupResponse::from_parameters(&parameters).expect("reads");
            let designation = &response.designation[0];
            assert_eq!(designation.extension.len(), 1);
            assert_eq!(
                designation.extension[0].url,
                "http://hl7.org/fhir/StructureDefinition/structuredefinition-standards-status"
            );
            assert!(matches!(
                &designation.extension[0].value,
                Some(ExtensionValue::Code(code)) if code.value.as_deref() == Some("withdrawn")
            ));
            assert_eq!(designation.value.value.as_deref(), Some("Hart"));

            let written = serde_json::to_value(response.into_parameters()).expect("encodes");
            assert_eq!(written, wire);
        }
    };
}

designation_extension_round_trips!(a_designation_extension_round_trips_on_r4, r4);
designation_extension_round_trips!(a_designation_extension_round_trips_on_r4b, r4b);
designation_extension_round_trips!(a_designation_extension_round_trips_on_r5, r5);

/// A synthetic `$lookup` answer in the shapes the tx-ecosystem IG's ICD-11 page
/// gives (`icd-11.md` at 9c2bbce): a `postcoordination` property whose `value`
/// subproperty names a cluster member and carries the member's own
/// `postcoordination` subproperty, with no value, holding its axis, and a
/// `source` property with a designation. Every id is invented.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn icd_11_shapes() -> serde_json::Value {
    let coding = |system: &str, code: &str| serde_json::json!({ "system": system, "code": code });
    serde_json::json!({
        "resourceType": "Parameters",
        "parameter": [
            { "name": "name", "valueString": "Synthetic" },
            { "name": "display", "valueString": "Synthetic root" },
            {
                "name": "property",
                "part": [
                    { "name": "code", "valueCode": "postcoordination" },
                    {
                        "name": "subproperty",
                        "part": [
                            { "name": "code", "valueCode": "value" },
                            { "name": "value", "valueCoding": coding("http://example.org/cs", "member-1") },
                            {
                                "name": "subproperty",
                                "part": [
                                    { "name": "code", "valueCode": "postcoordination" },
                                    {
                                        "name": "subproperty",
                                        "part": [
                                            { "name": "code", "valueCode": "axis" },
                                            { "name": "value", "valueCoding": coding("http://example.org/schema", "axis-1") }
                                        ]
                                    }
                                ]
                            }
                        ]
                    }
                ]
            },
            {
                "name": "property",
                "part": [
                    { "name": "code", "valueCode": "source" },
                    { "name": "value", "valueCoding": coding("http://example.org/entity", "entity-1") },
                    {
                        "name": "designation",
                        "part": [
                            { "name": "language", "valueCode": "en" },
                            { "name": "use", "valueCoding": coding("http://example.org/use", "title") },
                            { "name": "value", "valueString": "Synthetic entity" }
                        ]
                    }
                ]
            }
        ]
    })
}

macro_rules! icd_11_shapes_round_trip {
    ($test:ident, $version:ident) => {
        #[test]
        fn $test() {
            use fhir_types::$version::operations::code_system_lookup::CodeSystemLookupResponse;
            use fhir_types::$version::parameters::Parameters;

            let wire = icd_11_shapes();
            let parameters: Parameters = serde_json::from_value(wire.clone()).expect("decodes");
            let response = CodeSystemLookupResponse::from_parameters(&parameters).expect("reads");
            let member = &response.property[0].subproperty[0];
            let own = &member.subproperty[0];
            assert!(
                own.value.is_none(),
                "a postcoordination subproperty carries no value"
            );
            assert_eq!(own.subproperty.len(), 1, "the member's axis, a third level");
            assert_eq!(own.subproperty[0].code.value.as_deref(), Some("axis"));
            let designation = &response.property[1].designation[0];
            assert_eq!(
                designation
                    .language
                    .as_ref()
                    .and_then(|c| c.value.as_deref()),
                Some("en")
            );
            assert_eq!(designation.value.value.as_deref(), Some("Synthetic entity"));

            let written = serde_json::to_value(response.into_parameters()).expect("encodes");
            assert_eq!(written, wire);
        }
    };
}

icd_11_shapes_round_trip!(the_icd_11_lookup_shapes_round_trip_on_r4, r4);
icd_11_shapes_round_trip!(the_icd_11_lookup_shapes_round_trip_on_r4b, r4b);
icd_11_shapes_round_trip!(the_icd_11_lookup_shapes_round_trip_on_r5, r5);
