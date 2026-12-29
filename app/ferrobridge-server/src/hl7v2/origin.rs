// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where a message's compositions came from, as their `FEEDER_AUDIT` records
//! it (RM Common IM, `FEEDER_AUDIT`: "the origin of data that have been
//! transformed into openEHR form").
//!
//! The sending application (MSH-3) is the originating system and the bridge
//! the feeder. The placer and filler numbers of the orders (ORC-2, ORC-3,
//! OBR-2, OBR-3) are the "Identifiers used for the item in the originating
//! system, e.g. filler and placer ids", typed by HL7 table 0203 (`PLAC`,
//! `FILL`) and issued by the number's namespace. The message control id
//! (MSH-10) identifies what the bridge received, so it is the feeder's item
//! id. Every order number of the message goes on each of its compositions,
//! since the guide maps the message as one Bundle; that allocation is our own
//! design.

use ferrobridge_hl7v2::parse::Field;
use ferrobridge_hl7v2::parse::Location;
use ferrobridge_hl7v2::parse::Message;
use ferrobridge_hl7v2::parse::Parsed;
use ferrobridge_hl7v2::parse::Repetition;
use ferrobridge_hl7v2::parse::Segment;
use ferrobridge_hl7v2::parse::authority::Authority;
use fhirconnect::engine::origin::ItemId;
use fhirconnect::engine::origin::Party;
use fhirconnect::engine::traverse::defaults::ComposerId;

use crate::config::hl7v2::Sender;
use crate::facade::engine::Composer;

/// The HL7 table 0203 code of a placer identifier.
const PLACER: &str = "PLAC";

/// The HL7 table 0203 code of a filler identifier.
const FILLER: &str = "FILL";

/// The order-number fields, by segment, with the identifier type of each:
/// ORC-2 and OBR-2 the placer, ORC-3 and OBR-3 the filler order number.
const ORDER_NUMBERS: [(&str, usize, &str); 4] = [
    ("ORC", 2, PLACER),
    ("ORC", 3, FILLER),
    ("OBR", 2, PLACER),
    ("OBR", 3, FILLER),
];

/// Returns the sending application MSH-3 names: its namespace id (HD.1), or
/// its universal id (HD.2) when it names none.
#[must_use]
pub fn sending_system(message: &Message) -> Option<String> {
    let application = message.header()?.field(3)?.repetitions().first()?;
    application
        .component(1)
        .and_then(|component| component.subcomponent(1))
        .or_else(|| {
            application
                .component(2)
                .and_then(|component| component.subcomponent(1))
        })
        .map(str::to_owned)
}

/// Returns the placer and filler numbers of every order in `message`, each
/// once, in message order.
#[must_use]
pub fn order_numbers(message: &Message) -> Vec<ItemId> {
    let mut found: Vec<ItemId> = Vec::new();
    for segment in message.segments() {
        for (id, position, kind) in ORDER_NUMBERS {
            if segment.id() != id {
                continue;
            }
            let Some(item) = segment
                .field(position)
                .and_then(|field| entity(field, kind))
            else {
                continue;
            };
            if !found.contains(&item) {
                found.push(item);
            }
        }
    }
    found
}

/// Returns the item id of the message the bridge received: its control id
/// (MSH-10), typed by its message type and issued by the sending system.
#[must_use]
pub fn control_item(control: &str, message_type: &str, sending: Option<&str>) -> ItemId {
    ItemId {
        id: control.to_owned(),
        kind: message_type.to_owned(),
        issuer: sending.map(str::to_owned),
    }
}

/// Returns the entity identifier (EI) `field` holds as an item id of `kind`:
/// EI.1 the id, and EI.2 the namespace, or EI.3 the universal id, its issuer.
fn entity(field: &Field, kind: &str) -> Option<ItemId> {
    let repetition = field.repetitions().first()?;
    let part = |position: usize| {
        repetition
            .component(position)
            .and_then(|component| component.subcomponent(1))
    };
    let id = part(1)?;
    Some(ItemId {
        id: id.to_owned(),
        kind: kind.to_owned(),
        issuer: part(2).or_else(|| part(3)).map(str::to_owned),
    })
}

/// The health care facility a message names, with the field it was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facility {
    /// The facility as a party: its name and its identifiers.
    pub party: Party,
    /// The facility as the senders' list names one: its namespace id, and its
    /// universal id with its type.
    pub names: Vec<Sender>,
    /// The field it was read from.
    pub at: Location,
}

