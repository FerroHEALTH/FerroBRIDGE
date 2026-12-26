// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where a vaccination was given: one `Location` with its name and its address,
//! from every field of the RXA that says so.
//!
//! HL7 v2.5.1 §4.14.7.11 has RXA-11, the "administered-at location", of the data
//! type `LA2`: the ward and the facility with an address. Later versions replace
//! it by RXA-27 (`PL`), the ward and the facility, and RXA-28 (`XAD`), the
//! address. The guide has no row for RXA-11, and writes the parts of RXA-27 as
//! identifiers of one `Location` for each level, so none has a name. No
//! specification governs making one place of them: our own design.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use fhir_types::codec::Value;

use crate::hl7v2::edit::{entries_of, resource_of};

/// The segment of one administration.
const RXA: &str = "RXA";

/// The id of a place inside its vaccination.
const CONTAINED: &str = "place";

/// Why a part of a place is told of beside an `AA`.
pub(super) const NOT_KEPT: &str = "the record has no element for this part of where the vaccination was given, or another field says it differently, so it is not stored";

/// How the parts of one field of a place are read.
struct Form {
    /// The position of the field.
    field: usize,
    /// The components of the name, in the order they are read in.
    name: &'static [usize],
    /// The components of the address, with the element of `Address` for each.
    address: &'static [(usize, &'static str)],
}

/// The facility, the building and its floor, then the ward, the room and the
/// bed: the same components in `LA2` and in `PL`.
const NAME: &[usize] = &[4, 7, 8, 1, 2, 3];

/// The element of `Address` that holds each line of the street.
const LINE: &str = "line";

/// RXA-11, the place and its address in one field.
const PLACE: Form = Form {
    field: 11,
    name: NAME,
    address: &[
        (9, LINE),
        (10, LINE),
        (11, "city"),
        (12, "state"),
        (13, "postalCode"),
        (14, "country"),
    ],
};

/// RXA-27, the place.
const ADMINISTERED_AT: Form = Form {
    field: 27,
    name: NAME,
    address: &[],
};

/// RXA-28, the address of the place.
const ADDRESS: Form = Form {
    field: 28,
    name: &[],
    address: &[
        (1, LINE),
        (2, LINE),
        (19, LINE),
        (3, "city"),
        (4, "state"),
        (5, "postalCode"),
        (6, "country"),
        (9, "district"),
    ],
};

