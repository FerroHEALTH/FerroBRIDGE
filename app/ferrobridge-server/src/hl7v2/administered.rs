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

use ferrobridge_hl7v2::parse::{Component, Field, Location, Message, Segment};
use fhir_types::codec::Value;

use crate::hl7v2::edit::{entries_of, resource_of};

/// The segment of one administration.
const RXA: &str = "RXA";

/// The id of a place inside its vaccination.
const CONTAINED: &str = "place";

/// The code system of an identifier that is itself a URI
/// (<https://hl7.org/fhir/R4/terminologies-systems.html>).
const URI_SYSTEM: &str = "urn:ietf:rfc:3986";

/// Why a field of a place is told of beside an `AA`.
pub(super) const NOT_KEPT: &str = "not all this field says of where the vaccination was given is stored: the set stores one place, with its name, its number, a comment and its address, and another field may have said it differently";

/// How the parts of one field of a place are read.
struct Form {
    /// The position of the field.
    field: usize,
    /// The components of the name, in the order they are read in.
    name: &'static [usize],
    /// The component that describes the place in words.
    description: Option<usize>,
    /// The components of the address, with the element of `Address` for each.
    address: &'static [(usize, &'static str)],
}

/// The component of a place that holds its facility, an `HD`, in `LA2` and in
/// `PL`: its name, its number and the kind of that number.
const FACILITY: usize = 4;

/// The component of a place that holds its building, in `LA2` and in `PL`.
const BUILDING: usize = 7;

/// The facility, the building and its floor, then the ward, the room and the
/// bed: the same components in `LA2` and in `PL`.
const NAME: &[usize] = &[FACILITY, BUILDING, 8, 1, 2, 3];

/// The element of `Address` that holds each line of the street.
const LINE: &str = "line";

/// RXA-11, the place and its address in one field.
const PLACE: Form = Form {
    field: 11,
    name: NAME,
    description: None,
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
    description: Some(9),
    address: &[],
};

