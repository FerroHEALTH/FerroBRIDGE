// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the ORC and the SPM of an order stand beside its OBR.
//!
//! A report by order (`ORU_R01`) has the ORC before the OBR and the specimen
//! after the results. In a report by specimen or container (`OUL_R22`,
//! `OUL_R23`) the specimen comes first and its orders follow, and in both of
//! those and in `OUL_R24` the ORC comes after the OBR (HL7 v2.5.1 §7.3). That
//! holds for every version the parser has a tree of.

use ferrobridge_hl7v2::parse::{Message, Segment};

/// How the segments of an order follow each other in a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    /// Whether the ORC of an order stands after its OBR.
    pub(super) control_follows: bool,
    /// Whether a specimen stands before the orders made of it.
    pub(super) specimen_leads: bool,
}

impl Layout {
    /// Returns the layout of `message`, by its type and event (MSH-9).
    pub(super) fn of(message: &Message) -> Self {
        let event = message
            .message_type(2)
            .filter(|_| message.message_type(1) == Some("OUL"));
        Self {
            control_follows: matches!(event, Some("R22" | "R23" | "R24")),
            specimen_leads: matches!(event, Some("R22" | "R23")),
        }
    }

    /// Whether the results after `segment` are of another order than those before it.
    // NOTE: HL7 v2.5.1 §9.5.2 has the parts of a document after its header (TXA), and they are no
    // results of the order the document is about.
    pub(super) fn opens(self, segment: &Segment) -> bool {
        match segment.id() {
            "OBR" | "TXA" => true,
            "ORC" => !self.control_follows,
            "SPM" => self.specimen_leads,
            _ => false,
        }
    }

    /// Returns the SPM segments of the order whose OBR is the segment at `index` of `message`.
    pub(super) fn specimens_of(self, message: &Message, index: usize) -> Vec<&Segment> {
        let segments = message.segments();
        let is_specimen = |segment: &&Segment| segment.id() == "SPM";
        if self.specimen_leads {
            let before = segments.iter().take(index);
            return before.rev().find(is_specimen).into_iter().collect();
        }
        let after = segments.iter().skip(index.saturating_add(1));
        let own = after.take_while(|segment| segment.id() != "OBR");
        own.filter(is_specimen).collect()
    }
}