impl Form {
    /// Returns the name `segment` gives the place in this field.
    fn name_in(&self, segment: &Segment) -> Option<String> {
        let place = segment.field(self.field)?.repetitions().first()?;
        let parts: Vec<&str> = self
            .name
            .iter()
            .filter_map(|part| place.component(*part)?.subcomponent(1))
            .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// Returns the elements of the address `segment` gives in this field.
    fn address_in(&self, segment: &Segment) -> BTreeMap<String, Value> {
        let mut address = BTreeMap::new();
        let Some(place) = segment
            .field(self.field)
            .and_then(|field| field.repetitions().first())
        else {
            return address;
        };
        let mut lines = Vec::new();
        for (part, element) in self.address {
            let Some(component) = place.component(*part) else {
                continue;
            };
            if *element == LINE {
                // A street is up to three parts of its own in the data type `SAD`.
                lines.extend(
                    (1..=component.subcomponents().len())
                        .filter_map(|part| component.subcomponent(part))
                        .map(text),
                );
            } else if let Some(value) = component.subcomponent(1) {
                address.insert(String::from(*element), text(value));
            }
        }
        if !lines.is_empty() {
            address.insert(String::from(LINE), Value::Array(lines));
        }
        address
    }

    /// Returns the places in `field` of the parts that `location`, the place of
    /// the vaccination `sequence`, does not hold: the field itself when it holds
    /// none of them.
    fn left_out(
        &self,
        (segment, sequence): (&Segment, usize),
        location: Option<&BTreeMap<String, Value>>,
    ) -> Vec<Location> {
        let Some(field) = segment.field(self.field) else {
            return Vec::new();
        };
        let at = Location::segment(RXA, sequence).with_field(self.field);
        let name = self.name_in(segment);
        let named = location
            .and_then(|location| location.get("name"))
            .and_then(Value::as_str)
            .is_some_and(|held| Some(held) == name.as_deref());
        let address = location.and_then(|location| location.get("address"));
        let holds = |component: usize, part: usize, value: &str| {
            if self.name.contains(&component) {
                return named && part == 1;
            }
            let held = self
                .address
                .iter()
                .find(|(position, _)| *position == component)
                .and_then(|(_, element)| address?.get(element));
            match held {
                Some(Value::Array(lines)) => lines.iter().any(|line| line.as_str() == Some(value)),
                Some(held) => part == 1 && held.as_str() == Some(value),
                None => false,
            }
        };
        let mut left = Vec::new();
        let mut kept = false;
        for (index, component, part, value) in parts(field) {
            if index == 1 && holds(component, part, value) {
                kept = true;
                continue;
            }
            let place = Location {
                repetition: Some(index),
                component: Some(component),
                subcomponent: (part > 1).then_some(part),
                ..at.clone()
            };
            left.push(place);
        }
        if kept || left.is_empty() {
            left
        } else {
            vec![at]
        }
    }
}

/// Returns every valued part of `field` with its repetition, its component and
/// its subcomponent, each from one.
fn parts(field: &Field) -> impl Iterator<Item = (usize, usize, usize, &str)> {
    (1_usize..)
        .zip(field.repetitions())
        .flat_map(|(index, repetition)| {
            (1_usize..)
                .zip(repetition.components())
                .flat_map(move |(position, component)| {
                    (1..=component.subcomponents().len()).filter_map(move |part| {
                        Some((index, position, part, component.subcomponent(part)?))
                    })
                })
        })
}

/// Returns `value` as a text.
fn text(value: &str) -> Value {
    Value::String(String::from(value))
}

/// Gives each vaccination of `bundle` the one place it was given at, and
/// returns the places in `message` of what that place does not hold.
///
/// RXA-27 names the place and RXA-28 gives its address, and RXA-11 stands in for
/// the one that says nothing. An RXA-11 that names another place than RXA-27
/// gives it no address. The `Location` the guide's maps made is completed, and a
/// vaccination without one gets a contained `Location`. A message whose
/// vaccinations are not its RXA segments one by one is left as it is.
pub(super) fn place(message: &Message, bundle: &mut Value) -> Vec<Location> {
    let administrations: Vec<(&Segment, usize)> = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == RXA)
        .zip(1_usize..)
        .collect();
    let Some(entries) = entries_of(bundle) else {
        return Vec::new();
    };
    let of_type = |entry: &Value, name: &str| {
        let resource = entry.get("resource");
        resource.and_then(|resource| resource.get("resourceType")?.as_str()) == Some(name)
    };
    let vaccinations: Vec<usize> = (0..)
        .zip(entries.iter())
        .filter(|(_, entry)| of_type(entry, "Immunization"))
        .map(|(index, _)| index)
        .collect();
    if vaccinations.is_empty() {
        return Vec::new();
    }
    if vaccinations.len() != administrations.len() {
        return administrations
            .into_iter()
            .flat_map(|administration| {
                [PLACE, ADMINISTERED_AT]
                    .into_iter()
                    .flat_map(move |form| form.left_out(administration, None))
            })
            .collect();
    }
    let locations: BTreeMap<String, usize> = (0..)
        .zip(entries.iter())
        .filter(|(_, entry)| of_type(entry, "Location"))
        .filter_map(|(index, entry)| Some((entry.get("fullUrl")?.as_str()?.to_owned(), index)))
        .collect();
    let mut left = Vec::new();
    for (vaccination, administration) in vaccinations.into_iter().zip(administrations) {
        let place = told(administration.0);
        let Some(resource) = entries.get_mut(vaccination).and_then(resource_of) else {
            continue;
        };
        let held = match resource.get("location") {
            None => contain(resource, place),
            Some(location) => location
                .get("reference")
                .and_then(Value::as_str)
                .and_then(|reference| locations.get(reference))
                .and_then(|index| entries.get_mut(*index))
                .and_then(resource_of)
                .map(|location| {
                    complete(location, place);
                    location.clone()
                }),
        };
        for form in [PLACE, ADMINISTERED_AT, ADDRESS] {
            left.extend(form.left_out(administration, held.as_ref()));
        }
    }
    left
}

/// Returns the name and the address `segment` gives the place of its
/// vaccination.
fn told(segment: &Segment) -> (Option<String>, BTreeMap<String, Value>) {
    let earlier = PLACE.name_in(segment);
    let name = ADMINISTERED_AT.name_in(segment);
    let mut address = ADDRESS.address_in(segment);
    let one_place = name.is_none() || earlier.is_none() || name == earlier;
    if address.is_empty() && one_place {
        address = PLACE.address_in(segment);
    }
    (name.or(earlier), address)
}

/// Writes into `location` the name and the elements of the address it lacks.
fn complete(
    location: &mut BTreeMap<String, Value>,
    (name, address): (Option<String>, BTreeMap<String, Value>),
) {
    if let Some(name) = name {
        location
            .entry(String::from("name"))
            .or_insert(Value::String(name));
    }
    if address.is_empty() {
        return;
    }
    let held = location
        .entry(String::from("address"))
        .or_insert_with(|| Value::Object(BTreeMap::new()));
    if let Value::Object(held) = held {
        for (element, value) in address {
            held.entry(element).or_insert(value);
        }
    }
}

/// Puts `place` into `vaccination` as a contained `Location` and returns it,
/// `None` for a place with neither a name nor an address.
fn contain(
    vaccination: &mut BTreeMap<String, Value>,
    place: (Option<String>, BTreeMap<String, Value>),
) -> Option<BTreeMap<String, Value>> {
    if place.0.is_none() && place.1.is_empty() {
        return None;
    }
    let mut location = BTreeMap::from([
        (String::from("resourceType"), text("Location")),
        (String::from("id"), text(CONTAINED)),
    ]);
    complete(&mut location, place);
    let contained = Value::Object(location.clone());
    match vaccination.get_mut("contained") {
        Some(Value::Array(held)) => held.push(contained),
        _ => {
            vaccination.insert(String::from("contained"), Value::Array(vec![contained]));
        }
    }
    vaccination.insert(
        String::from("location"),
        Value::Object(BTreeMap::from([(
            String::from("reference"),
            Value::String(format!("#{CONTAINED}")),
        )])),
    );
    Some(location)
}
