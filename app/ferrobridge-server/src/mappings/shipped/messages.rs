// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped sets for the messages that come in over HL7 v2.
//!
//! A FHIRconnect context takes the resources that claim its profile, and the
//! v2-to-FHIR guide writes no profile, so each set is listed here with the
//! resource it takes and the profile that resource has to claim. No
//! specification governs which set a message goes to: our own design.

use std::collections::BTreeMap;

use crate::facade::programs::Programs;
use crate::mappings::shipped::Shipped;

/// What one set takes from a message.
struct Messages {
    /// The name of the set.
    set: &'static str,
    /// The resource type its context maps.
    resource_type: &'static str,
    /// The profile its context reads.
    profile: &'static str,
}

/// Every shipped set for HL7 v2 messages, in name order.
static MESSAGES: [Messages; 5] = [
    Messages {
        set: "hl7v2-allergy",
        resource_type: "AllergyIntolerance",
        profile: "http://hl7.eu/fhir/base/StructureDefinition/allergyIntolerance-eu-core",
    },
    Messages {
        set: "hl7v2-document",
        resource_type: "DocumentReference",
        profile: "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-document",
    },
    Messages {
        set: "hl7v2-laboratory",
        resource_type: "DiagnosticReport",
        profile: "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-report",
    },
    Messages {
        set: "hl7v2-vaccination",
        resource_type: "Immunization",
        profile: "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-vaccination",
    },
    Messages {
        set: "hl7v2-visit",
        resource_type: "Encounter",
        profile: crate::hl7v2::visit::stored::PROFILE,
    },
];

/// Returns the sets a bridge that takes HL7 v2 messages runs when its
/// configuration names no mapping, in name order.
pub fn sets() -> impl Iterator<Item = Shipped> {
    MESSAGES
        .iter()
        .filter_map(|messages| Shipped::named(messages.set))
}

/// Returns the profile each resource type claims for the shipped HL7 v2 sets
/// among `programs`, by resource type.
#[must_use]
pub fn profiles(programs: &Programs) -> BTreeMap<String, String> {
    MESSAGES
        .iter()
        .filter(|messages| {
            programs.loaded().iter().any(|loaded| {
                loaded.program().resource().as_str() == messages.resource_type
                    && loaded.program().profile().url().as_str() == messages.profile
            })
        })
        .map(|messages| {
            (
                messages.resource_type.to_owned(),
                messages.profile.to_owned(),
            )
        })
        .collect()
}
