// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What becomes of a message when something of it has no status that can be read.
//!
//! FHIR R4 has no order and no appointment without its status, so one whose code has
//! no translation is not in the Bundle. Where the message was sent for it, nothing of
//! the message is stored and the sender hears at which field. Beside something else,
//! such as a result, the rest is stored and the field is named. A visit is never left
//! out for its class (`super::visit::encounter`). No specification governs the
//! choice: our own design.

use ferrobridge_hl7v2::map::Outcome;
use ferrobridge_hl7v2::parse::{Location, Message};

use crate::hl7v2::origin;

/// The places of the codes for want of which something is not stored.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Uncoded {
    /// Those of what the message was sent for, which refuse it.
    pub(super) refused: Vec<Location>,
    /// Those of what stands beside it, which are named.
    pub(super) told: Vec<Location>,
}

/// Returns the codes in `outcomes`, those of the run over `message`, that something a
/// mapping `takes` is left out for.
///
/// What no mapping takes is not stored with a status either, so its code says nothing
/// to the sender. A result is named by its own line.
pub(super) fn of(message: &Message, outcomes: &[Outcome], takes: impl Fn(&str) -> bool) -> Uncoded {
    let mut found = Uncoded::default();
    let is_order = origin::is_order(message);
    for outcome in outcomes {
        let Outcome::ResourceUncoded { at, resource, .. } = outcome else {
            continue;
        };
        if resource == "Observation" || !takes(resource) {
            continue;
        }
        let places = if is_order || resource == "Appointment" {
            &mut found.refused
        } else {
            &mut found.told
        };
        if !places.contains(at) {
            places.push(at.clone());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::{Outcome, RowRef};
    use ferrobridge_hl7v2::parse::Location;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{Uncoded, of};

    /// What a message of `kind` does with a `resource` left out for the code at `at`.
    fn found(kind: &str, resource: &str, at: &Location) -> Uncoded {
        let text = format!("MSH|^~\\&|APP|NORTHLAB|||20260925090000||{kind}|M-1|P|2.5.1\r");
        let message = lex(&text, Charset::Ascii).expect("a message").message;
        let outcome = Outcome::ResourceUncoded {
            at: at.clone(),
            row: RowRef {
                map: "synthetic",
                source: "ORC-1",
                target: "status",
            },
            resource: resource.to_owned(),
            full_url: String::from("urn:uuid:synthetic"),
        };
        of(&message, &[outcome.clone(), outcome], |kind| {
            kind != "MedicationRequest"
        })
    }

    #[test]
    fn what_a_message_was_sent_for_refuses_it_and_what_stands_beside_is_told() {
        let order = Location::segment("ORC", 2).with_field(1);
        let appointment = Location::segment("SCH", 1).with_field(25);
        for (kind, resource, at) in [
            ("ORM^O01", "ServiceRequest", &order),
            ("OML^O21", "ServiceRequest", &order),
            ("SIU^S12", "Appointment", &appointment),
        ] {
            let refused = Uncoded {
                refused: vec![at.clone()],
                told: Vec::new(),
            };
            assert_eq!(refused, found(kind, resource, at), "{kind}");
        }
        let told = Uncoded {
            refused: Vec::new(),
            told: vec![order.clone()],
        };
        assert_eq!(told, found("ORU^R01", "ServiceRequest", &order));
    }

    #[test]
    fn what_no_mapping_takes_and_a_result_named_by_its_line_are_passed_over() {
        let order = Location::segment("ORC", 1).with_field(1);
        for resource in ["MedicationRequest", "Observation"] {
            assert_eq!(Uncoded::default(), found("ORM^O01", resource, &order));
        }
    }
}