impl Facility {
    /// Returns how an acknowledgment names the facility.
    #[must_use]
    pub fn display(&self) -> String {
        let id = self.party.identifiers.first().map(|item| item.id.as_str());
        match (self.party.name.as_deref(), id) {
            (Some(name), Some(id)) => format!("{name} ({id})"),
            (Some(text), None) | (None, Some(text)) => text.to_owned(),
            (None, None) => String::from("an unnamed facility"),
        }
    }

    /// Returns whether the message names the facility as its sender alone
    /// (MSH-4), which is no place of care (HL7 v2.5.1 §2.15.9.4).
    #[must_use]
    pub fn only_sent(&self) -> bool {
        &*self.at.segment == "MSH"
    }

    /// Returns whether `senders` lists this facility; an empty list lists any.
    #[must_use]
    pub fn listed(&self, senders: &[Sender]) -> bool {
        senders.is_empty() || self.names.iter().any(|name| senders.contains(name))
    }
}

/// Returns the health care facility the message `parsed` names for what the
/// segments at `places` are about.
///
/// It is read from the first field that names one: the assigned location's facility (PV1-3.4) or the servicing
/// facility (PV1-39) of an encounter, the ordering facility (ORC-21) of its own
/// order, and the sending facility (MSH-4) last.
///
/// RM EHR IM, `EVENT_CONTEXT.health_care_facility`: "The health care facility
/// under whose care the event took place", "the most specific workgroup or
/// delivery unit", so the most specific field the message holds wins; the
/// order is our own design.
///
/// A namespace id (HD.1) is "a locally defined coded value" (HL7 v2.5.1
/// chapter 2A, `HD`), so its identifier is issued by `namespace_issuer`, the
/// deployment's; a universal id (HD.2) by its universal id type (HD.3); an
/// organisation identifier (XON.10) by its assigning authority (XON.6), or
/// by `namespace_issuer` when it names none.
#[must_use]
pub fn facility(
    parsed: &Parsed,
    places: &[usize],
    namespace_issuer: Option<&str>,
) -> Option<Facility> {
    let message = parsed.message();
    let visit = |position: usize| {
        message
            .segments()
            .iter()
            .find(|segment| segment.id() == "PV1")
            .and_then(|segment| segment.field(position))
            .and_then(|field| field.repetitions().first())
    };
    if let Some(found) = visit(3)
        .and_then(|location| location.component(4))
        .and_then(|hd| {
            hierarchic(
                |position| hd.subcomponent(position),
                Location::segment("PV1", 1).with_field(3),
                namespace_issuer,
            )
        })
    {
        return Some(found);
    }
    if let Some(found) = visit(39).and_then(|servicing| {
        hierarchic(
            |position| {
                (position == 1)
                    .then(|| servicing.component(1).and_then(|c| c.subcomponent(1)))
                    .flatten()
            },
            Location::segment("PV1", 1).with_field(39),
            namespace_issuer,
        )
    }) {
        return Some(found);
    }
    let ordering = places.iter().find_map(|place| {
        let order = message.segments().get(*place)?;
        let xon = order.field(21).filter(|_| order.id() == "ORC")?;
        let (party, names) = organisation(xon.repetitions().first()?, namespace_issuer)?;
        Some(Facility {
            party,
            names,
            at: parsed.location(*place).with_field(21),
        })
    });
    if ordering.is_some() {
        return ordering;
    }
    let sending = message.header()?.field(4)?.repetitions().first()?;
    hierarchic(
        |position| {
            sending
                .component(position)
                .and_then(|component| component.subcomponent(1))
        },
        Location::segment("MSH", 1).with_field(4),
        namespace_issuer,
    )
}

/// Returns the performing organisation of the first result among `segments` that
/// names one (OBX-23, `XON`): its name (XON.1) and its identifier (XON.10).
#[must_use]
pub fn performing_organisation(segments: &[&Segment]) -> Option<Party> {
    segments
        .iter()
        .filter(|segment| segment.id() == "OBX")
        .filter_map(|segment| segment.field(23)?.repetitions().first())
        .find_map(|xon| organisation(xon, None).map(|(party, _)| party))
}

