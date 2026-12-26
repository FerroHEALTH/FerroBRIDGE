// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the HL7 v2 face's routes on the operator API answer.
//!
//! `GET /operator/hl7v2` answers today's messages by type,
//! `GET /operator/hl7v2/concept-maps` the `ConceptMap` directory, and
//! `POST /operator/hl7v2/transform` the dry run of one message.
//!
//! The document names every map the face runs, the v2-to-FHIR guide's
//! generated maps with FerroBRIDGE's corrections over them: its id,
//! canonical url and title, its kind, what it maps from and to, where it
//! came from, how many rows it holds and how many messages it served since
//! the bridge started, and it carries no message content. The dry run
//! answers the Bundle of the message the operator posted, and the bridge
//! keeps none of it. No specification governs these documents: our own
//! design.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What `GET /operator/hl7v2` answers with: today's messages since local
/// midnight of the bridge.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Today {
    /// The instant the bridge read the document, RFC 3339.
    pub at: String,
    /// The messages the face acknowledged.
    pub messages: u64,
    /// Those it answered `AE` or `AR`.
    pub refused: u64,
    /// The messages by type, the type with the most first.
    pub types: Vec<MessageType>,
}

/// Today's messages of one type.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageType {
    /// The message code and trigger event of MSH-9, as `ORU^R01`; `null`
    /// for a header with none.
    pub r#type: Option<String>,
    /// The messages answered `AA`.
    pub accepted: u64,
    /// The messages answered `AE` or `AR`.
    pub refused: u64,
    /// The instant the last one was answered, RFC 3339.
    pub last: Option<String>,
}

/// What `GET /operator/hl7v2/concept-maps` answers with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConceptMaps {
    /// Since when the face counts the messages each map served: the instant
    /// it started, RFC 3339 UTC.
    pub counted_since: String,
    /// Every map, by id.
    pub maps: Vec<ConceptMap>,
}

/// One `ConceptMap` the face runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConceptMap {
    /// The id.
    pub id: String,
    /// The canonical url.
    pub url: String,
    /// The title, when the map carries one.
    pub title: Option<String>,
    /// The kind, from the first word of the id.
    pub kind: Kind,
    /// Where the map came from.
    pub origin: Origin,
    /// What the map maps from and to: one entry per group of a table map,
    /// one for any other map.
    pub ends: Vec<Ends>,
    /// The rows the face reads from the map; a table map's rows are
    /// answered by the terminology server and count none.
    pub rows: u64,
    /// The messages whose mapping applied the map since
    /// [`ConceptMaps::counted_since`].
    pub messages: u64,
}

/// The kind of a `ConceptMap`, from the first word of its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// `message-`: a message structure to a Bundle.
    Message,
    /// `segment-`: a segment to one resource.
    Segment,
    /// `datatype-`: a data type to a FHIR type.
    Datatype,
    /// `table-`: a v2 table to a code system.
    Table,
    /// Any other id.
    Other,
}

/// Where a `ConceptMap` came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// The guide.
    Guide,
    /// A FerroBRIDGE correction that adds a map the guide lacks.
    Supplement,
    /// A FerroBRIDGE correction that replaces a map of the guide.
    Override,
}

/// What one map, or one group of a table map, maps from and to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ends {
    /// The source: a message type, segment or data type as the id names it,
    /// or a table map group's source code system.
    pub source: String,
    /// The target: a FHIR type as the id names it, or a table map group's
    /// target code system.
    pub target: String,
}

/// What `POST /operator/hl7v2/transform` answers with: one message run down
/// the face's path, up to the commit, as a dry run.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transformed {
    /// The message code and trigger event of MSH-9, as `ORU^R01`, when the
    /// header names one.
    pub message_type: Option<String>,
    /// The message structure the parse grouped the message by, as
    /// `ORU_R01`, once it parsed.
    pub structure: Option<String>,
    /// MSH-12, the version the message names.
    pub version: Option<String>,
    /// The MLLP source MSH-3 and MSH-4 route the message to, by name, when
    /// an enabled route takes it.
    pub source: Option<String>,
    /// The acknowledgment the listener answers without committing, when it
    /// refuses the message.
    pub refused: Option<Refused>,
    /// The counted outcomes of the guide's run by kind, once it ran.
    pub outcomes: BTreeMap<String, u64>,
    /// The message Bundle the guide wrote, with the source's edits, as its
    /// JSON text, once the run and its checks passed.
    pub bundle: Option<Box<serde_json::value::RawValue>>,
}