/// RXA-28, the address of the place.
const ADDRESS: Form = Form {
    field: 28,
    name: &[],
    description: None,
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

/// The number of a facility and its kind (HD.2 and HD.3).
type Number = (String, Option<String>);

/// What is said of one place, by one field or by all of them together.
#[derive(Debug, Default)]
struct Said {
    /// The components of its name.
    parts: BTreeMap<usize, String>,
    /// The number of its facility.
    number: Option<Number>,
    /// The place in words.
    description: Option<String>,
    /// The values of each element of its address.
    address: BTreeMap<&'static str, Vec<String>>,
}

impl Said {
    /// Returns the name of the place: its components, or else its description.
    fn name(&self) -> Option<String> {
        let parts: Vec<&str> = NAME
            .iter()
            .filter_map(|part| self.parts.get(part).map(String::as_str))
            .collect();
        if parts.is_empty() {
            self.description.clone()
        } else {
            Some(parts.join(", "))
        }
    }

    /// Returns whether this place and `other` are one. They are two when the name of the
    /// facility, its number or the building is given by both and differs: one number may
    /// stand for an organisation with several sites. A ward, a room or a bed that differs
    /// is in one place still. With no facility in common, the whole names are compared,
    /// and a place without a name is no other place.
    fn is_one_with(&self, other: &Self) -> bool {
        let both = |part: usize| self.parts.get(&part).zip(other.parts.get(&part));
        if [FACILITY, BUILDING]
            .into_iter()
            .filter_map(both)
            .any(|(own, others)| !same(own, others))
        {
            return false;
        }
        if let (Some((own, kind)), Some((others, other_kind))) = (&self.number, &other.number) {
            let one_kind = kind
                .as_ref()
                .zip(other_kind.as_ref())
                .is_none_or(|(own, others)| same(own, others));
            return one_kind && same(own, others);
        }
        if both(FACILITY).is_some() {
            return true;
        }
        match (self.name(), other.name()) {
            (Some(own), Some(others)) => same(&own, &others),
            _ => true,
        }
    }

    /// Returns whether no element of the address that both give differs.
    fn agrees_with(&self, other: &Self) -> bool {
        self.address.iter().all(|(element, own)| {
            let Some(others) = other.address.get(element) else {
                return true;
            };
            let within = |some: &[String], all: &[String]| {
                some.iter()
                    .all(|value| all.iter().any(|held| same(held, value)))
            };
            within(own, others) || within(others, own) || same(&own.concat(), &others.concat())
        })
    }

    /// Returns whether this place holds what `component`, read by `form` at
    /// `position`, says.
    fn holds(&self, form: &Form, position: usize, component: &Component) -> bool {
        if form.description == Some(position) {
            return self.description == in_words(component);
        }
        let named = form.name.contains(&position);
        let element = form.address.iter().find(|(at, _)| *at == position);
        (1..=component.subcomponents().len())
            .filter_map(|part| Some((part, component.subcomponent(part)?)))
            .all(|(part, value)| match (part, element) {
                (1, None) if named => self
                    .parts
                    .get(&position)
                    .is_some_and(|held| same(held, value)),
                // The kind of a number says nothing without the number.
                (2 | 3, None) if position == FACILITY && named => {
                    let kind = component.subcomponent(3);
                    component.subcomponent(2).is_none_or(|given| {
                        self.number.as_ref().is_some_and(|(held, held_kind)| {
                            same(held, given)
                                && kind.is_none_or(|kind| {
                                    held_kind.as_ref().is_some_and(|held| same(held, kind))
                                })
                        })
                    })
                }
                (part, Some((_, element))) if part == 1 || *element == LINE => self
                    .address
                    .get(element)
                    .is_some_and(|held| held.iter().any(|held| same(held, value))),
                _ => false,
            })
    }
}

impl Form {
    /// Returns what `segment` says of the place in this field.
    fn read(&self, segment: &Segment) -> Said {
        let mut said = Said::default();
        let Some(place) = segment
            .field(self.field)
            .and_then(|field| field.repetitions().first())
        else {
            return said;
        };
        for part in self.name {
            let Some(component) = place.component(*part) else {
                continue;
            };
            if let Some(value) = component.subcomponent(1) {
                said.parts.insert(*part, value.to_owned());
            }
            if *part == FACILITY {
                said.number = component.subcomponent(2).map(|number| {
                    (
                        number.to_owned(),
                        component.subcomponent(3).map(str::to_owned),
                    )
                });
            }
        }
        said.description = self
            .description
            .and_then(|part| in_words(place.component(part)?));
        for (part, element) in self.address {
            let Some(component) = place.component(*part) else {
                continue;
            };
            // A street is up to three parts of its own in the data type `SAD`.
            let parts = if *element == LINE {
                component.subcomponents().len()
            } else {
                1
            };
            let values = (1..=parts).filter_map(|part| component.subcomponent(part));
            for value in values {
                said.address
                    .entry(element)
                    .or_default()
                    .push(value.to_owned());
            }
        }
        said
    }

    /// Returns the place in the message of what `held`, the place of the
    /// vaccination `sequence`, does not hold of this field: the one component,
    /// or the field for more than one and for a `held` that has nothing of it.
    fn left_out(
        &self,
        (segment, sequence): (&Segment, usize),
        held: Option<&Said>,
    ) -> Option<Location> {
        let field = segment
            .field(self.field)
            .filter(|field| field.is_valued())?;
        let at = Location::segment(RXA, sequence).with_field(self.field);
        let Some(held) = held else {
            return Some(at);
        };
        let left: Vec<(usize, usize)> = components(field)
            .filter(|(repetition, position, component)| {
                *repetition > 1 || !held.holds(self, *position, component)
            })
            .map(|(repetition, position, _)| (repetition, position))
            .collect();
        match left.as_slice() {
            [] => None,
            [(repetition, component)] => Some(Location {
                repetition: Some(*repetition),
                component: Some(*component),
                ..at
            }),
            _ => Some(at),
        }
    }
}

/// Returns every valued component of `field` with its repetition and its
/// position, each from one.
fn components(field: &Field) -> impl Iterator<Item = (usize, usize, &Component)> {
    (1_usize..)
        .zip(field.repetitions())
        .flat_map(|(repetition, held)| {
            (1_usize..)
                .zip(held.components())
                .filter(|(_, component)| component.is_valued())
                .map(move |(position, component)| (repetition, position, component))
        })
}

/// Returns the text of `component`, `None` for an empty one. A text has no
/// parts, so a separator in it is a character the sender did not escape.
fn in_words(component: &Component) -> Option<String> {
    component
        .is_valued()
        .then(|| component.subcomponents().join("&"))
}

/// Returns whether two texts are one without their case and their spaces.
fn same(one: &str, other: &str) -> bool {
    let plain = |text: &str| -> String {
        text.chars()
            .filter(|character| !character.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect()
    };
    plain(one) == plain(other)
}

/// Returns `value` as a text.
fn text(value: &str) -> Value {
    Value::String(String::from(value))
}

/// Returns an object of `members`.
fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    Value::Object(BTreeMap::from(
        members.map(|(name, value)| (String::from(name), value)),
    ))|(name, value)| (String::from(name), value))
            .collect(),
    )
}