/// Returns the party an `XON` names, its name (XON.1) and its identifier
/// (XON.10, or XON.3 where an older sender puts it), with the facility names
/// the identifier gives, issued by its assigning authority (XON.6) or, when it
/// names none, by `fallback_issuer`.
fn organisation(xon: &Repetition, fallback_issuer: Option<&str>) -> Option<(Party, Vec<Sender>)> {
    let part = |position: usize| {
        xon.component(position)
            .and_then(|component| component.subcomponent(1))
    };
    let name = part(1).map(str::to_owned);
    let id = part(10).or_else(|| part(3));
    if name.is_none() && id.is_none() {
        return None;
    }
    let identifiers = id
        .map(|id| ItemId {
            id: id.to_owned(),
            kind: String::from(NAMESPACE),
            issuer: part(6).or(fallback_issuer).map(str::to_owned),
        })
        .into_iter()
        .collect();
    let names = id
        .map(|id| Sender::Namespace(id.to_owned()))
        .into_iter()
        .collect();
    Some((Party { name, identifiers }, names))
}

/// Returns the facility the `HD` of the field `at` names through `part`, its namespace id (HD.1)
/// issued by `namespace_issuer`, and its universal id (HD.2) issued by its type
/// HD.3.
fn hierarchic<'a>(
    part: impl Fn(usize) -> Option<&'a str>,
    at: Location,
    namespace_issuer: Option<&str>,
) -> Option<Facility> {
    let namespace = part(1);
    let universal = part(2).zip(part(3));
    if namespace.is_none() && universal.is_none() {
        return None;
    }
    let mut identifiers = Vec::new();
    let mut names = Vec::new();
    if let Some(namespace) = namespace {
        identifiers.push(ItemId {
            id: namespace.to_owned(),
            kind: String::from(NAMESPACE),
            issuer: namespace_issuer.map(str::to_owned),
        });
        names.push(Sender::Namespace(namespace.to_owned()));
    }
    if let Some((id, kind)) = universal {
        identifiers.push(ItemId {
            id: id.to_owned(),
            kind: kind.to_owned(),
            issuer: Some(kind.to_owned()),
        });
        names.push(Sender::Universal {
            id: id.to_owned(),
            kind: kind.to_owned(),
        });
    }
    Some(Facility {
        party: Party {
            name: namespace.map(str::to_owned),
            identifiers,
        },
        names,
        at,
    })
}

/// The `DV_IDENTIFIER.type` of a facility's namespace id; no specification
/// names one, so the bridge spells it (our own design).
const NAMESPACE: &str = "namespace";

/// The fields a message names its composer in, in the order they are read: who
/// is responsible for its content before who only stands in for them.
///
/// The first are the originator of a document (TXA-9), who gave a vaccination
/// (RXA-10), who interpreted a report ([`INTERPRETER`]) and the responsible observer of a
/// result (OBX-16). Then come who performed what a document describes (TXA-5), the ordering
/// provider (ORC-12, OBR-16) and the operator of the event (EVN-5). Each is an `XCN`, but for
/// the interpreter.
// NOTE: HL7 v2.5.1 §7.4.1.32, OBR-32 "is responsible for the report content", as the composer of
// openEHR RM EHR IM is; §7.4.2.16, OBX-16 is responsible for one observation, so it comes after.
const CLINICIANS: [(&str, usize); 8] = [
    ("TXA", 9),
    ("RXA", 10),
    INTERPRETER,
    ("OBX", 16),
    ("TXA", 5),
    ("ORC", 12),
    ("OBR", 16),
    ("EVN", 5),
];

/// The principal result interpreter of a report (OBR-32), an `NDL` whose first component
/// names them. An order asks for a report and holds none, so nobody reads it there.
pub(super) const INTERPRETER: (&str, usize) = ("OBR", 32);

/// The fields a document message names its composer in, in the order they are read.
///
/// An OBX of it is a part of the document, so its observer (OBX-16) observed what the
/// document tells of and is read after who performed that (TXA-5).
const OF_A_DOCUMENT: [(&str, usize); 6] = [
    ("TXA", 9),
    ("TXA", 5),
    ("OBX", 16),
    ("ORC", 12),
    ("OBR", 16),
    ("EVN", 5),
];

/// The message code (MSH-9.1) of a document message, HL7 v2.5.1 chapter 9.
const DOCUMENT: &str = "MDM";

/// The message codes (MSH-9.1) of the orders of HL7 v2.5.1 chapter 4, whose content is what the
/// ordering provider asks for.
const ORDERS: [&str; 9] = [
    "ORM", "OMG", "OML", "OMI", "OMD", "OMS", "OMN", "OMP", "RDE",
];

