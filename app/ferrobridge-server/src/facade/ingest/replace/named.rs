// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identifiers of a resource that only name the record it was read from.
//!
//! A prescription without a number of its own goes out with the `uid` of its
//! composition as `groupIdentifier`, and one of an order with a `uid` with that
//! as `identifier`, or as that of the order in [`BASED_ON`]
//! ([`fhirconnect::engine::lens::uid`]). An update that brings
//! one back says nothing new, and to store it would make a number of the order
//! that nobody gave it. So it is taken out before the resource is mapped, as a
//! quote of the record is ([`super::quoted`]).
//!
//! The number an order does have stands in [`BASED_ON`] too. An update that leaves it out takes
//! it out of the record, as R4 `update` replaces what is sent, and the answer names it
//! ([`left_out`]). No specification governs it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is read as the canonical JSON it is committed in"
)]

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::identifier::Identifier;
use fhirconnect::engine::lens::Lens as _;
use fhirconnect::engine::lens::uid::UidLens;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_mapping_core::composition::CanonicalComposition;

use super::Sent;
use crate::facade::engine::entry::Entry;
use crate::facade::programs::Loaded;

/// The elements that name a resource, or what several of them belong to.
const NAMING: [&str; 2] = ["identifier", "groupIdentifier"];

/// The element that names the order a medicine is of (R4 `MedicationStatement.basedOn`).
const BASED_ON: &str = "basedOn";

/// The type of a reference in [`BASED_ON`] whose identifier is the number of the order.
const ORDER: &str = "MedicationRequest";

/// Whether `document` has an element [`take_out`] looks at.
pub(super) fn names(document: &Object) -> bool {
    let mut elements = NAMING.iter().chain([&BASED_ON]);
    elements.any(|element| document.contains_key(*element))
}

/// The identifiers the `uid` of a composition and of its entry go out as, but for one that the
/// entry holds as a value of its own.
struct Own(Vec<(String, String)>);

impl Own {
    /// Returns those of the composition `standing` and of its entry `item`.
    fn of(standing: &serde_json::Value, item: &serde_json::Value) -> Self {
        let held = item.to_string();
        let names = [standing, item].into_iter().filter_map(name_of);
        Self(names.filter(|(_, value)| !held.contains(value)).collect())
    }

    /// Whether `identifier` is one of them and states nothing beside it.
    fn has(&self, identifier: &Value) -> bool {
        let member = |name: &str| identifier.get(name).and_then(Value::as_str);
        identifier.as_object().is_some_and(|all| all.len() == 2)
            && self.0.iter().any(|(system, value)| {
                member("system") == Some(system.as_str()) && member("value") == Some(value.as_str())
            })
    }
}

/// Returns the identifier of each order that `resource` names in [`BASED_ON`].
fn numbers(resource: &Value) -> impl Iterator<Item = &Value> {
    let orders = resource.get(BASED_ON).and_then(Value::as_array);
    let orders = orders.into_iter().flatten();
    orders
        .filter(|order| order.get("type").and_then(Value::as_str) == Some(ORDER))
        .filter_map(|order| order.get("identifier"))
}

/// Returns what is said when `sent`, an update by `program` of the entry `target` of
/// `standing`, names no order and `read`, what that entry alone reads as, gives the number of one.
/// When the update `is_another` medicine, that number is not one to send with it, and one that is
/// sent all the same is stored and told ([`Loss::OfAnother`]).
pub(super) fn left_out(
    program: &Loaded,
    (standing, target): (&CanonicalComposition, &Entry),
    read: Option<&Value>,
    (sent, is_another): (Sent<'_>, bool),
) -> Option<Warning> {
    let read = read?;
    let own = Own::of(standing.value(), target.item(standing)?);
    let value = |number: &Value| {
        let member = |name: &str| number.get(name)?.as_str().map(str::to_owned);
        (member("system"), member("value"))
    };
    let before = numbers(read).filter(|number| !own.has(number)).map(value);
    let before: Vec<_> = before.collect();
    let is_sent = numbers(sent.document).next().is_some();
    let is_old = numbers(sent.document).any(|number| before.contains(&value(number)));
    let about = String::from("number of the order");
    let loss = match (before.is_empty(), is_sent, is_another) {
        (true, _, _) | (_, true, false) => return None,
        (_, true, true) if is_old => Loss::OfAnother { about },
        (_, true, true) => return None,
        (_, false, true) => Loss::LeftBehind { about },
        (_, false, false) => Loss::LeftOut { about },
    };
    let kind = program.program().resource().as_str();
    let at = Location::default().with_fhir(format!("{kind}.{BASED_ON}"));
    Some(Warning::new(loss, at))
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
    let own = Own::of(standing, item);
    let mut is_taken = take_out_orders(body, &own);
    for element in NAMING {
        let Some(stated) = body.get(element) else {
            continue;
        };
        let Some(several) = stated.as_array() else {
            if own.has(stated) {
                body.remove(element);
                is_taken = true;
            }
            continue;
        };
        let others: Vec<Value> = several
            .iter()
            .filter(|identifier| !own.has(identifier))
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

/// Takes each identifier that `own` has out of the orders in [`BASED_ON`] of `body`, with a
/// reference that then says nothing but its type, and returns whether there was one.
fn take_out_orders(body: &mut Object, own: &Own) -> bool {
    let Some(orders) = body.get(BASED_ON).and_then(Value::as_array) else {
        return false;
    };
    let is_named = |order: &Value| order.get("identifier").is_some_and(|one| own.has(one));
    if !orders.iter().any(is_named) {
        return false;
    }
    let mut others = Vec::new();
    for order in orders {
        let mut order = order.clone();
        if is_named(&order)
            && let Value::Object(members) = &mut order
        {
            members.remove("identifier");
            if members.iter().all(|(name, _)| name == "type") {
                continue;
            }
        }
        others.push(order);
    }
    if others.is_empty() {
        body.remove(BASED_ON);
    } else {
        body.insert(String::from(BASED_ON), Value::Array(others));
    }
    true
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
    fn an_order_named_by_the_record_itself_is_taken_out_and_a_number_stays() {
        let order = |identifier| json!({ "type": "MedicationRequest", "identifier": identifier });
        let number = json!({ "system": "http://example.org/fhir/sid/orders", "value": "SYN-1" });
        let sent = json!({ "status": "active", "basedOn": [order(name(ENTRY))] });
        let kept = Value::from_serde_json(json!({ "status": "active" }));
        assert_eq!(Some(kept), left(sent, None), "nothing but its type is left");
        let mut more = order(name(ENTRY));
        more["display"] = json!("Invented order");
        let sent = json!({ "basedOn": [order(number.clone()), more] });
        let kept = json!({ "basedOn": [
            order(number.clone()), { "type": "MedicationRequest", "display": "Invented order" }
        ] });
        assert_eq!(Some(Value::from_serde_json(kept)), left(sent, None));
        assert_eq!(None, left(json!({ "basedOn": [order(number)] }), None));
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
