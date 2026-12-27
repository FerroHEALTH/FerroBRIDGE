// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person or an organisation the record holds and this server cannot give, and
//! what each answer says of it.
//!
//! One such party must not take the others of a search or of a history with it, so
//! both give the others and name this one, as a search names an entry of a
//! composition it cannot give ([`crate::facade::handlers::not_given`]). What says
//! nothing of the party, such as a CDR or a terminology server that did not answer,
//! still ends the answer.
//!
//! A record that holds a date of death and says that the person has not died is told
//! apart. Neither is given, since nothing says which one holds. The person is not
//! given without `deceased[x]` either: R4 has it a modifier, and says that most
//! systems read its absence as alive
//! (<https://hl7.org/fhir/R4/patient-definitions.html#Patient.deceased_x_>). The
//! words give no value of the record. No specification says what such an answer
//! holds: our own design.

use fhir_types::codec::Object;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::functions::MappingCodeError;
use http::StatusCode;
use openehr_mapping_core::party::PartyClass;

use super::Fetched;
use super::Held;
use crate::cdr::demographic::Demographic;
use crate::facade::Facade;
use crate::facade::ingest::Cause;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;

/// What one party is given as in an answer that holds others.
#[derive(Debug)]
pub(crate) enum Given {
    /// Its resource.
    Resource(Object),
    /// Nothing, since the CDR reports it deleted.
    Deleted,
    /// Nothing, and the answer names it.
    Not(NotGiven),
}

/// A party the answer names and does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotGiven {
    /// The address of the resource, below the base.
    address: String,
    /// Why it is not given.
    why: Why,
}

/// Why a party is not given.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    /// Its death contradicts itself.
    DeathUnclear,
    /// Its record does not read as a party of its definition, or holds something
    /// the resource has no form for.
    Unreadable,
    /// It is of the template it names, which no mapping of this server reads.
    Unmapped(String),
    /// The CDR named it and does not hold it.
    Absent,
}

impl NotGiven {
    /// Returns the party at `address` that `refused` says cannot be given.
    ///
    /// # Errors
    ///
    /// Returns `refused` when it says nothing of the party.
    pub(crate) fn of(refused: Refused, address: &str) -> Result<Self, Refused> {
        let why = match refused.cause() {
            Some(Cause::DeathUnclear) => Why::DeathUnclear,
            Some(Cause::PartyUnreadable) => Why::Unreadable,
            _ => return Err(refused),
        };
        Ok(Self {
            address: String::from(address),
            why,
        })
    }

    /// Returns the party at `address`, which the CDR named and does not hold.
    pub(crate) fn absent(address: &str) -> Self {
        Self {
            address: String::from(address),
            why: Why::Absent,
        }
    }

    /// Returns the template of the party, when no mapping reads it.
    pub(super) fn unmapped(&self) -> Option<&str> {
        match self.why {
            Why::Unmapped(ref template) => Some(template),
            _ => None,
        }
    }

    /// Returns the issue a searchset names it by.
    pub(crate) fn matched(&self) -> Issue {
        self.said(Issue::warning, "matches and is not given")
    }

    /// Returns the issue the entry of a history says why it holds no resource by.
    pub(super) fn listed(&self) -> Issue {
        self.said(Issue::error, "is not given")
    }

    /// Returns the issue, of the severity `issue` makes, saying that the party is
    /// `left` and why.
    fn said(&self, issue: impl Fn(IssueType) -> Issue, left: &str) -> Issue {
        let address = &self.address;
        let (code, why) = match self.why {
            Why::DeathUnclear => (
                IssueType::Processing,
                String::from(
                    "the record holds a date of death and says that the person has not died. Read and correct the record in the CDR",
                ),
            ),
            Why::Unreadable => (
                IssueType::Processing,
                String::from(
                    "its record holds something this server cannot give. A read of it alone says what. Read and correct the record in the CDR",
                ),
            ),
            Why::Unmapped(ref template) => (
                IssueType::NotSupported,
                format!("it is a party of the template {template}, which this server does not map"),
            ),
            Why::Absent => (
                IssueType::NotFound,
                String::from(
                    "the CDR named it and holds it no longer, or did not find it when it was read",
                ),
            ),
        };
        issue(code)
            .diagnosing(format!("{address} {left}: {why}"))
            .at(address.as_str())
    }
}

/// Reads the party `uid` names, or the version it names, and maps it back as the
/// resource at `address`.
///
/// # Errors
///
/// Returns the refusal of a CDR or a terminology server that did not answer, which
/// says nothing of this party.
pub(crate) async fn given(
    (facade, loaded): (&Facade, &Loaded),
    (demographic, class): (Demographic<'_>, PartyClass),
    uid: &str,
    address: &str,
) -> Result<Given, Refused> {
    match super::fetch(demographic, class, uid).await {
        Ok(Fetched::Held(held)) => rendered((facade, loaded), address, &held).await,
        Ok(Fetched::Deleted) => Ok(Given::Deleted),
        Ok(Fetched::Absent(_)) => Ok(Given::Not(NotGiven::absent(address))),
        Err(refused) => NotGiven::of(refused, address).map(Given::Not),
    }
}

/// Maps the party `held` back as the resource at `address`.
///
/// # Errors
///
/// Returns the errors of [`given`].
pub(crate) async fn rendered(
    (facade, loaded): (&Facade, &Loaded),
    address: &str,
    held: &Held,
) -> Result<Given, Refused> {
    let programs = facade.programs();
    if !super::served(&programs, loaded, held) {
        let template = super::template_of(held).unwrap_or("(none)");
        return Ok(Given::Not(NotGiven {
            address: String::from(address),
            why: Why::Unmapped(String::from(template)),
        }));
    }
    let resource_type = loaded.program().resource().as_str();
    let id = held.version.versioned_object_id();
    let resource = match super::accept(&programs, loaded, (resource_type, id.value()), held) {
        Ok(accepted) => super::render(facade.renders(), &accepted).await,
        Err(refused) => Err(refused),
    };
    match resource {
        Ok(resource) => Ok(Given::Resource(resource)),
        Err(refused) => NotGiven::of(refused, address).map(Given::Not),
    }
}

/// Whether `error` ended the run because the death contradicts itself.
pub(super) fn is_death_unclear(error: &EngineError) -> bool {
    matches!(
        *error,
        EngineError::MappingCode { ref source, .. }
            if matches!(**source, MappingCodeError::DeathUnclear { .. })
    )
}

/// Returns the refusal of the person at `address`, whose death contradicts itself:
/// a `422`, since the server works and the record holds the person, so a `500` and a
/// `404` would both say something else.
pub(super) fn death_unclear(address: &str) -> Refused {
    let person = NotGiven {
        address: String::from(address),
        why: Why::DeathUnclear,
    };
    Refused::new(StatusCode::UNPROCESSABLE_ENTITY, person.listed()).with_cause(Cause::DeathUnclear)
}
