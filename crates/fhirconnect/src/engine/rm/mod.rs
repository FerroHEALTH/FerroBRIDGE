// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The reference-model values the data-type cells read and write.
//!
//! Each [`crate::engine::lens::Lens`] is typed in one openEHR class, and the
//! interpreter holds whichever class the template node carries, so [`RmValue`]
//! is the sum of the classes the FHIR round trip touches. A value crosses both
//! wires a composition is reached through as its canonical JSON, read and
//! written by the ITS-JSON entry points of `openehr-its`: the CDR serves it,
//! and the FLAT builder takes it whole under the `|raw` suffix (openEHR
//! ITS-REST 1.1.0, Simplified Formats, master04 §Raw canonical JSON).
//!
//! Which tail below a node a value carries is the reference-model attribute
//! model `openehr-rm` generates from the RM BMM, so nothing here restates the
//! attributes of a class.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIRconnect engine reads and writes openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use openehr_base::containers::NonEmptyVec;
use openehr_base::v1_3::base_types::identification::locatable_ref::LocatableRef;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_its::json::JsonParseError;
use openehr_its::json::from_canonical_value;
use openehr_its::json::to_canonical_value;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentifiedData;
use openehr_rm::v1_2::data_types::basic::dv_boolean::DvBoolean;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::data_types::encapsulated::dv_multimedia::DvMultimedia;
use openehr_rm::v1_2::data_types::encapsulated::dv_parsable::DvParsable;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_duration::DvDuration;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_time::DvTime;
use openehr_rm::v1_2::data_types::quantity::dv_count::DvCount;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::quantity::dv_ordinal::DvOrdinal;
use openehr_rm::v1_2::data_types::quantity::dv_proportion::DvProportion;
use openehr_rm::v1_2::data_types::quantity::dv_quantity::DvQuantity;
use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;
use openehr_rm::v1_2::data_types::uri::dv_uri::DvUri;
use openehr_rm::v1_2::typing::base_name;
use openehr_sdt::flat::attribute_keys::attribute_key;
use openehr_sdt::flat::path::Segment;
use serde_json::Value;

pub mod carried;
pub mod interval;
pub mod null_flavour;
pub(crate) mod tail_walk;

use crate::engine::rm::null_flavour::NULL_FLAVOUR;
use crate::resolve::derive::type_argument;

/// The suffix a whole canonical value travels under in a FLAT key.
///
/// Simplified Formats, master04 §Raw canonical JSON: the value "must include
/// the `_type` property", which the ITS-JSON writer puts first.
pub const RAW: &str = "raw";

/// One openEHR value a data-type cell produced or consumed.
#[derive(Debug, Clone, PartialEq)]
pub enum RmValue {
    /// A `DV_TEXT`.
    Text(DvTextData),
    /// A `DV_CODED_TEXT`.
    CodedText(Box<DvCodedText>),
    /// A `CODE_PHRASE`.
    CodePhrase(CodePhrase),
    /// A `DV_DATE`.
    Date(Box<DvDate>),
    /// A `DV_DATE_TIME`.
    DateTime(Box<DvDateTime>),
    /// A `DV_INTERVAL<DV_DATE_TIME>`.
    DateTimeInterval(Box<DvInterval<DvDateTime>>),
    /// A `DV_INTERVAL<DV_DATE>`, the time a `CONTACT` is valid.
    DateInterval(Box<DvInterval<DvDate>>),
    /// A `DV_INTERVAL<DV_QUANTITY>`.
    QuantityInterval(Box<DvInterval<DvQuantity>>),
    /// A `PARTY_IDENTIFIED`, the composer and every participation.
    Party(PartyIdentifiedData),
    /// A `DV_IDENTIFIER`.
    Identifier(DvIdentifier),
    /// A `DV_PROPORTION`.
    Proportion(Box<DvProportion>),
    /// A `DV_QUANTITY`.
    Quantity(Box<DvQuantity>),
    /// A `DV_COUNT`.
    Count(Box<DvCount>),
    /// A `DV_ORDINAL`.
    Ordinal(Box<DvOrdinal>),
    /// A `DV_TIME`.
    Time(Box<DvTime>),
    /// A `DV_DURATION`.
    Duration(Box<DvDuration>),
    /// A `DV_URI`, or the `DV_EHR_URI` the reference model admits in its place.
    Uri(DvUri),
    /// A `DV_MULTIMEDIA`.
    Multimedia(Box<DvMultimedia>),
    /// A `DV_PARSABLE`.
    Parsable(Box<DvParsable>),
    /// A `DV_BOOLEAN`.
    Boolean(DvBoolean),
    /// A `PARTY_REF`, the party a `ROLE` names as its `performer`.
    PartyRef(PartyRef),
    /// A `UID_BASED_ID`, the `uid` of a `LOCATABLE`.
    Uid(UidBasedId),
    /// A `LOCATABLE_REF`, the `INSTRUCTION` an `ACTION` carries out.
    LocatableRef(LocatableRef),
}

