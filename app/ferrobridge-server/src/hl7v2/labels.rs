// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an HL7 v2 message says of who may see its content, which the record has
//! no place for ([`fhirconnect::engine::kept::labels`]).
//!
//! The content is care that was given, so it is stored, and the sender is told
//! that the record does not restrict it. No specification governs that: our own
//! design.

use ferrobridge_hl7v2::parse::Location;
use ferrobridge_hl7v2::parse::Message;

use crate::hl7v2::times::counted;

/// What the sender is told of a restriction.
pub(super) const UNRESTRICTED: &str = "this says who may see the content of the message (confidentiality or protection): the record has no place for it, so the content is stored without that restriction. Restrict the access to it in the record itself";

/// Returns where `message` restricts who may see its content.
///
/// The fields are those of HL7 v2.9: MSH-26 and ORC-28, where the levels that
/// are no higher than the usual one say nothing more, the indicators PD1-12 and
/// PV2-22, and the restriction of an ARV.
pub(super) fn restricted(message: &Message) -> Vec<Location> {
    counted(message)
        .filter_map(|(sequence, segment)| {
            let said = |field: usize| {
                segment
                    .text(field)
                    .map(str::trim)
                    .filter(|it| !it.is_empty())
            };
            let yes = |field: usize| said(field) == Some("Y");
            let above = |field: usize, usual: &[&str]| {
                said(field).is_some_and(|level| !usual.contains(&level))
            };
            // NOTE: HL7 v3 Confidentiality orders U, L, M and N at or below normal, which MSH-26 uses
            // (table 0952), and table 0177 has U, "Usual control".
            let field = match segment.id() {
                "MSH" => Some(26).filter(|field| above(*field, &["U", "L", "M", "N"])),
                "ORC" => Some(28).filter(|field| above(*field, &["U"])),
                "PD1" => Some(12).filter(|field| yes(*field)),
                "PV2" => Some(22).filter(|field| yes(*field)),
                "ARV" => Some(3).filter(|field| said(*field).is_some()),
                _ => None,
            }?;
            Some(Location::segment(segment.id(), sequence).with_field(field))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::restricted;

    /// Where the message of `segments` restricts its content.
    fn found(segments: &[&str]) -> Vec<String> {
        let mut message =
            String::from("MSH|^~\\&|LAB|EAST|EHR|NORTH|20260925||ORU^R01|M-1|P|2.5.1\r");
        for segment in segments {
            message.push_str(segment);
            message.push('\r');
        }
        let lexed = lex(&message, Charset::Ascii).expect("the message lexes");
        let found = restricted(&lexed.message);
        found.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_restriction_is_found_where_the_message_states_it() {
        let blank = "|".repeat(27);
        let restricted = format!("ORC{blank}|V^Very restricted^HL70177");
        let visit = format!("PV2{}|Y", "|".repeat(21));
        assert_eq!(
            vec!["ORC[1]-28", "PV2[1]-22", "ARV[1]-3"],
            found(&[&restricted, &visit, "ARV|1|A|DEM^Demographics^HL70717"])
        );
    }

    #[test]
    fn usual_control_and_no_protection_say_nothing_more() {
        let usual = format!("ORC{}|U^Usual control^HL70177", "|".repeat(27));
        let open = format!("PV2{}|N", "|".repeat(21));
        assert_eq!(Vec::<String>::new(), found(&[&usual, &open]));
    }
}