/// Whether `message` is an order of HL7 v2.5.1 chapter 4.
pub(super) fn is_order(message: &Message) -> bool {
    let code = message.message_type(1);
    code.is_some_and(|code| ORDERS.contains(&code))
}

/// Returns whether who the field `position` of `segment` names is responsible
/// for the content of its message, whose code (MSH-9.1) is `code`.
///
/// The operator keyed in the event, the ordering provider of a result, a letter
/// or a vaccination asked for it, and the provider of a document (TXA-5) did what
/// it describes, so each only stands in for an author nobody stated. So does the
/// observer of a part of a document: they did not write the document.
// NOTE: HL7 v2.5.1 §3.4.1.5 (EVN-5), §7.4.2.16 (OBX-16), §4.5.1.12 (ORC-12), §9.6.1.5 and §9.6.1.9
// (TXA-5, TXA-9) and §4.14.7.10 (RXA-10) say who each is; which of them is a stated author is our
// own design.
fn is_author(segment: &str, position: usize, code: &str) -> bool {
    match (segment, position) {
        ("TXA", 9) | ("RXA", 10) | INTERPRETER => true,
        ("OBX", 16) => code != DOCUMENT,
        ("ORC" | "OBR", _) => ORDERS.contains(&code),
        _ => false,
    }
}

/// The `GENERIC_ID.scheme` a clinician's identifier is written under, the `XCN` data type.
/// The `CNN` of an interpreter has the same parts, and one person has one identifier
/// whichever field names them (our own design).
const XCN: &str = "XCN";

/// Returns the clinician `message` names, from the first of TXA-9, RXA-10, OBR-32,
/// OBX-16, TXA-5, ORC-12, OBR-16 and EVN-5 that names one.
///
/// A document message (`MDM`) has TXA-5 before OBX-16, and neither it nor an order has OBR-32.
///
/// Only the first four, or in an order ORC-12 or OBR-16, state the composer; any
/// other of them fills it in ([`Composer::stated`]), and so does OBX-16 in a
/// document message. An OBX beside an RXA is no
/// result ([`carries_results`]), so its observer is never the composer of the
/// vaccination.
///
/// XCN.3 and XCN.2 are the name, XCN.1 the id, and the assigning authority (XCN.9)
/// its namespace, by its universal id or, when it has none, by HD.1.
///
/// With an assigning authority the id is also the composer's identifier:
/// XCN.9 is the authority that issued it (`DV_IDENTIFIER.issuer`, "Authority
/// which issues the kind of id used in the id field") and the identifier type
/// code (XCN.13) its type, `XCN` when the message names none.
#[must_use]
pub fn clinician(message: &Message) -> Option<Composer> {
    let segments: Vec<&Segment> = message.segments().iter().collect();
    clinician_of(message, &segments)
}

/// Returns the clinician `segments`, some of those of `message`, name, as
/// [`clinician`] reads the whole of it.
pub(super) fn clinician_of(message: &Message, segments: &[&Segment]) -> Option<Composer> {
    let code = message.message_type(1).unwrap_or_default();
    let results = carries_results(message);
    let is_order = is_order(message);
    let read: &[(&str, usize)] = if code == DOCUMENT {
        &OF_A_DOCUMENT
    } else {
        &CLINICIANS
    };
    read.iter()
        .filter(|(id, _)| results || *id != "OBX")
        .filter(|field| !is_order || **field != INTERPRETER)
        .find_map(|(id, position)| {
            let one = if (*id, *position) == INTERPRETER {
                interpreter
            } else {
                person
            };
            let named = segments
                .iter()
                .filter(|segment| segment.id() == *id)
                .filter_map(|segment| segment.field(*position)?.repetitions().first())
                .find_map(one)?;
            Some(Composer {
                stated: is_author(id, *position, code),
                ..named
            })
        })
}

/// Returns the clinician an `XCN` names, stated as nothing: which field it is
/// says what they are responsible for.
pub(super) fn person(xcn: &Repetition) -> Option<Composer> {
    let part = |component: usize, sub: usize| xcn.component(component)?.subcomponent(sub);
    let authority = authority(|sub| part(9, sub));
    party([part(1, 1), part(2, 1), part(3, 1)], authority, part(13, 1))
}