/// Names whether the dry run wrote a Bundle and never prints it, since a
/// Bundle holds the values of the message.
impl std::fmt::Debug for Transformed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transformed")
            .field("message_type", &self.message_type)
            .field("structure", &self.structure)
            .field("version", &self.version)
            .field("source", &self.source)
            .field("refused", &self.refused)
            .field("outcomes", &self.outcomes)
            .field("bundle", &self.bundle.as_ref().map(|_bundle| "redacted"))
            .finish()
    }
}

/// The acknowledgment of a message the listener refuses before it commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refused {
    /// The acknowledgment code.
    pub code: Acknowledgment,
    /// Its errors, one `ERR` each.
    pub errors: Vec<AckError>,
}

/// The acknowledgment code of a refusal (HL7 v2.5.1 chapter 2 §2.9.2.2,
/// table 0008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Acknowledgment {
    /// `AE`: the message is refused for its content.
    #[serde(rename = "AE")]
    Error,
    /// `AR`: the message is refused for reasons unrelated to its content.
    #[serde(rename = "AR")]
    Reject,
}

/// One `ERR` of an acknowledgment (HL7 v2.9 chapter 2 §2.14.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AckError {
    /// ERR-2, the location, as `PID[1]-3`, when the error has one.
    pub location: Option<String>,
    /// ERR-3, the table 0357 code.
    pub code: String,
    /// ERR-8, the text, which names no value of the message.
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::{
        AckError, Acknowledgment, ConceptMap, ConceptMaps, Ends, Kind, Origin, Refused, Transformed,
    };

    #[test]
    fn the_document_round_trips_through_its_json() {
        let document = ConceptMaps {
            counted_since: String::from("2026-11-03T09:00:00Z"),
            maps: vec![ConceptMap {
                id: String::from("segment-pid-to-patient"),
                url: String::from(
                    "http://hl7.org/fhir/uv/v2mappings/ConceptMap/segment-pid-to-patient",
                ),
                title: Some(String::from("Segment PID to Patient Map")),
                kind: Kind::Segment,
                origin: Origin::Guide,
                ends: vec![Ends {
                    source: String::from("pid"),
                    target: String::from("patient"),
                }],
                rows: 31,
                messages: 2,
            }],
        };
        let json = serde_json::to_value(&document).expect("the document serializes");
        assert_eq!(json["maps"][0]["kind"], "segment");
        assert_eq!(json["maps"][0]["origin"], "guide");
        let back: ConceptMaps = serde_json::from_value(json).expect("the document reads back");
        assert_eq!(back, document);
    }

    #[test]
    fn a_refused_dry_run_names_its_code_as_the_acknowledgment_spells_it() {
        let refused = Transformed {
            message_type: Some(String::from("ORU^R01")),
            version: Some(String::from("2.5.1")),
            refused: Some(Refused {
                code: Acknowledgment::Reject,
                errors: vec![AckError {
                    location: None,
                    code: String::from("203"),
                    text: String::from("MSH-12 names no HL7 version this server has the tables of"),
                }],
            }),
            ..Transformed::default()
        };
        let json = serde_json::to_value(&refused).expect("the document serializes");
        assert_eq!(json["refused"]["code"], "AR");
        assert_eq!(json["bundle"], serde_json::Value::Null);
        let back: Transformed = serde_json::from_value(json).expect("the document reads back");
        assert_eq!(back.refused, refused.refused);
        assert_eq!(back.version.as_deref(), Some("2.5.1"));
    }
}
