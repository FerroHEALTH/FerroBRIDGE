// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identifiers of a resource that only name the record it was read from.
//!
//! A prescription without a number of its own goes out with the `uid` of its
//! composition as `groupIdentifier`, and one of an order with a `uid` with that
//! as `identifier` ([`fhirconnect::engine::lens::uid`]). An update that brings
//! one back says nothing new, and to store it would make a number of the order
//! that nobody gave it. So it is taken out before the resource is mapped, as a
//! quote of the record is ([`super::quoted`]). No specification governs it: our
//! own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is read as the canonical JSON it is committed in"
)]

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::identifier::Identifier;
use fhirconnect::engine::lens::Lens as _;
use fhirconnect::engine::lens::uid::UidLens;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;

/// The elements that name a resource, or what several of them belong to.
const NAMING: [&str; 2] = ["identifier", "groupIdentifier"];

/// Whether `document` has an element [`take_out`] looks at.
pub(super) fn names(document: &Object) -> bool {
    NAMING.iter().any(|element| document.contains_key(*element))
}

/// Takes each identifier out of `body` that is the `uid` of the composition
/// `standing` or of its entry `item`, and returns whether there was one.
///
/// One that states anything beside it, or that the entry holds as a value of its
/// own, stays.
pub(super) fn take_out(
    body: &mut Object,
    (standing, item): (&serde_json::Value, &serde_json::Value),
) -> bool {
    let held = item.to_string();
    let own: Vec<(String, String)> = [standing, item]
        .into_iter()
        .filter_map(name_of)
        .filter(|(_, value)| !held.contains(value))
        .collect();
    let is_own = |identifier: &Value| {
        let member = |name: &str| identifier.get(name).and_then(Value::as_str);
        identifier.as_object().is_some_and(|all| all.len() == 2)
            && own.iter().any(|(system, value)| {
                member("system") == Some(system.as_str()) && member("value") == Some(value.as_str())
            })
    };
    let mut is_taken = false;
    for element in NAMING {
        let Some(stated) = body.get(element) else {
            continue;
        };
        let Some(several) = stated.as_array() else {
            if is_own(stated) {
                body.remove(element);
                is_taken = true;
            }
            continue;
        };
        let others: Vec<Value> = several
            .iter()
            .filter(|identifier| !is_own(identifier))
            .cloned()
            .collect();
        if others.len() == several.len() {
            continue;
        }
        is_taken = true;
        if others.is_empty() {
            body.remove(element);
        } else {
            body.insert(String::from(element), Value::Array(others));
        }
    }
    is_taken
}

/// Returns the system and the value of the identifier the `uid` of `node` goes
/// out as.
///
/// A node with none, or with one that has no form in FHIR, was given to no
/// reader under it, so nothing brings it back.
fn name_of(node: &serde_json::Value) -> Option<(String, String)> {
    // NOTE: no specification governs this: our own design; a `uid` that does not read went out
    // to nobody, so it is absent here and no defect of the update.
    let uid: UidBasedId = openehr_its::json::from_canonical_value(node.get("uid")?).ok()?;
    let Identifier { system, value, .. } = UidLens.get(&uid).ok()?;
    Some((system?.value?, value?.value?))
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;
    use serde_json::json;

    use super::take_out;

    /// The versioned object of the composition.
    const COMPOSITION: &str = "8849182c-82ad-4088-a07f-48ead4180515";

    /// The `uid` of its entry.
    const ENTRY: &str = "0b7d5c3e-0000-4000-8000-000000000002";

    /// Returns what stays of `sent` over an entry that holds `number`, `None` when
    /// all of it does.
    fn left(sent: serde_json::Value, number: Option<&str>) -> Option<Value> {
        let standing = json!({ "uid": {
            "_type": "OBJECT_VERSION_ID", "value": format!("{COMPOSITION}::synthetic.test::3")
        } });
        let item = json!({
            "uid": { "_type": "HIER_OBJECT_ID", "value": ENTRY },
            "protocol": { "id": number }
        });
        let mut body = Value::from_serde_json(sent)
            .as_object()
            .cloned()
            .expect("a resource");
        take_out(&mut body, (&standing, &item)).then_some(Value::Object(body))
    }

    /// The identifier `uid` goes out as.
    fn name(uid: &str) -> serde_json::Value {
        json!({ "system": "urn:ietf:rfc:3986", "value": format!("urn:uuid:{uid}") })
    }

    #[test]
    fn the_name_of_the_record_itself_is_taken_out_and_no_other() {
        let number = json!({ "system": "http://example.org/fhir/sid/orders", "value": "SYN-1" });
        let sent = json!({
            "identifier": [number, name(ENTRY)], "groupIdentifier": name(COMPOSITION)
        });
        let kept = Value::from_serde_json(json!({ "identifier": [number] }));
        assert_eq!(Some(kept), left(sent, None));
        let another = json!({ "groupIdentifier": name("5f0c2a9e-0000-4000-8000-000000000001") });
        assert_eq!(None, left(another, None), "another composition's");
    }

    #[test]
    fn a_name_the_record_holds_or_that_says_more_stays() {
        let held = format!("urn:uuid:{ENTRY}");
        assert_eq!(
            None,
            left(json!({ "identifier": [name(ENTRY)] }), Some(&held))
        );
        let mut more = name(COMPOSITION);
        more["use"] = json!("official");
        assert_eq!(None, left(json!({ "groupIdentifier": more }), None));
    }
}