/// Why a reference-model value could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RmError {
    /// The engine holds no cell for the class the template node carries.
    #[error("no data-type cell carries the openEHR class {rm_type}")]
    UnknownClass {
        /// The class the Web Template node names.
        rm_type: String,
    },
    /// The canonical JSON does not decode as the class the node names.
    #[error("the value at {node} does not read as {rm_type}")]
    Decode {
        /// The node the value was read from.
        node: String,
        /// The class the node names.
        rm_type: String,
        /// What the strict ITS-JSON reader refused, with its JSON path.
        #[source]
        source: JsonParseError,
    },
    /// A scalar attribute's text does not read as the attribute's type.
    #[error("the {rm_type} attribute at {node} takes {expected}, and `{text}` is none")]
    Scalar {
        /// The node the attribute is below.
        node: String,
        /// The class that owns the attribute.
        rm_type: String,
        /// The text the FHIR element carried.
        text: String,
        /// What the attribute's declared type takes.
        expected: &'static str,
    },
    /// The value has no canonical JSON form.
    #[error("the {rm_type} value has no canonical JSON form: {reason}")]
    Encode {
        /// The class that refused.
        rm_type: &'static str,
        /// What the encoder refused.
        reason: String,
    },
}

impl RmValue {
    /// Returns the openEHR class the value carries.
    #[must_use]
    pub const fn rm_type(&self) -> &'static str {
        match *self {
            Self::Text(_) => "DV_TEXT",
            Self::CodedText(_) => "DV_CODED_TEXT",
            Self::CodePhrase(_) => "CODE_PHRASE",
            Self::Date(_) => "DV_DATE",
            Self::DateTime(_) => "DV_DATE_TIME",
            Self::DateTimeInterval(_) | Self::DateInterval(_) | Self::QuantityInterval(_) => {
                "DV_INTERVAL"
            }
            Self::Party(_) => "PARTY_IDENTIFIED",
            Self::Identifier(_) => "DV_IDENTIFIER",
            Self::Proportion(_) => "DV_PROPORTION",
            Self::Quantity(_) => "DV_QUANTITY",
            Self::Count(_) => "DV_COUNT",
            Self::Ordinal(_) => "DV_ORDINAL",
            Self::Time(_) => "DV_TIME",
            Self::Duration(_) => "DV_DURATION",
            Self::Uri(_) => "DV_URI",
            Self::Multimedia(_) => "DV_MULTIMEDIA",
            Self::Parsable(_) => "DV_PARSABLE",
            Self::Boolean(_) => "DV_BOOLEAN",
            Self::PartyRef(_) => "PARTY_REF",
            Self::Uid(_) => "UID_BASED_ID",
            Self::LocatableRef(_) => "LOCATABLE_REF",
        }
    }

    /// Reads the canonical JSON of one node as the class the node names.
    ///
    /// A `DV_TEXT` node may hold a `DV_CODED_TEXT`, which the reference model
    /// admits as a subtype
    /// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/data_types.html#_dv_coded_text_class>),
    /// so the discriminator in the document decides between the two. The
    /// reader is the strict ITS-JSON one of `openehr-its`.
    ///
    /// # Errors
    ///
    /// Returns [`RmError::UnknownClass`] for a class no cell carries and
    /// [`RmError::Decode`] when the document does not decode as it.
    pub fn from_canonical(rm_type: &str, node: &str, value: &Value) -> Result<Self, RmError> {
        let refuse = |source: JsonParseError| RmError::Decode {
            node: String::from(node),
            rm_type: String::from(rm_type),
            source,
        };
        match base_name(rm_type) {
            "DV_TEXT" | "DV_CODED_TEXT" => from_canonical_value::<DvText>(value)
                .map(|text| match text {
                    DvText::DvCodedText(coded) => Self::CodedText(Box::new(coded)),
                    DvText::DvText(plain) => Self::Text(plain),
                })
                .map_err(refuse),
            "CODE_PHRASE" => from_canonical_value(value)
                .map(Self::CodePhrase)
                .map_err(refuse),
            "DV_DATE" => from_canonical_value(value)
                .map(|date| Self::Date(Box::new(date)))
                .map_err(refuse),
            "DV_BOOLEAN" => from_canonical_value(value)
                .map(Self::Boolean)
                .map_err(refuse),
            "DV_DATE_TIME" => from_canonical_value(value)
                .map(|date| Self::DateTime(Box::new(date)))
                .map_err(refuse),
            "DV_INTERVAL"
                if type_argument(rm_type).is_some_and(|bound| bound.name() == DV_QUANTITY)
                    || bound_class(value) == Some(DV_QUANTITY) =>
            {
                from_canonical_value(value)
                    .map(|interval| Self::QuantityInterval(Box::new(interval)))
                    .map_err(refuse)
            }
            "DV_INTERVAL"
                if type_argument(rm_type).is_some_and(|bound| bound.name() == DV_DATE)
                    || bound_class(value) == Some(DV_DATE) =>
            {
                from_canonical_value(value)
                    .map(|interval| Self::DateInterval(Box::new(interval)))
                    .map_err(refuse)
            }
            "DV_INTERVAL" => from_canonical_value(value)
                .map(|interval| Self::DateTimeInterval(Box::new(interval)))
                .map_err(refuse),
            "PARTY_IDENTIFIED" | "PARTY_PROXY" => {
                from_canonical_value(value).map(Self::Party).map_err(refuse)
            }
            "DV_IDENTIFIER" => from_canonical_value(value)
                .map(Self::Identifier)
                .map_err(refuse),
            "DV_PROPORTION" => from_canonical_value(value)
                .map(|proportion| Self::Proportion(Box::new(proportion)))
                .map_err(refuse),
            "DV_QUANTITY" => from_canonical_value(value)
                .map(|quantity| Self::Quantity(Box::new(quantity)))
                .map_err(refuse),
            "DV_COUNT" => from_canonical_value(value)
                .map(|count| Self::Count(Box::new(count)))
                .map_err(refuse),
            "DV_ORDINAL" => from_canonical_value(value)
                .map(|ordinal| Self::Ordinal(Box::new(ordinal)))
                .map_err(refuse),
            "DV_TIME" => from_canonical_value(value)
                .map(|time| Self::Time(Box::new(time)))
                .map_err(refuse),
            "DV_DURATION" => from_canonical_value(value)
                .map(|duration| Self::Duration(Box::new(duration)))
                .map_err(refuse),
            "DV_URI" => from_canonical_value(value).map(Self::Uri).map_err(refuse),
            "DV_MULTIMEDIA" => from_canonical_value(value)
                .map(|multimedia| Self::Multimedia(Box::new(multimedia)))
                .map_err(refuse),
            "DV_PARSABLE" => from_canonical_value(value)
                .map(|parsable| Self::Parsable(Box::new(parsable)))
                .map_err(refuse),
            "PARTY_REF" => from_canonical_value(value)
                .map(Self::PartyRef)
                .map_err(refuse),
            "UID_BASED_ID" | "HIER_OBJECT_ID" | "OBJECT_VERSION_ID" => {
                from_canonical_value(value).map(Self::Uid).map_err(refuse)
            }
            "LOCATABLE_REF" => from_canonical_value(value)
                .map(Self::LocatableRef)
                .map_err(refuse),
            other => Err(RmError::UnknownClass {
                rm_type: String::from(other),
            }),
        }
    }

    /// Returns the canonical JSON of the value, `_type` first.
    ///
    /// # Errors
    ///
    /// Returns [`RmError::Encode`] for a `DV_PROPORTION` whose numerator or
    /// denominator, or a `DV_QUANTITY` whose magnitude, is no finite number,
    /// which JSON has no form for
    /// (<https://www.rfc-editor.org/rfc/rfc8259#section-6>).
    pub fn to_canonical(&self) -> Result<Value, RmError> {
        let encoded = match *self {
            Self::Text(ref text) => to_canonical_value(text),
            Self::CodedText(ref coded) => to_canonical_value(coded.as_ref()),
            Self::CodePhrase(ref code) => to_canonical_value(code),
            Self::Date(ref date) => to_canonical_value(date.as_ref()),
            Self::Boolean(ref boolean) => to_canonical_value(boolean),
            Self::DateTime(ref date) => to_canonical_value(date.as_ref()),
            Self::DateTimeInterval(ref interval) => to_canonical_value(interval.as_ref()),
            Self::DateInterval(ref interval) => to_canonical_value(interval.as_ref()),
            Self::QuantityInterval(ref interval) => to_canonical_value(interval.as_ref()),
            Self::Party(ref party) => to_canonical_value(party),
            Self::Identifier(ref identifier) => to_canonical_value(identifier),
            Self::PartyRef(ref party) => to_canonical_value(party),
            Self::Uid(ref uid) => to_canonical_value(uid),
            Self::LocatableRef(ref reference) => to_canonical_value(reference),
            Self::Proportion(ref proportion) => {
                for number in [proportion.numerator, proportion.denominator] {
                    if !number.is_finite() {
                        return Err(RmError::Encode {
                            rm_type: "DV_PROPORTION",
                            reason: format!("{number} is not a finite JSON number"),
                        });
                    }
                }
                to_canonical_value(proportion.as_ref())
            }
            Self::Quantity(ref quantity) => {
                if !quantity.magnitude.is_finite() {
                    return Err(RmError::Encode {
                        rm_type: "DV_QUANTITY",
                        reason: format!("{} is not a finite JSON number", quantity.magnitude),
                    });
                }
                to_canonical_value(quantity.as_ref())
            }
            Self::Count(ref count) => to_canonical_value(count.as_ref()),
            Self::Ordinal(ref ordinal) => to_canonical_value(ordinal.as_ref()),
            Self::Time(ref time) => to_canonical_value(time.as_ref()),
            Self::Duration(ref duration) => to_canonical_value(duration.as_ref()),
            Self::Uri(ref uri) => to_canonical_value(uri),
            Self::Multimedia(ref multimedia) => to_canonical_value(multimedia.as_ref()),
            Self::Parsable(ref parsable) => to_canonical_value(parsable.as_ref()),
        };
        Ok(encoded)
    }
}

