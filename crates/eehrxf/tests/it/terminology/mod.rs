// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The terminology rules: the transcoding of an openEHR text item, the
//! `required` bindings held against vendored expansions, the displays of a
//! received document, and a terminology server that fails closed.
//!
//! Every code system and code here is synthetic, under `example.org`
//! (RFC 6761 §6.5).

mod bindings;
mod displays;
mod ehn;
#[cfg(feature = "openehr")]
mod local;
#[cfg(feature = "laboratory")]
mod myhealth_bindings;
mod server;
#[cfg(feature = "openehr")]
mod system;
#[cfg(feature = "openehr")]
mod transcode;
mod translation;
#[cfg(feature = "openehr")]
mod version;
#[cfg(feature = "openehr")]
mod withheld;

use async_trait::async_trait;
use eehrxf::terminology::Candidate;
use eehrxf::terminology::Match;
use eehrxf::terminology::Operation;
use eehrxf::terminology::TerminologyError;
use eehrxf::terminology::TerminologyServer;
use fhir_types::r4::coding::Coding;
use fhir_types::r4::primitives::Code;
use fhir_types::r4::primitives::Uri;
use http::StatusCode;

/// A preferred code system.
pub(crate) const PREFERRED: &str = "http://example.org/fhir/CodeSystem/preferred";

/// The concept map the scripted server translates with, at its version.
pub(crate) const MAP: &str = "http://example.org/fhir/ConceptMap/local-to-preferred|1.0.0";

/// A code system no deployment prefers.
pub(crate) const LOCAL: &str = "http://example.org/fhir/CodeSystem/local";

/// What the scripted server answers every operation with.
#[derive(Debug, Clone)]
pub(crate) enum Script {
    /// `$translate` answers these matches, each an equivalence, a system
    /// and a code.
    Translate(Vec<(&'static str, &'static str, &'static str)>),
    /// `$translate` answers each entry whose source system, source code and
    /// target system are asked as an `equivalent` match to its code, and no
    /// match to anything else; `$validate-code` answers that no concept is a
    /// member.
    #[cfg_attr(
        not(all(feature = "openehr", feature = "patient-summary")),
        expect(dead_code, reason = "only the EPS sections suite scripts a map")
    )]
    Map(Vec<Mapped>),
    /// `$lookup` answers this display.
    Display(&'static str),
    /// `$validate-code` answers this result.
    Valid(bool),
    /// `$translate` answers no match, and `$lookup` this English
    /// designation.
    Unmapped(&'static str),
    /// The registry holds these code systems, each a name and its address, and
    /// `$translate` answers no match.
    Registry(&'static [(&'static str, &'static str)]),
    /// Every operation is refused with this status.
    Refuse(StatusCode),
    /// `$translate` answers these matches, as [`Script::Translate`], each
    /// carrying `display` where it is given, and `$lookup` answers
    /// `designation`: a Dutch (`nl`) designation or none, or a refusal with
    /// a status.
    Designate {
        /// The matches, each an equivalence, a system and a code.
        matches: Vec<(&'static str, &'static str, &'static str)>,
        /// The display each matched coding carries.
        display: Option<&'static str>,
        /// The Dutch designation, or the refusal's status.
        designation: Result<Option<&'static str>, StatusCode>,
    },
}

/// One entry of [`Script::Map`]: the source system, the source code, the
/// target system and the target code.
pub(crate) type Mapped = (&'static str, &'static str, &'static str, &'static str);

/// A terminology server that answers from a script.
#[derive(Debug, Clone)]
pub(crate) struct Scripted(pub(crate) Script);

impl Scripted {
    /// The refusal of `operation` the script gives, for an operation it
    /// does not answer.
    fn refusal(&self, operation: Operation) -> TerminologyError {
        let status = match self.0 {
            Script::Refuse(status) => status,
            _ => StatusCode::NOT_IMPLEMENTED,
        };
        TerminologyError::Status { operation, status }
    }
}

#[async_trait]
impl TerminologyServer for Scripted {
    async fn translate(
        &self,
        system: &str,
        code: &str,
        target: &str,
    ) -> Result<Vec<Match>, TerminologyError> {
        if matches!(self.0, Script::Unmapped(_) | Script::Registry(_)) {
            return Ok(Vec::new());
        }
        if let Script::Map(entries) = &self.0 {
            return Ok(entries
                .iter()
                .filter(|(from, value, to, _)| *from == system && *value == code && *to == target)
                .map(|(_, _, to, mapped)| Match {
                    equivalence: Some(String::from("equivalent")),
                    concept: Some(coding(to, mapped)),
                    source: Some(MAP.to_owned()),
                })
                .collect());
        }
        let (matches, display) = match &self.0 {
            Script::Translate(matches) => (matches, None),
            Script::Designate {
                matches, display, ..
            } => (matches, *display),
            _ => return Err(self.refusal(Operation::Translate)),
        };
        Ok(matches
            .iter()
            .map(|(equivalence, system, code)| Match {
                equivalence: Some((*equivalence).to_owned()),
                concept: Some(Coding {
                    display: display.map(Into::into),
                    ..coding(system, code)
                }),
                source: Some(MAP.to_owned()),
            })
            .collect())
    }

    async fn lookup(&self, _system: &str, _code: &str) -> Result<String, TerminologyError> {
        let Script::Display(display) = self.0 else {
            return Err(self.refusal(Operation::Lookup));
        };
        Ok(display.to_owned())
    }

    async fn designation(
        &self,
        _system: &str,
        _code: &str,
        language: &str,
    ) -> Result<Option<String>, TerminologyError> {
        match &self.0 {
            Script::Unmapped(english) => Ok((language == "en").then(|| (*english).to_owned())),
            Script::Designate {
                designation: Ok(dutch),
                ..
            } => Ok(dutch.filter(|_| language == "nl").map(str::to_owned)),
            Script::Designate {
                designation: Err(status),
                ..
            } => Err(TerminologyError::Status {
                operation: Operation::Lookup,
                status: *status,
            }),
            _ => Err(self.refusal(Operation::Lookup)),
        }
    }

    async fn validate_code(
        &self,
        _value_set: &str,
        _concept: &Candidate,
    ) -> Result<bool, TerminologyError> {
        match &self.0 {
            Script::Valid(result) => Ok(*result),
            Script::Map(_) => Ok(false),
            _ => Err(self.refusal(Operation::ValidateCode)),
        }
    }

    async fn systems_named(&self, name: &str) -> Result<Vec<String>, TerminologyError> {
        match &self.0 {
            Script::Registry(held) => Ok(held
                .iter()
                .filter(|(known, _)| *known == name)
                .map(|(_, uri)| (*uri).to_owned())
                .collect()),
            Script::Refuse(_) => Err(self.refusal(Operation::Registry)),
            _ => Ok(Vec::new()),
        }
    }
}

/// A coding of `system` and `code`.
pub(crate) fn coding(system: &str, code: &str) -> Coding {
    Coding {
        system: Some(Uri::from(system)),
        code: Some(Code::from(code)),
        ..Coding::default()
    }
}
