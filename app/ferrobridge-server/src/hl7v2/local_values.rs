// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The coded values (OBX-5) and the specimen types (SPM-4, OBR-15) a message gives by a code of its
//! sender alone: one without a coding system, or with `L`.
//!
//! Each is kept as it was sent, its name as the text and its code under the coding system
//! of the sender, as a test is ([`crate::hl7v2::local_codes`]). Such a value can decide
//! something, a susceptibility or a blood group, so nothing is read from its code: no map
//! translates it, and the coding system a site names for its tests is not taken for it.
//!
//! A specimen type is not read as the code of HL7 table 0487 with the same letters either:
//! `LIQ^Liquor` is cerebrospinal fluid to its sender, and `LIQ` a liquid in that table.
//! HL7 reads a code without a system as one of its own, but nothing shows whether a sender
//! that leaves the system out means that or a list of its own. A sender that means the
//! table names it. Our own design.
// NOTE: HL7 v2.5.1 §2.A.1.13, `CWE`: a coding system that is not present "will be interpreted to
// have the same meaning as if it had been valued with the code meaning 'HL7 coding system'".

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Field, Location, Message};
use fhir_types::codec::Value;
use fhir_types::r4::primitives::Code;

use crate::hl7v2::absent;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::local_codes::{LOCAL, complete, own_code};
use crate::hl7v2::origin;
use crate::hl7v2::said::component;
use crate::hl7v2::untold::fields::SOURCE;

/// The value of a result, in OBX and in the `Observation`.
const VALUE: (usize, &str) = (5, "valueCodeableConcept");

/// The type of a specimen, in SPM. An order has it in the first component of [`SOURCE`].
const TYPE: usize = 4;

/// The component of [`SOURCE`] with the body site of the specimen.
const SITE: usize = 4;

/// The types of a coded value (OBX-2).
pub(super) const CODED: [&str; 4] = ["CE", "CF", "CNE", "CWE"];

/// The coding system of HL7 table 0487, the specimen types.
const TABLE: &str = "http://terminology.hl7.org/CodeSystem/v2-0487";

/// The name HL7 table 0396 gives that table.
const TABLE_NAME: &str = "HL70487";

/// The components of a coded value that hold a name.
// NOTE: HL7 v2.5.1 chapter 2A, `CWE`: component 9 is the original text, 2 and 5 are the names.
const NAMES: [usize; 3] = [9, 2, 5];

/// What the sender is told of a code that names no coding system.
pub(super) const WITHOUT_SYSTEM: &str = "this code names no coding system, so it is kept as this sender's own, with its name if it has one. Name the system in the third component: `L` for your own code, `HL70487` for a specimen type of HL7. In an order (OBR-15) that is the third part between `&`: `BLD&Whole blood&HL70487`. Or the receiving site sets `test_code_system` once, which ends this warning";

/// What the sender is told of a code of its own without a name, when nothing else is said of
/// it.
pub(super) const WITHOUT_NAME: &str = "this value is a code of this sender's own without a name, so a reader sees the code alone: send its name in the second component, and in an order (OBR-15) in the second part of the first (`BLD&Whole blood`)";

/// What the sender is told of a specimen type whose code is none in FHIR.
// NOTE: FHIR R4 §2.24.0.1, `code`: no whitespace at its beginning or end, and no more than one
// space in a row.
pub(super) const NO_CODE: &str = "the code of this specimen type or body site begins or ends with a space or has two in a row, so the code is not stored. The type or the site is stored with its name, or with the code as a text when it has no name: send the code without these spaces";

/// The type of each specimen as it was sent, by the `fullUrl` of the specimen: the code of the
/// sender with its name and `L`, or what the maps wrote of any other, [`spelled`] one way.
/// Behind it are the ways an earlier release remembers the same type: as the maps wrote it,
/// without the code, and as the code of [`TABLE`] with the same letters. The last are those of a
/// sender that said less of the same type ([`ways`]). A `null` says that the
/// order names the specimen itself (OBR-15), of which an earlier release stored no type.
pub(super) type Types = BTreeMap<String, Vec<Value>>;

