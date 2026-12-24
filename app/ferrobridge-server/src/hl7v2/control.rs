// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The place a sender marks a quality control in, where it is not one of the
//! standard's.
//!
//! HL7 v2.5.1 §13.5.3 has a control named by its specimen role, which
//! [`origin::other_specimen`](crate::hl7v2::origin::other_specimen) reads. A
//! sender that writes the mark elsewhere is only known by its own document,
//! so its source says where. No specification governs this: our own design.

use ferrobridge_hl7v2::parse::Message;
use serde::Deserialize;

use crate::hl7v2::origin::OtherSpecimen;

/// One place whose value says that a message is a quality control.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlMark {
    /// The segment, such as `OBR`.
    pub segment: String,
    /// The field, from 1.
    pub field: usize,
    /// The component, from 1.
    pub component: usize,
    /// The value that marks a control.
    pub value: String,
}

impl Default for ControlMark {
    fn default() -> Self {
        Self {
            segment: String::new(),
            field: 0,
            component: 1,
            value: String::new(),
        }
    }
}

impl ControlMark {
    /// Returns what makes the mark unusable, `None` when nothing does.
    #[must_use]
    pub fn fault(&self) -> Option<&'static str> {
        if !is_segment_id(&self.segment) {
            Some("control_marks names no segment id")
        } else if self.field == 0 || self.component == 0 {
            Some("control_marks counts its field and component from 1")
        } else if self.value.is_empty() {
            Some("control_marks names no value")
        } else {
            None
        }
    }
}

/// Returns whether `id` has the form of a segment id: three upper-case
/// letters or digits, a letter first (HL7 v2.5.1 §2.5.2, "Z" ids included).
fn is_segment_id(id: &str) -> bool {
    id.len() == 3
        && id.starts_with(|first: char| first.is_ascii_uppercase())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

/// Returns the first place of `message` that one of `marks` says is a
/// control's.
#[must_use]
pub fn marked(message: &Message, marks: &[ControlMark]) -> Option<OtherSpecimen> {
    marks.iter().find_map(|mark| {
        let segments = message
            .segments()
            .iter()
            .filter(|segment| segment.id() == mark.segment);
        (1_usize..)
            .zip(segments)
            .find(|(_, segment)| {
                segment.field(mark.field).is_some_and(|field| {
                    field.repetitions().iter().any(|repetition| {
                        repetition
                            .component(mark.component)
                            .and_then(|component| component.subcomponent(1))
                            .is_some_and(|value| value == mark.value)
                    })
                })
            })
            .map(|(sequence, _)| OtherSpecimen {
                at: (mark.segment.clone(), sequence, mark.field),
                role: mark.value.clone(),
            })
    })
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{ControlMark, marked};

    fn mark() -> ControlMark {
        ControlMark {
            segment: String::from("OBR"),
            field: 15,
            value: String::from("Q"),
            ..ControlMark::default()
        }
    }

    #[test]
    fn the_place_a_source_names_marks_a_control_and_no_other_does() {
        let found = |source: &str| {
            let text = format!(
                "MSH|^~\\&|LAB|NORTHLAB|||20260925143000||ORU^R01|1|P|2.4\r\
                 OBR|1|||PANEL|||||||||||BLD\rOBR|2|||PANEL|||||||||||{source}\r"
            );
            let message = lex(&text, Charset::Ascii)
                .expect("the message lexes")
                .message;
            marked(&message, &[mark()]).map(|specimen| specimen.at)
        };
        assert_eq!(found("Q"), Some((String::from("OBR"), 2, 15)));
        assert_eq!(found("Q^Control"), Some((String::from("OBR"), 2, 15)));
        for patient in ["", "BLD", "BLD^Q", "q"] {
            assert_eq!(found(patient), None, "{patient:?}");
        }
    }

    #[test]
    fn a_mark_that_names_no_place_or_no_value_is_a_fault() {
        assert_eq!(mark().fault(), None);
        let broken = [
            ControlMark {
                segment: String::from("obr"),
                ..mark()
            },
            ControlMark {
                segment: String::new(),
                ..mark()
            },
            ControlMark { field: 0, ..mark() },
            ControlMark {
                component: 0,
                ..mark()
            },
            ControlMark {
                value: String::new(),
                ..mark()
            },
        ];
        for mark in broken {
            assert!(mark.fault().is_some(), "{mark:?}");
        }
    }
}
