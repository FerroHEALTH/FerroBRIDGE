// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a laboratory document holds and links to nothing the record is made of.
//!
//! No specification governs what a reader says of it: our own design.

use core::fmt;

/// An entry of a laboratory document that the record holds nothing of.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unlinked {
    /// A result that no report of the `Composition` lists, though another report of the
    /// document can.
    Result {
        /// The result, by the `fullUrl` of its entry or its type and id.
        name: String,
    },
    /// A report that is not one the document is stored with.
    Report {
        /// The report, by the `fullUrl` of its entry or its type and id.
        name: String,
    },
}

impl fmt::Display for Unlinked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Result { ref name } => write!(
                f,
                "the document holds the result {name} and no report that is linked to the Composition lists it, so the record does not hold it: name it in DiagnosticReport.result of the report it belongs to, and link that report to the Composition"
            ),
            Self::Report { ref name } => write!(
                f,
                "the document holds the report {name} and is stored with another one, so the record holds nothing that this one alone states: name it in a section of the Composition, or send it in a document of its own"
            ),
        }
    }
}
