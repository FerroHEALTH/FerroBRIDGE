// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Who assigned a number: the one reading of an `HD`, which stands in the
//! assigning authority of a `CX` (CX.4), an `XCN` (XCN.9) and, as three
//! components, in an `EI` (EI.2 to EI.4).

/// An assigning authority, by what identifies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Authority<'a> {
    /// A universal id (HD.2) with its type (HD.3), which is empty when the
    /// message leaves it out.
    Universal {
        /// The universal id.
        id: &'a str,
        /// Its type.
        kind: &'a str,
    },
    /// A namespace id (HD.1) alone, "a locally defined coded value".
    Namespace(&'a str),
}

impl<'a> Authority<'a> {
    /// Returns the authority the `HD` names whose components `part` reads, from
    /// 1, `None` when it names none.
    ///
    /// The universal id identifies the authority wherever there is one, and the
    /// name beside it is not read: two senders can give one name to two
    /// authorities, and one authority two names. That it is the one read is our own design.
    // NOTE: HL7 v2.5 §2.A.33: "if all three components of the HD are valued, the entity identified by
    // the first component is the same as the entity identified by components two and three".
    #[must_use]
    pub fn of(part: impl Fn(usize) -> Option<&'a str>) -> Option<Self> {
        match part(2) {
            Some(id) => Some(Self::Universal {
                id,
                kind: part(3).unwrap_or_default(),
            }),
            None => part(1).map(Self::Namespace),
        }
    }

    /// Returns the URI of a universal id of the type `ISO` or `UUID` (HL7 table
    /// 0301), as the guide's `datatype-hd-to-uri` writes it, and `None` for any
    /// other, which has none.
    #[must_use]
    pub fn uri(&self) -> Option<String> {
        match self {
            Self::Universal { id, kind: "ISO" } => Some(format!("urn:oid:{id}")),
            Self::Universal { id, kind: "UUID" } => Some(format!("urn:uuid:{id}")),
            Self::Universal { .. } | Self::Namespace(_) => None,
        }
    }
}