/// What the bridge did to the values and the specimen types of a message.
pub(super) struct Named {
    /// What the sender is told.
    pub(super) told: Vec<Aside>,
    /// The specimen types as the maps wrote them.
    pub(super) types: Types,
}

/// The type of a specimen, or its body site, as the message has it.
struct Type<'m> {
    /// Where it stands.
    at: Location,
    /// Its code.
    code: &'m str,
    /// Its name.
    name: Option<&'m str>,
    /// The coding system it names.
    system: Option<&'m str>,
}

impl Type<'_> {
    /// Whether its code is one of the sender alone.
    fn is_own(&self) -> bool {
        self.system.is_none_or(|system| system == LOCAL)
    }

    /// Whether it is written as it was sent: a code of the sender alone, and one that is none in
    /// FHIR, which the maps leave out, so that its coding would be refused.
    fn is_kept(&self) -> bool {
        self.is_own() || Code::check(self.code).is_err()
    }

    /// Returns the type as one of `system`: its name, or its code without one, and its coding.
    fn under(&self, system: &str) -> Value {
        let words = self.name.unwrap_or(self.code);
        let text = (String::from("text"), Value::String(words.to_owned()));
        let coding = (String::from("coding"), coding(self, system));
        Value::Object(BTreeMap::from([text, coding]))
    }
}

/// Gives each coded value and specimen type of `bundle` that has a code of the sender alone
/// its `system`. The maps wrote the bundle of `message`, and `tally` holds where each field
/// went and what the sender is told already. A site that `knows_the_sender` named the coding
/// system of its tests, so it is told of no missing one.
pub(super) fn name(
    bundle: &mut Value,
    (message, tally): (&Message, &Tally),
    (system, knows_the_sender): (&str, bool),
) -> Named {
    let types = types(message);
    let sites = of_orders(message, SITE);
    let mut found = Types::new();
    let mut places = values(message, tally);
    let mut no_code = Vec::new();
    for entry in entries_of(bundle).into_iter().flatten() {
        let url = entry.get("fullUrl").and_then(Value::as_str);
        let url = url.map_or_default(str::to_owned);
        let Some(resource) = resource_of(entry) else {
            continue;
        };
        match resource.get("resourceType").and_then(Value::as_str) {
            Some("Observation") => {
                of_the_sender(resource, system);
                if let Some(Value::Array(components)) = resource.get_mut("component") {
                    for component in components {
                        if let Value::Object(component) = component {
                            of_the_sender(component, system);
                        }
                    }
                }
            }
            Some("Specimen") => {
                let is_of_an_order = tally.about.carried.iter().any(|carried| {
                    let from = (&*carried.segment, carried.field);
                    *carried.full_url == *url && from == ("OBR", SOURCE)
                });
                if is_of_an_order {
                    found.insert(url.clone(), vec![Value::Null]);
                }
                let is_from = |one: &Type<'_>, path: &str| {
                    tally.about.carried.iter().any(|carried| {
                        *carried.full_url == *url
                            && carried.segment == one.at.segment
                            && carried.sequence == one.at.sequence
                            && Some(carried.field) == one.at.field
                            && carried.path.starts_with(path)
                    })
                };
                let site = |one: &&Type<'_>| is_from(one, "Specimen.collection.bodySite");
                if let Some(sent) = sites.iter().filter(|one| one.is_kept()).find(site)
                    && let Some(Value::Object(collection)) = resource.get_mut("collection")
                    && let Some(Value::Object(kind)) = collection.get_mut("bodySite")
                {
                    keep(kind, sent, system, (&mut places, &mut no_code));
                }
                let Some(Value::Object(kind)) = resource.get_mut("type") else {
                    continue;
                };
                let sent = types.iter().find(|one| is_from(one, "Specimen.type"));
                let Some(sent) = sent else {
                    continue;
                };
                found.entry(url).or_default().extend(ways(kind, sent));
                if sent.is_kept() {
                    keep(kind, sent, system, (&mut places, &mut no_code));
                }
            }
            _ => {}
        }
    }
    Named {
        told: told((places, no_code), knows_the_sender),
        types: found,
    }
}

