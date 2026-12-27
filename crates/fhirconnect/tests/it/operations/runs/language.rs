// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The composition language: the language the mapped resource states wins
//! over the default the caller configured, and a tag the openEHR `languages`
//! code set has no code for is a refusal.

use core::error::Error;

use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::engine::traverse::defaults::language_code;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::run;
use fhirconnect::operations::run::Settings;

use crate::operations::DEVICE;
use crate::operations::NOW;
use crate::operations::SUBJECT_CONTEXT;
use crate::operations::SUBJECT_PROFILE;
use crate::operations::bundle;
use crate::operations::condition;
use crate::operations::program_set;
use crate::operations::settings;

/// Maps the synthetic `Condition` stating `language` under `settings` and
/// returns the composition's language code.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn mapped_language(
    language: Option<&str>,
    settings: &Settings,
) -> Result<Result<String, OperationError>, Box<dyn Error>> {
    let set = program_set(&[SUBJECT_CONTEXT])?;
    let mut resource = condition(SUBJECT_PROFILE)?;
    if let (Some(object), Some(tag)) = (resource.as_object_mut(), language) {
        object.insert(String::from("language"), serde_json::json!(tag));
    }
    let request = ToOpenehrRequest::new(bundle(vec![resource])?);
    let answer = match run::to_openehr(&set, &SCHEMAS, &Seams::default(), settings, &request) {
        Ok(answer) => answer,
        Err(error) => return Ok(Err(error)),
    };
    let built: serde_json::Value = serde_json::from_str(answer.composition())?;
    let code = built
        .pointer("/language/code_string")
        .and_then(serde_json::Value::as_str)
        .ok_or("the composition carries a language")?;
    assert_eq!(
        Some("ISO_639-1"),
        built
            .pointer("/language/terminology_id/value")
            .and_then(serde_json::Value::as_str),
        "{built}"
    );
    Ok(Ok(code.to_owned()))
}

#[test]
fn a_bcp_47_tag_takes_its_code_of_the_openehr_languages_code_set() {
    assert_eq!(Ok(String::from("en")), language_code("EN"));
    assert_eq!(Ok(String::from("nl-be")), language_code("nl-BE"));
    assert_eq!(Ok(String::from("cs")), language_code("cs-CZ"));
    assert_eq!(Ok(String::from("it")), language_code("it-IT"));
    let refused = language_code("tlh").expect_err("Klingon has no ISO 639-1 code");
    assert_eq!("tlh", refused.tag());
    assert!(language_code("").is_err());
}

#[test]
fn the_language_the_resource_states_wins_over_the_configured_default() -> Result<(), Box<dyn Error>>
{
    assert_eq!("cs", mapped_language(Some("cs-CZ"), &settings())??);
    assert_eq!("en", mapped_language(None, &settings())??);
    Ok(())
}

#[test]
fn a_resource_stating_its_language_needs_no_configured_default() -> Result<(), Box<dyn Error>> {
    let bare = Settings::new(DEVICE, NOW).with_defaults(Defaults::at(NOW).with_territory("NL"));
    assert_eq!("it", mapped_language(Some("it-IT"), &bare)??);
    let error = mapped_language(None, &bare)?.expect_err("no language is stated or set");
    let OperationError::Mapping { ref source, .. } = error else {
        return Err(format!("a mapping refusal: {error:?}").into());
    };
    assert!(
        matches!(
            **source,
            fhirconnect::engine::traverse::error::EngineError::UnsetCompositionAttribute {
                attribute: "language"
            }
        ),
        "{source:?}"
    );
    Ok(())
}

#[test]
fn a_language_the_code_set_has_no_code_for_is_refused() -> Result<(), Box<dyn Error>> {
    let error = mapped_language(Some("tlh"), &settings())?
        .expect_err("the composition cannot carry the stated language");
    assert!(
        matches!(error, OperationError::Language { ref source, .. } if source.tag() == "tlh"),
        "{error:?}"
    );
    assert_eq!("code-invalid", error.issue_type());
    Ok(())
}

#[test]
fn a_composition_with_no_territory_is_refused_naming_it() -> Result<(), Box<dyn Error>> {
    // RM Release-1.1.0 `COMPOSITION.territory` is mandatory and FHIR carries
    // none, so a run with no default and no mapping writing it is refused.
    let unplaced = Settings::new(DEVICE, NOW).with_defaults(Defaults::at(NOW).with_language("en"));
    let error = mapped_language(None, &unplaced)?.expect_err("no territory is set");
    let OperationError::Mapping { ref source, .. } = error else {
        return Err(format!("a mapping refusal: {error:?}").into());
    };
    assert!(
        matches!(
            **source,
            fhirconnect::engine::traverse::error::EngineError::UnsetCompositionAttribute {
                attribute: "territory"
            }
        ),
        "{source:?}"
    );
    Ok(())
}