/// The bound class of an interval of dates, `DV_INTERVAL<DV_DATE>`.
const DV_DATE: &str = "DV_DATE";

/// The bound class of a quantity interval node, `DV_INTERVAL<DV_QUANTITY>`.
const DV_QUANTITY: &str = "DV_QUANTITY";

/// Returns the class a `DV_INTERVAL`'s bounds carry, read from the `_type` of
/// whichever bound the document holds.
///
/// `DV_INTERVAL<T>` is generic in its bound class
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/data_types.html#_dv_interval_class>),
/// and the canonical JSON names the class on each bound only.
fn bound_class(value: &Value) -> Option<&str> {
    ["lower", "upper"]
        .into_iter()
        .find_map(|bound| value.get(bound)?.get("_type")?.as_str())
}

/// The attributes of a structural class FLAT writes as a `_`-prefixed family
/// of the class's node.
///
/// `ENTRY.provider` is a `PARTY_PROXY`
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html#_entry_class>),
/// and Simplified Formats spells it `_provider` under the entry's node
/// (`docs/specs/its-rest/docs/simplified_formats/master05-rm_mapping.adoc`,
/// §OBSERVATION), the shape `family` spells `_other_participation` in.
/// `EVENT_CONTEXT.health_care_facility` is a `PARTY_IDENTIFIED`
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html#_event_context_class>),
/// spelled `_health_care_facility` under the `context` node (the same file,
/// the `EVENT_CONTEXT` section), and `EVENT_CONTEXT.end_time` is an optional
/// `DV_DATE_TIME` the same section spells `_end_time`.
/// `ELEMENT.null_flavour` is a `DV_CODED_TEXT`
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/data_structures.html#_element_class>)
/// the same file spells `_null_flavour` on the node the element shares with
/// its value, beside `_null_reason` (§ELEMENT); a tail reaches it through
/// [`crate::resolve::program::target::OpenehrTarget::tail_class`].
pub const FAMILIES: &[(&str, &str)] = &[
    ("ENTRY", "provider"),
    ("EVENT_CONTEXT", "health_care_facility"),
    ("EVENT_CONTEXT", "end_time"),
    ("ELEMENT", NULL_FLAVOUR),
];