/// Returns the responsible observer an `XCN` names, with the number also when the field does not say
/// who gave it (`DV_IDENTIFIER.issuer` is optional).
pub(super) fn observer(xcn: &Repetition) -> Option<Party> {
    let named = person(xcn)?;
    let without_an_issuer = |id: ComposerId| ItemId {
        id: id.id,
        kind: String::from(XCN),
        issuer: None,
    };
    let identifiers = if named.identifiers.is_empty() {
        named.id.map(without_an_issuer).into_iter().collect()
    } else {
        named.identifiers
    };
    Some(Party {
        name: Some(named.name),
        identifiers,
    })
}

/// Returns the clinician the first component of an `NDL` names, stated as nothing.
// NOTE: HL7 v2.5.1 §7.4.1.32: the parts of the name are subcomponents, the number first and the
// authority from the ninth on, and every version from 2.3 to 2.8.2 has them in the same places.
fn interpreter(ndl: &Repetition) -> Option<Composer> {
    let named = ndl.component(1)?;
    let part = |sub: usize| named.subcomponent(sub);
    let authority = authority(|sub| part(sub.checked_add(8)?));
    party([part(1), part(2), part(3)], authority, None)
}

/// Whether `composer` is who `segment` names as the interpreter of its report ([`INTERPRETER`]).
pub(super) fn is_interpreted_by(segment: &Segment, composer: &Composer) -> bool {
    let (id, position) = INTERPRETER;
    let field = segment.field(position).filter(|_| segment.id() == id);
    let named = field.and_then(|field| interpreter(field.repetitions().first()?));
    named.is_some_and(|named| {
        named.name == composer.name && named.identifiers == composer.identifiers
    })
}

/// Returns the clinician with the number, the family name and the given name of `parts`,
/// whose number `authority` gave and has the identifier type code `kind`.
fn party(
    [id, family, given]: [Option<&str>; 3],
    authority: Option<String>,
    kind: Option<&str>,
) -> Option<Composer> {
    let name = [given, family]
        .into_iter()
        .flatten()
        .collect::<Vec<&str>>()
        .join(" ");
    let name = if name.is_empty() {
        id?.to_owned()
    } else {
        name
    };
    Some(Composer {
        name,
        stated: false,
        id: id.map(|id| ComposerId {
            id: id.to_owned(),
            namespace: authority.clone().unwrap_or_else(|| NO_AUTHORITY.to_owned()),
            scheme: String::from(XCN),
        }),
        identifiers: id
            .zip(authority)
            .map(|(id, authority)| ItemId {
                id: id.to_owned(),
                kind: kind.unwrap_or(XCN).to_owned(),
                issuer: Some(authority),
            })
            .into_iter()
            .collect(),
    })
}

/// Returns the authority the `HD` whose parts `part` reads names.
///
/// It is the universal id (HD.2) in the form its type (HD.3) gives it, `urn:oid:` for `ISO` and
/// `urn:uuid:` for `UUID`, or else the namespace id (HD.1), or a universal id of another type.
fn authority<'a>(part: impl Fn(usize) -> Option<&'a str>) -> Option<String> {
    let universal = Authority::of(&part).and_then(|authority| authority.uri());
    universal
        .map(|uri| uri.to_lowercase())
        .or_else(|| part(1).map(str::to_owned))
        .or_else(|| part(3).and(part(2)).map(str::to_owned))
}

/// The namespace of a clinician's identifier whose `XCN` names no assigning
/// authority; `PARTY_REF.namespace` is mandatory (our own design).
const NO_AUTHORITY: &str = "unknown";

/// The role (HL7 table 0369) of a patient's own specimen.
const PATIENT_SPECIMEN: &str = "P";

/// A specimen that is not a patient's own, and where the message says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherSpecimen {
    /// The segment, its place among the segments of its id, and the field.
    pub at: (String, usize, usize),
    /// The role the message names.
    pub role: String,
}

/// Returns the first specimen of `message` whose role is not a patient's.
///
/// HL7 v2.5.1 §13.5.3 marks a control by the specimen role in SPM-11, in the
/// seventh component of OBR-15 or in that of SAC-6, and HL7 v2.4 by the last
/// two. A blank role is a patient's: "If the value is blank, it is assumed to
/// be a patient specimen" (HL7 v2.5.1 §4.5.3.15).
#[must_use]
pub fn other_specimen(message: &Message) -> Option<OtherSpecimen> {
    [("SPM", 11, 1), ("OBR", 15, 7), ("SAC", 6, 7)]
        .into_iter()
        .find_map(|(id, position, component)| {
            let segments = message
                .segments()
                .iter()
                .filter(|segment| segment.id() == id);
            (1_usize..).zip(segments).find_map(|(sequence, segment)| {
                segment
                    .field(position)?
                    .repetitions()
                    .iter()
                    .filter_map(|role| role.component(component)?.subcomponent(1))
                    .find(|role| *role != PATIENT_SPECIMEN)
                    .map(|role| OtherSpecimen {
                        at: (id.to_owned(), sequence, position),
                        role: role.to_owned(),
                    })
            })
        })
}

