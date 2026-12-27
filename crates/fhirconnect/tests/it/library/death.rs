// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `deceasedFlag` and `deceasedDate`, the two forms of `Patient.deceased[x]` over
//! one death.

use core::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::MappingFunctions;

use super::element;
use super::held;
use super::refused_by;

/// The function of `deceasedBoolean`.
const FLAG: &str = "deceasedFlag";

/// The function of `deceasedDateTime`.
const DATE: &str = "deceasedDate";

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_date_goes_in_with_the_flag_and_comes_back_as_it_was_sent() -> Result<(), Box<dyn Error>> {
    for (sent, class) in [
        ("2026", "DV_DATE"),
        ("2026-12", "DV_DATE"),
        ("2026-12-01", "DV_DATE"),
        ("2026-12-01T10:30:00+01:00", "DV_DATE_TIME"),
    ] {
        let sent = element(serde_json::json!(sent));
        let ports = Library.to_openehr(DATE, &sent)?;
        let died = held(&ports, "items[id68]", "DV_BOOLEAN").ok_or("the flag is written")?;
        assert_eq!(serde_json::json!(true), died["value"]);
        assert!(held(&ports, "items[id69]", class).is_some(), "{sent:?}");
        assert_eq!(Some(sent), Library.to_fhir(DATE, &ports)?);
        assert_eq!(None, Library.to_fhir(FLAG, &ports)?, "one form comes out");
    }
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_flag_goes_in_and_comes_back_alone() -> Result<(), Box<dyn Error>> {
    for sent in [true, false] {
        let sent = element(serde_json::json!(sent));
        let ports = Library.to_openehr(FLAG, &sent)?;
        assert!(ports.get("items[id69]").is_none(), "no date is made up");
        assert_eq!(Some(sent), Library.to_fhir(FLAG, &ports)?);
        assert_eq!(None, Library.to_fhir(DATE, &ports)?);
    }
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn what_is_no_date_is_refused() {
    let error = Library
        .to_openehr(DATE, &element(serde_json::json!("last winter")))
        .expect_err("words are no dateTime");
    assert!(refused_by(&error, DATE), "{error}");
}