/// The string attributes of a structural node that the Simplified Formats
/// write as the node's `_`-prefixed family and the engine reads as text.
///
/// `EVENT_CONTEXT.location` is a `String` (RM ehr, the `EVENT_CONTEXT`
/// class), spelled `_location` under the context
/// (`docs/specs/its-rest/docs/simplified_formats/master05-rm_mapping.adoc`,
/// the `EVENT_CONTEXT` table).
pub const FAMILY_TEXTS: &[(&str, &str)] = &[("EVENT_CONTEXT", "location")];

/// The date-time attributes of an entry a Web Template carries no node for.
///
/// Each row is the entry class and the tail that names the attribute; the
/// FLAT key comes from `openehr_sdt::flat::attribute_keys::attribute_key`.
///
/// `HISTORY.origin` is a `DV_DATE_TIME`
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/data_structures.html#_history_class>),
/// spelled `history_origin` under the observation's node, and `ACTION.time`
/// is a mandatory `DV_DATE_TIME`
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html#_action_class>),
/// spelled `time` under the action's node
/// (`docs/specs/its-rest/docs/simplified_formats/master05-rm_mapping.adoc`,
/// §OBSERVATION and §ACTION).
pub const ENTRY_TIMES: &[(&str, &str)] = &[("OBSERVATION", "data/origin"), ("ACTION", "time")];