/// A place of the message with a code of the sender alone.
struct Place {
    /// Where it is.
    at: Location,
    /// Whether a code there names no coding system.
    names_no_system: bool,
    /// Whether each code there has a name.
    has_a_name: bool,
}

/// Returns what the sender is told of the `places` whose code is stored, and of those with
/// `no_code`: one thing at most of each.
fn told((places, no_code): (Vec<Place>, Vec<Place>), knows_the_sender: bool) -> Vec<Aside> {
    let (mut without_system, mut without_name) = (Vec::new(), Vec::new());
    for place in places {
        if place.names_no_system && !knows_the_sender {
            without_system.push(place.at);
        } else if !place.has_a_name {
            without_name.push(place.at);
        }
    }
    let no_code = no_code.into_iter().map(|place| place.at).collect();
    let mut told = vec![
        (no_code, NO_CODE),
        (without_system, WITHOUT_SYSTEM),
        (without_name, WITHOUT_NAME),
    ];
    told.retain(|(places, _): &Aside| !places.is_empty());
    told
}

/// Gives the coded value of `holder`, a result or one of its several values, `system`.
fn of_the_sender(holder: &mut BTreeMap<String, Value>, system: &str) {
    if let Some(Value::Object(value)) = holder.get_mut(VALUE.1) {
        complete(value, system, &BTreeMap::new());
    }
}

/// Makes `kind`, the type or the body site of a specimen, the one that was `sent`, with its
/// code under `system`, and notes its place once: among `places`, or in `no_code` when the code
/// cannot be stored.
fn keep(
    kind: &mut BTreeMap<String, Value>,
    sent: &Type<'_>,
    system: &str,
    (places, no_code): (&mut Vec<Place>, &mut Vec<Place>),
) {
    let told = if state(kind, sent, system) {
        places
    } else {
        no_code
    };
    if told.iter().all(|one| one.at != sent.at) {
        told.push(Place {
            at: sent.at.clone(),
            names_no_system: sent.system.is_none(),
            has_a_name: sent.name.is_some(),
        });
    }
}

/// Makes `kind`, the type of a specimen, the one that was `sent`: its name as the text and its
/// code under `system`. Returns whether the code can be stored.
fn state(kind: &mut BTreeMap<String, Value>, sent: &Type<'_>, system: &str) -> bool {
    let words = sent.name.unwrap_or(sent.code);
    kind.entry(String::from("text"))
        .or_insert_with(|| Value::String(words.to_owned()));
    let is_code = Code::check(sent.code).is_ok();
    if is_code {
        kind.insert(String::from("coding"), coding(sent, system));
    } else {
        kind.remove("coding");
    }
    is_code
}

/// Returns the one coding of the type that was `sent`, of `system`.
fn coding(sent: &Type<'_>, system: &str) -> Value {
    let members = [
        ("system", Some(system)),
        ("code", Some(sent.code)),
        ("display", sent.name),
    ];
    let members = members.into_iter();
    let members = members.filter_map(|(name, text)| Some((name, text?)));
    let members = members.map(|(name, text)| (name.to_owned(), Value::String(text.to_owned())));
    Value::Array(vec![Value::Object(members.collect())])
}

