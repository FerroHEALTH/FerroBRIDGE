// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the routes of an MLLP source may name: each sender by MSH-3 and MSH-4,
//! once, bound to what its connection proves.
//!
//! HL7 v2.5.1 §2.15.9.4 makes MSH-4 optional, so a route can leave the facility
//! out and then takes the sender that leaves the field empty, and no other.

use std::collections::BTreeSet;

use super::document::{Invalid, Route};

/// The sending facility of a route whose sender leaves MSH-4 empty: what
/// [`crate::hl7v2::route_of`] reads of an empty field. A document leaves the
/// facility out and never writes this.
pub(super) const NO_FACILITY: &str = "^^";

/// Refuses the routes of `value`, an MLLP document as it is written, that spell an
/// empty MSH-3 or MSH-4 as the wire does.
///
/// A source stored before this was refused is still served.
///
/// # Errors
/// Returns [`Invalid`] for the first such route.
pub(super) fn spelled_empty(value: &serde_json::Value) -> Result<(), Invalid> {
    let routes = value.get("routes").and_then(serde_json::Value::as_array);
    for route in routes.into_iter().flatten() {
        for key in ["sending_application", "sending_facility"] {
            if route.get(key).and_then(serde_json::Value::as_str) == Some(NO_FACILITY) {
                return Err(Invalid(format!(
                    "{key} is {NO_FACILITY}, which names nobody: leave sending_facility out for a sender with an empty MSH-4"
                )));
            }
        }
    }
    Ok(())
}

/// Refuses an MLLP source without routes, a route without a sender, one bound
/// to neither a certificate subject nor a network, and a sender routed twice.
pub(super) fn check(routes: &[Route]) -> Result<(), Invalid> {
    if routes.is_empty() {
        return Err(Invalid(String::from(
            "an MLLP source names at least one route",
        )));
    }
    let mut seen = BTreeSet::new();
    for route in routes {
        if route.sending_application.is_empty() || route.sending_facility.is_empty() {
            return Err(Invalid(String::from(
                "a route names its sending application and its facility, and leaves sending_facility out for a sender with an empty MSH-4",
            )));
        }
        if route.proofs.is_empty() {
            return Err(Invalid(format!(
                "the route {}^{} is bound to no certificate subject and no network",
                route.sending_application, route.sending_facility
            )));
        }
        if !seen.insert((
            route.sending_application.as_str(),
            route.sending_facility.as_str(),
        )) {
            return Err(Invalid(format!(
                "the route {}^{} is named twice",
                route.sending_application, route.sending_facility
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::sources::Kind;
    use serde_json::json;

    use super::spelled_empty;
    use crate::sources::document::Document;

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_route_leaves_out_the_facility_of_a_sender_that_names_none() {
        let read = |route: serde_json::Value| {
            let value = json!({ "routes": [route] });
            Document::read(Kind::Mllp, &value).map(|document| (value, document))
        };
        let networks = json!(["10.0.0.1/32"]);
        let (value, document) =
            read(json!({"sending_application": "ANALYSER", "source_cidrs": networks}))
                .expect("a route without a facility");
        let taken =
            crate::hl7v2::route_of(b"MSH|^~\\&|ANALYSER||EHR|NORTH|2026||ORU^R01|1|P|2.4\r");
        let route = document.routes().first().expect("the route");
        let of_route = (
            route.sending_application.clone(),
            route.sending_facility.clone(),
        );
        assert_eq!(Some(of_route), taken, "an empty MSH-4 is this route's");
        assert!(spelled_empty(&value).is_ok());

        let blank =
            json!({"sending_application": "A", "sending_facility": "", "source_cidrs": networks});
        assert!(read(blank).is_err(), "an empty name is no facility");
        for (application, facility) in [("A", "^^"), ("^^", "F")] {
            let route = json!({"sending_application": application, "sending_facility": facility,
                "source_cidrs": networks});
            let (value, _) = read(route).expect("a stored source is still served");
            assert!(spelled_empty(&value).is_err(), "{application} {facility}");
        }
    }
}