/// Returns the FLAT key the date-time attribute `tail` of an `owner` entry is
/// written under, `None` when [`ENTRY_TIMES`] names no such attribute.
#[must_use]
pub fn entry_time_key(owner: &str, tail: &str) -> Option<&'static str> {
    ENTRY_TIMES
        .iter()
        .any(|&(entry, path)| entry == owner && path == tail)
        .then(|| attribute_key(owner, tail))
        .flatten()
        .map(|row| row.key)
}

/// The `PARTY_REF` attributes of a party node a party context maps although
/// no template node holds them, which the party build places on their node.
///
/// `ROLE.performer` is a mandatory `PARTY_REF` to "the Version container of
/// Actor playing the role" (RM Demographic IM, the `ROLE` class), and
/// `PARTY_RELATIONSHIP.target` names the other party of a relationship; an
/// operational template constrains no node for either. The relationship's
/// `source` is the party itself, which the party build writes. No
/// specification governs a party context: our own design.
pub const PARTY_REFS: &[(&str, &str)] = &[("ROLE", "performer"), ("PARTY_RELATIONSHIP", "target")];

/// Answers whether `rm_type` owns an attribute of [`PARTY_REFS`].
#[must_use]
pub fn holds_party_ref(rm_type: &str) -> bool {
    PARTY_REFS.iter().any(|&(owner, _)| owner == rm_type)
}