/// Returns the type that was `sent`, of which the maps wrote `mapped`, and the other ways to know
/// it by ([`Types`]).
///
/// A code the terminology server knows in [`TABLE`] is known by the code alone. The maps then
/// write the name of the table and no text, which a message that leaves the system out does not
/// have. One the server does not know keeps the name of the sender and the system as it was sent.
///
/// The last ways are those of a sender that says more or less than it did: a code with a name is
/// also the code alone, a code that names [`TABLE`] is also the code of the sender, and that one
/// is also the code of the table. Each has the code and never the name alone, so another name on
/// one code stays another type.
fn ways(mapped: &BTreeMap<String, Value>, sent: &Type<'_>) -> Vec<Value> {
    let as_mapped = Value::Object(mapped.clone());
    let code = one_blank(sent.code);
    let bare = Type {
        at: sent.at.clone(),
        code: &code,
        name: None,
        system: sent.system,
    };
    let written = mapped.get("coding").and_then(Value::as_array);
    let written = written.and_then(<[Value]>::first);
    let written = written.and_then(|one| one.get("system")?.as_str());
    let system = match sent.system.filter(|named| *named != LOCAL) {
        None => LOCAL,
        Some(TABLE_NAME) => TABLE,
        Some(named) => written.unwrap_or(named),
    };
    let is_tabled = system == TABLE;
    let tabled = (String::from("coding"), coding(&bare, TABLE));
    let tabled = Value::Object(BTreeMap::from([tabled]));
    let mut ways = Vec::new();
    if !sent.is_kept() {
        if written == Some(TABLE) && !mapped.contains_key("text") {
            ways.push(tabled.clone());
        }
        ways.push(as_mapped);
    } else if is_tabled {
        ways.extend([tabled.clone(), as_mapped]);
    } else {
        ways.extend([sent.under(system), as_mapped]);
    }
    if sent.is_own() {
        let words = sent.name.unwrap_or(sent.code);
        let text = (String::from("text"), Value::String(words.to_owned()));
        ways.push(Value::Object(BTreeMap::from([text])));
    }
    ways.push(tabled);
    let mut each: Vec<Value> = ways.first().map(spelled).into_iter().collect();
    let mut more = Vec::new();
    if !is_tabled {
        more.push(bare.under(system));
    }
    if is_tabled || sent.is_own() {
        for of_table in [TABLE_NAME, TABLE] {
            more.extend([sent.under(of_table), bare.under(of_table)]);
        }
    }
    if is_tabled {
        more.extend([sent.under(LOCAL), bare.under(LOCAL)]);
    }
    ways.extend(more.iter().map(spelled));
    for way in ways {
        if !each.contains(&way) {
            each.push(way);
        }
    }
    each
}

/// Whether `whole`, the first of the [`ways`] of a type, is a code alone, as one of [`TABLE`]
/// is, and `way` has the same code of the same system, with whatever name.
pub(super) fn is_named_alike(way: &Value, whole: &Value) -> bool {
    fn part<'v>(value: &'v Value, name: &str) -> Option<&'v Value> {
        let coding = value.get("coding").and_then(Value::as_array)?;
        coding.first()?.get(name)
    }
    let is_alone = whole.get("text").is_none() && part(whole, "display").is_none();
    let is_one = |name: &str| part(way, name) == part(whole, name);
    is_alone && part(whole, "code").is_some() && is_one("system") && is_one("code")
}

/// Returns `words` without blanks at its ends and with each blank in it made one.
fn one_blank(words: &str) -> String {
    let words: Vec<&str> = words.split_whitespace().collect();
    words.join(" ")
}