/// The codes of HL7 table 0085 that withdraw a result sent before: `D`
/// "Deletes the OBX record", `W` "Post original as wrong, e.g., transmitted for
/// wrong patient".
///
/// The value of such a result is the one that is deleted or wrong (HL7 v2.5.1
/// §7.4.2.11), so it is never one to store. A `C` carries the value that
/// replaces the earlier one and is none of them.
pub(super) const WITHDRAWN: [&str; 2] = ["D", "W"];

/// Whether `at` is in an OBX of `message` that takes a result back.
#[must_use]
pub(super) fn is_withdrawn(message: &Message, at: &Location) -> bool {
    let mut results = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == "OBX");
    let place = at.sequence.checked_sub(1);
    at.segment == "OBX"
        && place
            .and_then(|place| results.nth(place))
            .and_then(|result| result.text(11))
            .is_some_and(|status| WITHDRAWN.contains(&status))
}

/// Returns the place of the first OBX of `message`, from one, whose status
/// (OBX-11) is one of `codes`.
#[must_use]
pub(super) fn with_status(message: &Message, codes: &[&str]) -> Option<usize> {
    let results = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == "OBX");
    (1_usize..)
        .zip(results)
        .find(|(_, result)| {
            result
                .text(11)
                .is_some_and(|status| codes.contains(&status))
        })
        .map(|(sequence, _)| sequence)
}

/// Returns the device a device sender's result is an act of.
///
/// It is the equipment instance (OBX-18, `EI`) of the first result among
/// `segments` that names one, or the sending application (MSH-3) of `message`
/// when none does. The device is identified in `issuer`, which issues its identifier.
#[must_use]
pub fn device(message: &Message, segments: &[&Segment], issuer: &str) -> Option<Composer> {
    let equipment = segments
        .iter()
        .filter(|segment| segment.id() == "OBX")
        .filter_map(|segment| segment.field(18)?.repetitions().first())
        .find_map(|ei| {
            ei.component(1)
                .and_then(|component| component.subcomponent(1))
        })
        .map(str::to_owned);
    let id = equipment.or_else(|| sending_system(message))?;
    Some(Composer {
        name: id.clone(),
        identifiers: vec![ItemId {
            id: id.clone(),
            kind: String::from(DEVICE),
            issuer: Some(issuer.to_owned()),
        }],
        id: Some(ComposerId {
            id,
            namespace: issuer.to_owned(),
            scheme: String::from(DEVICE),
        }),
        stated: false,
    })
}

/// Returns the system that sent `message` (MSH-3) as the composer of a visit or a result
/// when nobody is named, `None` when the message does not name it.
///
/// Its identifier is issued by `issuer`, and without one it has a name alone, since an
/// identifier that nobody issued finds nothing. It is stated as nothing, so no reader
/// takes it for an author. Naming the system is our own design.
#[must_use]
pub fn registering_system(message: &Message, issuer: Option<&str>) -> Option<Composer> {
    if let Some(issuer) = issuer {
        return device(message, &[], issuer);
    }
    Some(Composer {
        name: sending_system(message)?,
        id: None,
        identifiers: Vec::new(),
        stated: false,
    })
}

/// The `GENERIC_ID.scheme` of a device identifier (our own design).
const DEVICE: &str = "device";

/// Whether the results `message` carries are its own, and no part of a letter or something
/// observed beside an order, whose author is a person.
#[must_use]
pub(super) fn reports_results(message: &Message) -> bool {
    carries_results(message) && message.message_type(1) != Some(DOCUMENT) && !is_order(message)
}

/// Returns whether `message` carries a result, an `OBX`, which commits a
/// composition and so needs a composer.
///
/// An OBX beside an RXA says something about a vaccination, such as who paid
/// for it, and is no result.
#[must_use]
pub fn carries_results(message: &Message) -> bool {
    let holds = |id: &str| message.segments().iter().any(|segment| segment.id() == id);
    holds("OBX") && !holds("RXA")
}