/// The identifying attributes of a structural node a mapping reads out of
/// openEHR although no template node holds them.
///
/// `LOCATABLE.uid` is a `UID_BASED_ID` (RM Common, the `LOCATABLE` class)
/// and `ACTION.instruction_details` names the `INSTRUCTION` by its
/// `instruction_id`, a `LOCATABLE_REF` (RM EHR, the `INSTRUCTION_DETAILS`
/// class). No specification governs reading them: our own design.
pub const IDENTITIES: &[(&str, &str)] = &[
    ("LOCATABLE", "uid"),
    ("ACTION", "instruction_details/instruction_id"),
];

/// The times of validity of a structural node a mapping reads out of openEHR
/// although no template node holds them.
///
/// `CONTACT.time_validity` is the "valid time interval for this contact
/// descriptor" (RM Demographic IM, the `CONTACT` class). No specification
/// governs reading it: our own design.
pub const VALIDITIES: &[(&str, &str)] = &[("CONTACT", "time_validity")];

/// The party that handled a node in the system it came from, which a mapping reads out of openEHR
/// although no template node holds it.
///
/// `FEEDER_AUDIT_DETAILS.provider` names "Optional provider(s) who created, committed, forwarded
/// or otherwise handled the item" (RM Common IM), and any `LOCATABLE` can have the audit, so one
/// result of a report can say who reported it. A run writes no such audit: whoever hands the
/// content over does. No specification governs reading it: our own design.
pub const HANDLERS: &[(&str, &str)] = &[(
    "LOCATABLE",
    "feeder_audit/originating_system_audit/provider",
)];

/// Returns the FLAT family a tail of [`carried::Carried::Family`] below an
/// `owner` node is written under, `None` when no FLAT key names the attribute.
#[must_use]
pub fn family_of(owner: &str, tail: &[&str]) -> Option<Vec<Segment>> {
    let row = attribute_key(owner, &tail.join("/"))?;
    Some(vec![Segment {
        name: row.key.to_owned(),
        index: None,
    }])
}

/// Returns the identifiers a party carries, as the container the model wants.
///
/// `NonEmptyVec` is the reference model's own container for an optional
/// non-empty list, so an empty list is the absent one rather than a present
/// list of nothing.
#[must_use]
pub fn identifiers(values: Vec<DvIdentifier>) -> Option<NonEmptyVec<DvIdentifier>> {
    NonEmptyVec::new(values).ok()
}

#[cfg(test)]
mod tests {
    use super::RmValue;
    use super::carried::Carried;
    use super::carried::carried;
    use super::entry_time_key;
    use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
    use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;