/// Returns `value`, a type or a body site, with its names in small letters and each blank in its
/// names and its codes made one, so that `Liquor`, `liquor` and `Liquor ` are one specimen, and
/// `WANG ` and `WANG` one code. It is what a specimen is known by and never what is stored. No
/// specification governs this: our own design.
pub(super) fn spelled(value: &Value) -> Value {
    match value {
        Value::Object(members) => {
            let members = members.iter().map(|(name, value)| {
                let value = match (name.as_str(), value) {
                    ("text" | "display", Value::String(words)) => {
                        Value::String(one_blank(words).to_lowercase())
                    }
                    ("code", Value::String(code)) => Value::String(one_blank(code)),
                    _ => spelled(value),
                };
                (name.clone(), value)
            });
            Value::Object(members.collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(spelled).collect()),
        _ => value.clone(),
    }
}

/// Returns the place of each coded value of `message` that is stored and has a code of the
/// sender alone. The words of a test that gives no result are no value, as `tally` says of
/// them.
fn values(message: &Message, tally: &Tally) -> Vec<Place> {
    let words = tally.asides.iter().filter(|(_, why)| *why == absent::WORDS);
    let words: BTreeSet<usize> = words
        .flat_map(|(places, _)| places.iter().map(|at| at.sequence))
        .collect();
    let results = message.segments().iter().filter(|one| one.id() == "OBX");
    let mut found = Vec::new();
    for (sequence, result) in (1_usize..).zip(results) {
        let at = Location::segment("OBX", sequence).with_field(VALUE.0);
        let is_coded = result.text(2).is_some_and(|kind| CODED.contains(&kind));
        if !is_coded || words.contains(&sequence) || origin::is_withdrawn(message, &at) {
            continue;
        }
        let values = result.field(VALUE.0).map_or_default(Field::repetitions);
        let mut place = Place {
            at,
            names_no_system: false,
            has_a_name: true,
        };
        let mut is_own = false;
        for value in values {
            let part = |position| value.component(position)?.subcomponent(1);
            let Some((_, is_local)) = own_code(part) else {
                continue;
            };
            is_own = true;
            place.names_no_system |= !is_local;
            place.has_a_name &= NAMES.into_iter().any(|name| part(name).is_some());
        }
        if is_own {
            found.push(place);
        }
    }
    found
}

/// Returns each specimen type of `message` that has a code.
fn types(message: &Message) -> Vec<Type<'_>> {
    let specimens = message.segments().iter().filter(|one| one.id() == "SPM");
    let mut found = Vec::new();
    for (sequence, specimen) in (1_usize..).zip(specimens) {
        let part = |position| component(specimen, TYPE, position);
        if let Some(code) = part(1) {
            found.push(Type {
                at: Location::segment("SPM", sequence).with_field(TYPE),
                code,
                name: part(2),
                system: part(3),
            });
        }
    }
    found.extend(of_orders(message, 1));
    found
}

