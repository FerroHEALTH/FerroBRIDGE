// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one XML round trip of a small `Parameters` resource allocates, held
//! to a ceiling, so a key the codec looks up for every schema field or choice
//! variant cannot return unseen (#2608). The resource is the ITI-83 query a
//! PIX Consumer posts: one `sourceIdentifier` and two `targetSystem`s, each
//! a `valueString`, under `Parameters.parameter.value[x]` and its choice of
//! every datatype. Every ceiling is the measured value; a change that lowers
//! one lowers its ceiling. Joining each key on the stack took `to_xml` from 474
//! allocations to 57 and `from_xml` from 280 to 118, and keeping the path in one
//! buffer (#2618) took them to 46 and 110. No specification governs these
//! counts: our own design.

use fhir_types::codec::Value;
use fhir_types::xml::{from_xml, to_xml};

/// The allocations `to_xml` may make for the resource.
const ENCODE: u64 = 46;

/// The allocations `from_xml` may make for the resource's XML.
const DECODE: u64 = 110;

/// The resource, with synthetic identifiers under the OID arc 2.999 (ITU-T
/// X.660, examples).
const PARAMETERS: &str = r#"{"resourceType":"Parameters","parameter":[{"name":"sourceIdentifier","valueString":"urn:oid:2.999.1.2.3|H-000123"},{"name":"targetSystem","valueString":"urn:oid:2.999.4.5.6"},{"name":"targetSystem","valueString":"urn:oid:2.999.7.8.9"}]}"#;

#[test]
fn a_parameters_round_trip_stays_within_its_allocations() {
    let schemas = &fhir_types::r4::schema::SCHEMAS;
    let Value::Object(object) = serde_json::from_str(PARAMETERS).expect("the resource is JSON")
    else {
        panic!("the resource is an object");
    };
    let mut xml = String::new();
    let encode = allocation_counter::measure(|| {
        xml = to_xml(schemas, &object).expect("the resource has an XML form");
    });
    let mut back = None;
    let decode = allocation_counter::measure(|| {
        back = Some(from_xml(schemas, &xml).expect("the XML reads back"));
    });
    assert_eq!(back, Some(object), "the round trip gives the resource back");
    assert!(
        encode.count_total <= ENCODE && decode.count_total <= DECODE,
        "to_xml made {} allocations (ceiling {ENCODE}), from_xml {} (ceiling {DECODE})",
        encode.count_total,
        decode.count_total
    );
}