    #[test]
    fn a_code_phrase_writes_all_three_attributes_in_its_canonical_form() {
        let value = RmValue::CodePhrase(CodePhrase {
            terminology_id: TerminologyId {
                value: String::from("local"),
            },
            code_string: String::from("at0017"),
            preferred_term: Some(String::from("Working")),
        });
        let canonical = value.to_canonical().expect("a code phrase encodes");
        assert_eq!(
            canonical,
            serde_json::json!({
                "_type": "CODE_PHRASE",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "local"},
                "code_string": "at0017",
                "preferred_term": "Working"
            })
        );
        assert_eq!(
            RmValue::from_canonical("CODE_PHRASE", "/x", &canonical).expect("it reads back"),
            value
        );
    }

    #[test]
    fn a_date_time_keeps_its_text_byte_for_byte() {
        let value = RmValue::from_canonical(
            "DV_DATE_TIME",
            "/context/start_time",
            &serde_json::json!({"_type": "DV_DATE_TIME", "value": "2026-09-12T10:00:00+02:00"}),
        )
        .expect("the canonical form reads back");
        let canonical = value.to_canonical().expect("a date and time encodes");
        assert_eq!(
            canonical.get("value").and_then(serde_json::Value::as_str),
            Some("2026-09-12T10:00:00+02:00"),
            "the offset survives byte for byte"
        );
    }

    #[test]
    fn a_uid_reads_as_the_class_its_document_names() {
        let written = serde_json::json!({
            "_type": "OBJECT_VERSION_ID",
            "value": "5f0c2a9e-0000-4000-8000-000000000001::synthetic.example.org::1"
        });
        let value = RmValue::from_canonical("UID_BASED_ID", "/uid", &written)
            .expect("the canonical form reads back");
        assert_eq!(value.rm_type(), "UID_BASED_ID");
        assert_eq!(value.to_canonical().expect("a uid encodes"), written);
    }

    #[test]
    fn a_class_no_cell_carries_names_itself() {
        let error = RmValue::from_canonical("DV_MULTIMEDIA", "/x", &serde_json::Value::Null)
            .expect_err("no cell carries DV_MULTIMEDIA");
        assert!(
            error.to_string().contains("DV_MULTIMEDIA"),
            "the refusal names the class: {error}"
        );
    }

    #[test]
    fn a_coded_text_keeps_its_term_mappings_and_language() {
        let written = serde_json::json!({
            "_type": "DV_CODED_TEXT",
            "value": "Synthetic problem one",
            "mappings": [{
                "_type": "TERM_MAPPING",
                "match": "=",
                "target": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "SNOMED-CT"},
                    "code_string": "73211009"
                }
            }],
            "language": {
                "_type": "CODE_PHRASE",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "ISO_639-1"},
                "code_string": "en"
            },
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "local"},
                "code_string": "at0001"
            }
        });
        let value = RmValue::from_canonical("DV_CODED_TEXT", "/x", &written)
            .expect("the canonical form reads back");
        let canonical = value.to_canonical().expect("a coded text encodes");
        assert_eq!(canonical.get("mappings"), written.get("mappings"));
        assert_eq!(canonical.get("language"), written.get("language"));
    }

    #[test]
    fn a_defective_value_names_the_json_path_it_failed_at() {
        let error = RmValue::from_canonical(
            "DV_TEXT",
            "/x",
            &serde_json::json!({"_type": "DV_TEXT", "value": "text", "undeclared": 1}),
        )
        .expect_err("the strict reader refuses an undeclared key");
        assert!(
            core::error::Error::source(&error).is_some(),
            "the reader's refusal is the source: {error}"
        );
    }

    #[test]
    fn the_entry_provider_is_a_family() {
        assert_eq!(
            carried("EVALUATION", &["provider"]),
            Some(("ENTRY", Carried::Family))
        );
    }

    #[test]
    fn the_context_health_care_facility_is_a_family() {
        assert_eq!(
            carried("EVENT_CONTEXT", &["health_care_facility"]),
            Some(("EVENT_CONTEXT", Carried::Family))
        );
        assert_eq!(carried("EVENT_CONTEXT", &["participations"]), None);
    }

    #[test]
    fn the_context_end_time_is_a_family() {
        assert_eq!(
            carried("EVENT_CONTEXT", &["end_time"]),
            Some(("EVENT_CONTEXT", Carried::Family))
        );
    }

    #[test]
    fn the_history_origin_is_carried_on_an_observation_alone() {
        assert_eq!(
            carried("OBSERVATION", &["data", "origin"]),
            Some(("OBSERVATION", Carried::EntryTime))
        );
        assert_eq!(carried("EVALUATION", &["data", "origin"]), None);
        assert_eq!(carried("OBSERVATION", &["data", "period"]), None);
    }

    #[test]
    fn the_time_of_an_action_is_carried_on_an_action_alone() {
        assert_eq!(
            carried("ACTION", &["time"]),
            Some(("ACTION", Carried::EntryTime))
        );
        assert_eq!(entry_time_key("ACTION", "time"), Some("time"));
        assert_eq!(carried("INSTRUCTION", &["time"]), None);
    }
}