/// Gives each vaccination of `bundle` the one place it was given at, and
/// returns the places in `message` of what that place does not hold, at most
/// one for each field.
///
/// The `Location` the guide's maps made is completed, and a vaccination without
/// one gets a contained `Location`. A message whose vaccinations are not its RXA
/// segments one by one is left as it is.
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
                    .filter_map(move |form| form.left_out(administration, None))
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
        let (said, apart) = told(administration.0);
        let Some(resource) = entries.get_mut(vaccination).and_then(resource_of) else {
            continue;
        };
        let stored = match resource.get("location") {
            None => {
                contain(resource, &said);
                true
            }
            Some(location) => location
                .get("reference")
                .and_then(Value::as_str)
                .and_then(|reference| locations.get(reference))
                .and_then(|index| entries.get_mut(*index))
                .and_then(resource_of)
                .map(|location| complete(location, &said))
                .is_some(),
        };
        let held = stored.then_some(&said);
        left.extend(PLACE.left_out(administration, held.filter(|_| !apart)));
        left.extend(ADMINISTERED_AT.left_out(administration, held));
        left.extend(ADDRESS.left_out(administration, held));
    }
    left
}

/// Returns the one place `segment` says its vaccination was given at, and
/// whether RXA-11 tells of another one, of which nothing is taken.
///
/// RXA-27 names the place and RXA-28 gives its address, and RXA-11 stands in for
/// the one that says nothing. RXA-11 is one statement of a name and its address,
/// so it is of another place when either of them contradicts the later fields.
fn told(segment: &Segment) -> (Said, bool) {
    let earlier = PLACE.read(segment);
    let mut said = ADMINISTERED_AT.read(segment);
    said.address = ADDRESS.read(segment).address;
    let apart = !earlier.is_one_with(&said) || !earlier.agrees_with(&said);
    if !apart {
        if said.name().is_none() {
            said.parts = earlier.parts;
        }
        if said.address.is_empty() {
            said.address = earlier.address;
        }
        said.number = said.number.or(earlier.number);
    }
    (said, apart)
}

/// Writes into `location` what `said` tells of the place: its name, the number
/// of its facility, its description beside a name, and the elements of the
/// address it lacks.
fn complete(location: &mut BTreeMap<String, Value>, said: &Said) {
    if let Some(name) = said.name() {
        location.insert(String::from("name"), Value::String(name));
    }
    // A description that is the name is not said a second time.
    location.remove("description");
    if let Some(description) = said
        .description
        .as_deref()
        .filter(|_| !said.parts.is_empty())
    {
        location.insert(String::from("description"), text(description));
    }
    if let Some(number) = &said.number {
        location.insert(
            String::from("managingOrganization"),
            object([("identifier", identifier(number))]),
        );
    }
    if said.address.is_empty() {
        return;
    }
    let held = location
        .entry(String::from("address"))
        .or_insert_with(|| Value::Object(BTreeMap::new()));
    if let Value::Object(held) = held {
        for (element, values) in &said.address {
            let value = match values.as_slice() {
                [value] if *element != LINE => text(value),
                lines => Value::Array(lines.iter().map(|line| text(line)).collect()),
            };
            held.entry(String::from(*element)).or_insert(value);
        }
    }
}

/// Returns the `Identifier` of the facility `number`: a URI for the kinds that
/// have one, `ISO` and `UUID` (HL7 table 0301), and any other with its kind.
fn identifier((number, kind): &Number) -> Value {
    let uri = |value: String| {
        object([
            ("system", text(URI_SYSTEM)),
            ("value", Value::String(value)),
        ])
    };
    match kind.as_deref() {
        Some("ISO") => uri(format!("urn:oid:{number}")),
        Some("UUID") => uri(format!("urn:uuid:{}", number.to_lowercase())),
        Some(kind) => object([
            ("type", object([("text", text(kind))])),
            ("value", text(number)),
        ]),
        None => object([("value", text(number))]),
    }
}

/// Puts the place `said` tells of into `vaccination` as a contained `Location`,
/// when it tells of one.
fn contain(vaccination: &mut BTreeMap<String, Value>, said: &Said) {
    if said.name().is_none() && said.number.is_none() && said.address.is_empty() {
        return;
    }
    let mut location = BTreeMap::from([
        (String::from("resourceType"), text("Location")),
        (String::from("id"), text(CONTAINED)),
    ]);
    complete(&mut location, said);
    match vaccination.get_mut("contained") {
        Some(Value::Array(held)) => held.push(Value::Object(location)),
        _ => {
            vaccination.insert(
                String::from("contained"),
                Value::Array(vec![Value::Object(location)]),
            );
        }
    }
    vaccination.insert(
        String::from("location"),
        object([("reference", Value::String(format!("#{CONTAINED}")))]),
    );
}