/// Returns what each order of `message` says of its specimen in the component `component` of
/// [`SOURCE`], a type or a body site, that has a code.
fn of_orders(message: &Message, component: usize) -> Vec<Type<'_>> {
    let mut found = Vec::new();
    let orders = message.segments().iter().filter(|one| one.id() == "OBR");
    for (sequence, order) in (1_usize..).zip(orders) {
        let source = order
            .field(SOURCE)
            .and_then(|field| field.repetitions().first());
        // NOTE: HL7 v2.5.1 chapter 2A, `SPS`: components 1 and 4 are of the type CWE, so its
        // parts are subcomponents.
        let source = source.and_then(|source| source.component(component));
        let part = |position| source?.subcomponent(position);
        if let Some(code) = part(1) {
            let mut at = Location::segment("OBR", sequence).with_field(SOURCE);
            (at.repetition, at.component) = (Some(1), Some(component));
            found.push(Type {
                at,
                code,
                name: part(2),
                system: part(3),
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::sync::Arc;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::carried::Carried;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;
    use fhir_types::r4::primitives::Code;

    use super::{NO_CODE, Named, WITHOUT_NAME, WITHOUT_SYSTEM, name, spelled};
    use crate::hl7v2::answer::tally::Tally;

    /// The coding system of the sender.
    const SYSTEM: &str = "https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/LAB/NORTHLAB";

    /// The type an earlier release stored for each code `LIQ`.
    const TABLED: &str =
        r#"{"coding":[{"code":"LIQ","system":"http://terminology.hl7.org/CodeSystem/v2-0487"}]}"#;

    /// The type of the first specimen of `bundle`.
    fn type_of(bundle: &Value) -> &Value {
        let entry = bundle.get("entry").and_then(Value::as_array);
        let entry = entry.and_then(<[Value]>::first).expect("an entry");
        let specimen = entry.get("resource").expect("a specimen");
        specimen.get("type").expect("a type")
    }

    /// The type and what is done to it of a specimen with `sent` in SPM-4, of which the maps
    /// wrote `mapped`.
    fn named(sent: &str, mapped: &str, knows_the_sender: bool) -> (Value, Named) {
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\rSPM|1|SPC-1||{sent}\r");
        let message = lex(&text, Charset::Ascii).expect("it lexes").message;
        let mut tally = Tally::default();
        tally.about.carried = vec![Carried {
            segment: Cow::Borrowed("SPM"),
            sequence: 1,
            field: 4,
            full_url: Arc::from("urn:s"),
            path: String::from("Specimen.type.text"),
        }];
        let bundle = format!(
            r#"{{"entry":[{{"fullUrl":"urn:s","resource":{{"resourceType":"Specimen","type":{mapped}}}}}]}}"#
        );
        let mut bundle = json(&bundle);
        let named = name(&mut bundle, (&message, &tally), (SYSTEM, knows_the_sender));
        (type_of(&bundle).clone(), named)
    }

    /// `text` as a JSON document.
    fn json(text: &str) -> Value {
        serde_json::from_str(text).expect("JSON")
    }

    /// The ways to know `code` with `name` by as a code of the table that the terminology server
    /// does not know there, under each name of the table: with its name and alone.
    fn of_the_table(code: &str, name: &str) -> Vec<Value> {
        let systems = [super::TABLE_NAME, super::TABLE].into_iter();
        let ways = systems.flat_map(|system| {
            [
                format!(
                    r#"{{"coding":[{{"code":"{code}","display":"{name}","system":"{system}"}}],"text":"{name}"}}"#
                ),
                format!(
                    r#"{{"coding":[{{"code":"{code}","system":"{system}"}}],"text":"{}"}}"#,
                    code.to_lowercase()
                ),
            ]
        });
        ways.map(|way| json(&way)).collect()
    }

    // A report of an earlier release is known by what the maps made of its specimen, so a type
    // that reads as another one would store the report a second time.
    #[test]
    fn a_specimen_type_is_known_as_it_was_sent_with_and_without_l() {
        let bare = r#"{"text":"Slijmvlies"}"#;
        let local = r#"{"coding":[{"code":"WANG","display":"Slijmvlies","system":"L"}],"text":"Slijmvlies"}"#;
        let stored = local.replace(r#""L""#, &format!(r#""{SYSTEM}""#));
        for (sent, mapped) in [("WANG^Slijmvlies", bare), ("WANG^Slijmvlies^L", local)] {
            let (kind, named) = named(sent, mapped, false);
            assert_eq!(json(&stored), kind, "{sent}");
            let ways = named.types.get("urn:s").expect("its ways");
            let table = json(&TABLED.replace("LIQ", "WANG"));
            let known = spelled(&json(local));
            let coded = json(r#"{"coding":[{"code":"WANG","system":"L"}],"text":"wang"}"#);
            let mut expected = vec![known, json(local), json(bare), table, coded];
            expected.extend(of_the_table("WANG", "slijmvlies"));
            assert_eq!(&expected, ways, "{sent}");
        }
    }

    #[test]
    fn a_code_of_the_table_is_the_one_of_the_sender_unless_it_names_the_table() {
        let local =
            r#"{"coding":[{"code":"LIQ","display":"Liquor","system":"L"}],"text":"Liquor"}"#;
        let bare = r#"{"text":"Liquor"}"#;
        let coded = r#"{"coding":[{"code":"LIQ","system":"L"}],"text":"liq"}"#;
        let stored = local.replace(r#""L""#, &format!(r#""{SYSTEM}""#));
        for (sent, mapped, expected) in [
            ("LIQ^Liquor", TABLED, [local, TABLED, bare]),
            ("LIQ^Liquor^L", local, [local, bare, TABLED]),
        ] {
            let (kind, named) = named(sent, mapped, false);
            assert_eq!(json(&stored), kind, "{sent}");
            let ways = named.types.get("urn:s").expect("its ways");
            let mut known = vec![spelled(&json(local))];
            known.extend(expected.into_iter().map(json));
            known.push(json(coded));
            known.extend(of_the_table("LIQ", "liquor"));
            assert_eq!(&known, ways, "{sent}");
        }
        let own = local.replace(r#""L""#, r#""99LAB""#);
        let of_own = coded.replace(r#""L""#, r#""99LAB""#);
        let known = local.replace("Liquor", "liquor");
        let mut of_table = vec![json(TABLED)];
        of_table.extend(of_the_table("LIQ", "liquor"));
        of_table.extend([json(&known), json(coded)]);
        for (sent, mapped, expected) in [
            ("LIQ^Liquor^HL70487", TABLED, of_table),
            (
                "LIQ^Liquor^99LAB",
                &*own,
                vec![json(&own), json(TABLED), json(&of_own)],
            ),
        ] {
            let (kind, named) = named(sent, mapped, false);
            assert_eq!(json(mapped), kind, "{sent}");
            assert!(named.told.is_empty(), "{sent}");
            let mut expected = expected;
            let first = spelled(&expected[0]);
            if first != expected[0] {
                expected.insert(0, first);
            }
            assert_eq!(Some(&expected), named.types.get("urn:s"), "{sent}");
        }
    }

    /// The type the maps write of `sent`, where `BLD` and `LIQ` are codes of the table, for which
    /// the terminology server gives its own name.
    fn mapped_of(sent: &str) -> String {
        let mut parts = sent.split('^');
        let mut part = || parts.next().filter(|part| !part.is_empty());
        let (code, name, system) = (part().expect("a code"), part(), part());
        if ["BLD", "LIQ"].contains(&code) && system.is_none_or(|system| system == "HL70487") {
            let named = format!(r#""code":"{code}","display":"Name of the table""#);
            return TABLED.replace(r#""code":"LIQ""#, &named);
        }
        let words = name.unwrap_or(code);
        let Some(system) = system.filter(|_| Code::check(code).is_ok()) else {
            return format!(r#"{{"text":"{words}"}}"#);
        };
        let display = name.map_or_default(|name| format!(r#""display":"{name}","#));
        let coding = format!(r#"{{"code":"{code}",{display}"system":"{system}"}}"#);
        format!(r#"{{"coding":[{coding}],"text":"{words}"}}"#)
    }

    // What stands, what comes, and whether it is the same specimen type.
    #[test]
    fn a_sender_that_says_more_of_a_type_names_the_same_one() {
        let ways = |sent: &str| {
            let (_, mut named) = named(sent, &mapped_of(sent), false);
            named.types.remove("urn:s").expect("its ways")
        };
        let mut wrong = Vec::new();
        for (stands, comes, is_same) in [
            ("BLD", "BLD^Bloed", true),
            ("BLD", "BLD^Bloed^L", true),
            ("BLD", "BLD^Bloed^HL70487", true),
            ("BLD^^L", "BLD^Bloed^L", true),
            ("BLD^Bloed", "BLD^Bloed^L", true),
            ("BLD^Bloed^L", "BLD^Bloed", true),
            ("BLD^Bloed", "BLD^Bloed^HL70487", true),
            ("BLD^Bloed^L", "BLD^bloed ^HL70487", true),
            ("BLD^Bloed^HL70487", "BLD^Bloed", true),
            ("BLD^Bloed^HL70487", "BLD^Bloed^L", true),
            ("BLD^Bloed^HL70487", "BLD^Bloed^HL70487", true),
            ("BLD^Bloed^HL70487", "BLD", true),
            ("BLD^^HL70487", "BLD^Bloed", true),
            ("BLD^^HL70487", "BLD^Bloed^L", true),
            ("BLD^Bloed^HL70487", "BLD ^Bloed^HL70487", true),
            ("BLD^^HL70487", "BLD^Bloed^HL70487", true),
            ("WANG", "WANG^Slijmvlies", true),
            ("WANG^^99LAB", "WANG^Slijmvlies^99LAB", true),
            ("WANG ", "WANG", true),
            ("WANG ^Slijmvlies", "WANG^Slijmvlies", true),
            ("WANG^Slijmvlies", "WANG ^Slijmvlies", true),
            ("WANG ", "WANG^Slijmvlies", true),
            ("WANG ^Slijmvlies^99LAB", "WANG^Slijmvlies^99LAB", true),
            ("BLD ^Bloed^HL70487", "BLD^Bloed^HL70487", true),
            ("BLD ^Bloed", "BLD^Bloed^HL70487", true),
            ("LIQ^Liquor", "LIQ^Ascites", false),
            ("LIQ^Liquor^L", "LIQ^Ascites", false),
            ("LIQ^Liquor", "LIQ^Ascites^HL70487", false),
            ("LIQ^Liquor", "LIQ", false),
            ("WND^Swab", "THR^Swab", false),
            ("WND ^Swab", "THR ^Swab", false),
            ("WND ^Swab^99LAB", "THR ^Swab^99LAB", false),
            ("BLD", "UR", false),
            ("BLD^Bloed", "UR^Urine", false),
            ("BLD^Bloed^HL70487", "UR^Urine^HL70487", false),
            ("BLD^Bloed^HL70487", "UR^Urine", false),
            ("bld", "BLD", false),
            ("X^Liquor^99LAB", "X^Ascites^99LAB", false),
            ("X^Liquor^99LAB", "X^Ascites^99OTHER", false),
            ("X^^99LAB", "X^Ascites^99OTHER", false),
            ("LIQ^Liquor^99LAB", "LIQ^Liquid^HL70487", false),
        ] {
            let stood = ways(stands).into_iter().next().expect("what it is");
            if ways(comes).contains(&stood) != is_same {
                wrong.push((stands, comes));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn another_spelling_of_a_name_is_known_as_the_same_type_and_another_word_is_not() {
        let first = |sent: &str| {
            let (kind, named) = named(sent, r#"{"text":"as sent"}"#, false);
            let ways = named.types.get("urn:s").expect("its ways");
            (kind, ways.first().cloned())
        };
        let (stored, known) = first("LIQ^Liquor");
        for same in ["LIQ^liquor", "LIQ^Liquor ", "LIQ^ LIQUOR^L"] {
            assert_eq!(known, first(same).1, "{same}");
        }
        for other in ["LIQ^Ascites", "LIQ^Li quor", "CSF^Liquor", "liq^Liquor"] {
            assert_ne!(known, first(other).1, "{other}");
        }
        let stored = serde_json::to_string(&stored).expect("JSON");
        assert!(
            stored.contains(r#""display":"Liquor""#),
            "as it was sent: {stored}"
        );
    }

    #[test]
    fn one_thing_is_said_of_each_type() {
        for (sent, knows_the_sender, expected) in [
            ("WANG^Slijmvlies", false, vec![WITHOUT_SYSTEM]),
            ("WANG", false, vec![WITHOUT_SYSTEM]),
            ("WANG^Slijmvlies", true, Vec::new()),
            ("WANG", true, vec![WITHOUT_NAME]),
            ("WANG^^L", false, vec![WITHOUT_NAME]),
            ("WANG^Slijmvlies^L", false, Vec::new()),
            ("WANG ^Slijmvlies", false, vec![NO_CODE]),
            ("WA  NG^Slijmvlies", true, vec![NO_CODE]),
            ("WANG ^Slijmvlies^L", true, vec![NO_CODE]),
            ("WANG ^Slijmvlies^99LAB", false, vec![NO_CODE]),
        ] {
            let (_, named) = named(sent, r#"{"text":"Slijmvlies"}"#, knows_the_sender);
            let told: Vec<&str> = named.told.iter().map(|(_, why)| *why).collect();
            assert_eq!(expected, told, "{sent}, {knows_the_sender}");
        }
    }
}
