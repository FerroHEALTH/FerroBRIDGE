// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferrobridge forget`: an operator has the bridge forget one thing that was erased
//! (GDPR Art 17, <https://eur-lex.europa.eu/eli/reg/2016/679/oj>).
//!
//! It is for a deployment that does not follow the change feed of the CDR, for what was
//! erased before the bridge followed it, and for a restored backup. It runs what the
//! feed runs ([`crate::identity::forget::forget`]), so a repeat changes nothing. The CDR
//! or the patient index is asked first and has to say that it holds nothing any more:
//! the command erases there nothing itself. What it answers does not depend on whether
//! the bridge held anything. No specification governs this: our own design.

use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

use http::StatusCode;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::error::InvalidInput;
use ihe_iti::pixm::identifier::SourceIdentifier;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_its::rest::generated::ehr::client::EhrGetByIdOutcome;
use secrecy::{ExposeSecret as _, SecretString};

use crate::audit::AccessLog;
use crate::cdr::CdrClient;
use crate::cdr::error::CdrError;
use crate::cdr::ids::{EhrId, IdError};
use crate::cdr::query::QueryPageError;
use crate::cli::{Forget, Order};
use crate::config::Settings;
use crate::etl::deletions::{self, Presence};
use crate::identity::erased::{Erased, Forgets as _};
use crate::identity::forget::{self, ForgetError};
use crate::identity::state::StateStore;
use crate::identity::store::StoreError;
use crate::identity_source::{IdentitySource, PseudonymError, Running, StartError};
use crate::operator::journal::{Journal, Noted};
use crate::settings::{FileOwned, Registers};
use crate::store::Store;

/// What the command never reaches, for the operator to see to.
pub const NOT_REACHED: &str = "It does not reach:\n\
    - the CDR and the patient index: erase there first;\n\
    - the OMOP database: `ferrobridge etl run` or the incremental load removes rows there, as [etl] deletions says;\n\
    - the systems the outbound lanes delivered to;\n\
    - App State, launch Tasks and health links kept under the address of a Patient party;\n\
    - the audit records, here and in the audit repository, which stay whole;\n\
    - backups of the state store: run this again after a restore.";

/// Why the command stopped. Nothing was forgotten, unless the error says otherwise.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ErasureError {
    /// A section of the configuration is missing.
    #[error("`forget` needs {0}")]
    Missing(&'static str),
    /// Who asks for it, or why, is not said.
    #[error("{0} is empty: the record of this step needs it")]
    Unsaid(&'static str),
    /// The EHR id cannot be one.
    #[error("this cannot be the id of an EHR")]
    EhrId(#[source] IdError),
    /// The composition is not named by its container.
    #[error(
        "this cannot be the uid of a composition: name it without `::` and what follows, so with every version"
    )]
    Composition,
    /// The patient number could not be read.
    #[error("the patient number could not be read")]
    NumberFile(#[source] std::io::Error),
    /// The file holds nothing but white space.
    #[error("the file holds no patient number")]
    NoNumber,
    /// The file holds more than one line.
    #[error("the file holds more than one line: it takes one patient number and nothing else")]
    ManyLines,
    /// The number and its system cannot be an identifier.
    #[error("the system or the number cannot be those of a patient")]
    Number(#[source] InvalidInput),
    /// The reason names the patient.
    #[error("the reason holds the patient number: say why without it, since the reason is kept")]
    NumberInReason,
    /// The state store did not open.
    #[error("the state store could not be opened")]
    Store(#[source] Box<crate::store::StoreError>),
    /// The identity map could not be read.
    #[error("the identity map could not be read")]
    Map(#[source] StoreError),
    /// What reaches the replicas' pseudonym caches could not be prepared.
    #[error("the pseudonym caches of the replicas could not be reached")]
    Cache(#[from] StartError),
    /// The CDR client could not be built, or the CDR did not answer.
    #[error("the CDR did not say whether it still holds this")]
    Cdr(#[source] Box<CdrError>),
    /// The CDR did not answer the query for a composition.
    #[error("the CDR did not say whether it still holds this composition")]
    Query(#[source] Box<QueryPageError>),
    /// The CDR still holds it.
    #[error(
        "the CDR still holds this, or a deleted version of it: erase it there first, then run this again"
    )]
    Held,
    /// Nothing shows that this is the CDR the bridge writes to.
    #[error(
        "the bridge keeps no other EHR, so nothing shows that this is the right CDR: name an EHR it does hold with --control-ehr"
    )]
    NoControl,
    /// The CDR holds no EHR that would show it is the right one.
    #[error(
        "the CDR holds none of the other EHRs it was asked for ({0}), so it may be the wrong CDR or the wrong path: compare the address above, and when it is right name an EHR it does hold with --control-ehr"
    )]
    Unproven(usize),
    /// The access-record lane did not open.
    #[error("the audit records of the health links that end cannot be kept")]
    Audit(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The patient index did not answer.
    #[error("the patient index did not say whether it knows a patient by this number")]
    Index(#[source] Box<PseudonymError>),
    /// The patient index knows a patient by the number.
    #[error(
        "the patient index knows a patient by this number: delete the patient there first, or leave the number when it is another patient's by now"
    )]
    Known,
    /// Something of it still waits for a person.
    #[error("a person has to settle this first, since it may be another patient's: {}", .0.join(", "))]
    Unsettled(Vec<String>),
    /// The step could not be recorded beforehand.
    #[error("the step could not be recorded, so it was not taken")]
    Unrecorded(#[source] sqlx::Error),
    /// Forgetting did not finish.
    #[error("not everything was forgotten: run this again")]
    Forget(#[from] ForgetError),
}

/// What an operator names.
#[derive(Debug, Clone)]
pub enum Named {
    /// An EHR.
    Ehr {
        /// The EHR.
        ehr: EhrId,
        /// An EHR the operator says the CDR holds.
        control: Option<EhrId>,
    },
    /// A composition, with every version of it.
    Composition {
        /// Its version container.
        container: HierObjectId,
        /// An EHR the operator says the CDR holds.
        control: Option<EhrId>,
    },
    /// A patient, by a number of theirs.
    Patient(SourceIdentifier),
}

/// Returns `text` as a store holds an id: a UUID in lower case, anything else as it is.
fn as_stored(text: &str) -> String {
    let text = text.trim();
    // NOTE: ITS-REST only recommends a UUID, so an id that is none legitimately stays as it is.
    text.parse::<uuid::Uuid>()
        .map_or_else(|_other| text.to_owned(), |uuid| uuid.to_string())
}

/// Returns the EHR `text` names.
fn ehr_named(text: &str) -> Result<EhrId, ErasureError> {
    EhrId::new(&as_stored(text)).map_err(ErasureError::EhrId)
}

/// Returns the number in the file `path`, or on standard input for `-`, without the white
/// space and the byte order mark around it: with them it is a number nobody has.
fn number_in(path: &Path) -> Result<SecretString, ErasureError> {
    let read = if path == Path::new("-") {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map(|_length| text)
    } else {
        std::fs::read_to_string(path)
    };
    let text = read.map_err(ErasureError::NumberFile)?;
    let number = text.trim_matches(|one: char| one.is_whitespace() || one == '\u{feff}');
    if number.is_empty() {
        return Err(ErasureError::NoNumber);
    }
    if number.contains(['\r', '\n']) {
        return Err(ErasureError::ManyLines);
    }
    Ok(SecretString::from(number))
}

impl Named {
    /// Returns what `command` names, with who asks for it and why.
    ///
    /// # Errors
    ///
    /// Returns [`ErasureError`] for an id or a number that cannot be one, a number that
    /// cannot be read, an operator or a reason that is empty, and a reason that holds the
    /// number.
    pub fn of(command: &Forget) -> Result<(Self, Order), ErasureError> {
        let (named, order) = match command {
            Forget::Ehr {
                ehr_id,
                order,
                control_ehr,
            } => {
                let ehr = ehr_named(ehr_id)?;
                let control = control_ehr.as_deref().map(ehr_named).transpose()?;
                (Self::Ehr { ehr, control }, order)
            }
            Forget::Composition {
                uid,
                order,
                control_ehr,
            } => {
                let container = as_stored(uid);
                if container.contains("::") {
                    return Err(ErasureError::Composition);
                }
                let container =
                    HierObjectId::new(container).map_err(|_refused| ErasureError::Composition)?;
                let control = control_ehr.as_deref().map(ehr_named).transpose()?;
                (Self::Composition { container, control }, order)
            }
            Forget::Patient {
                system,
                number_file,
                order,
            } => {
                let number = number_in(number_file)?;
                if order.reason.contains(number.expose_secret()) {
                    return Err(ErasureError::NumberInReason);
                }
                let number =
                    SourceIdentifier::new(system.as_str(), number).map_err(ErasureError::Number)?;
                (Self::Patient(number), order)
            }
        };
        for (name, said) in [("--operator", &order.operator), ("--reason", &order.reason)] {
            if said.trim().is_empty() {
                return Err(ErasureError::Unsaid(name));
            }
        }
        Ok((named, order.clone()))
    }

    /// Returns who was asked, what the answer can also mean, and what goes: the same words
    /// whether the bridge holds anything or not.
    #[must_use]
    pub const fn takes(&self) -> &'static str {
        match self {
            Self::Ehr { .. } => {
                "The CDR answers that it does not hold this EHR. It answers the same for a record this client may not read, so make sure that it was erased.\n\n\
                 This removes from the state store, for the EHR and each composition in it:\n\
                 - the ids and identifiers of its resources, where each came from, and whose EHR it was;\n\
                 - the patient numbers its compositions came in under;\n\
                 - what HL7 v2 messages told of its visits, letters, results, vaccinations and allergies, and the claims of messages for it;\n\
                 - its entries in the failures queue;\n\
                 - the App State, the launch Tasks and the health links under the pseudonym of its patient.\n\
                 What is known of a death stays until the number of the patient is forgotten."
            }
            Self::Composition { .. } => {
                "The CDR answers that it does not hold this composition. It answers the same for a record this client may not read, so make sure that it was erased.\n\n\
                 This removes from the state store:\n\
                 - the ids and identifiers of its resources, and where each came from;\n\
                 - the patient numbers it came in under;\n\
                 - what HL7 v2 messages told of it: its visit, letter, results, vaccinations and allergies;\n\
                 - its entries in the failures queue."
            }
            Self::Patient(_) => {
                "The patient index answers that it knows nobody by this number.\n\n\
                 This removes from the state store:\n\
                 - the number, for every composition that came in under it;\n\
                 - what is known of the death of the patient;\n\
                 - the patient events the index has taken. An event it has not taken yet stays."
            }
        }
    }

    /// Returns the step an operator took as the record keeps it, which names no patient
    /// number.
    fn noted(&self, order: &Order, status: StatusCode) -> Noted {
        let noted = |action| Noted::new(order.operator.trim(), action, status);
        match self {
            Self::Ehr { ehr, .. } => noted("forget-ehr").with("ehr_id", &ehr.as_str()),
            Self::Composition { container, .. } => {
                noted("forget-composition").with("composition", &container.value())
            }
            Self::Patient(number) => noted("forget-patient").with("system", &number.system()),
        }
        .with("reason", &order.reason.trim())
    }
}

/// What the command asks and what it forgets in.
#[derive(Debug)]
pub struct Eraser {
    /// The CDR.
    cdr: Option<CdrClient>,
    /// The patient index.
    index: Option<IdentitySource>,
    /// The identity map.
    map: StateStore,
    /// The record of the operators' steps.
    journal: Journal,
    /// The access-record lane, when it is on. A replica of the server delivers what it
    /// stores.
    log: Option<Arc<AccessLog>>,
}

/// Returns the section of `settings` that forgetting what `command` names needs and that
/// is missing.
#[must_use]
pub const fn missing_section(settings: &Settings, command: &Forget) -> Option<&'static str> {
    if settings.state.is_none() {
        return Some("a [state] section");
    }
    match command {
        Forget::Patient { .. } if settings.identity_source.is_none() => {
            Some("an [identity_source] section: the patient index is asked first")
        }
        Forget::Ehr { .. } | Forget::Composition { .. } if settings.cdr.is_none() => {
            Some("a [cdr] section: the CDR is asked first")
        }
        _ => None,
    }
}

/// Opens the access-record lane `settings` name over `store`, `None` when it is off.
async fn access_log(
    settings: &Settings,
    store: &Store,
) -> Result<Option<Arc<AccessLog>>, ErasureError> {
    let (Some(audit), Some(facade), Some(cdr)) = (&settings.audit, &settings.facade, &settings.cdr)
    else {
        return Ok(None);
    };
    let base = url::Url::parse(&facade.settings.base_url)
        .map_err(|source| ErasureError::Audit(Box::new(source)))?;
    let registers = Arc::new(Registers::new(store).with_file(FileOwned::of(settings)));
    let log = AccessLog::open(audit, (&base, &cdr.base_url), store, registers)
        .await
        .map_err(|source| ErasureError::Audit(Box::new(source)))?;
    Ok(Some(Arc::new(log)))
}

impl Eraser {
    /// Opens what `settings` name.
    ///
    /// # Errors
    ///
    /// Returns [`ErasureError`] when the state store or the identity map in it does not
    /// open, a client cannot be built, or the access-record lane does not open.
    pub async fn open(settings: &Settings) -> Result<Self, ErasureError> {
        let state = settings
            .state
            .as_deref()
            .ok_or(ErasureError::Missing("a [state] section"))?;
        let store = Box::pin(Store::open(state))
            .await
            .map_err(|source| ErasureError::Store(Box::new(source)))?;
        let map = StateStore::open(&store).await.map_err(ErasureError::Map)?;
        let map = match settings.facade.as_ref() {
            Some(facade) => map.served_at(&facade.settings.base_url),
            None => map,
        };
        let cdr = settings
            .cdr
            .as_ref()
            .map(CdrClient::new)
            .transpose()
            .map_err(|source| ErasureError::Cdr(Box::new(source)))?;
        let index = match settings.identity_source.as_deref() {
            Some(index) => Some(match index.cache_settings() {
                // The cache serves nothing here; the replicas hear through it what to forget.
                Some(cache) => {
                    let running = Running::start(cache, &store)?;
                    index.clone().with_cache(running.cache)
                }
                None => index.clone(),
            }),
            None => None,
        };
        Ok(Self {
            cdr,
            index,
            map,
            journal: Journal::new(&store),
            log: access_log(settings, &store).await?,
        })
    }

    /// Returns what is asked where before anything of `named` goes, for the operator to
    /// compare.
    ///
    /// # Errors
    ///
    /// Returns [`ErasureError::Missing`] without the section that names where.
    pub fn asks(&self, named: &Named) -> Result<String, ErasureError> {
        let (kind, id) = match named {
            Named::Ehr { ehr, .. } => ("EHR", ehr.as_str()),
            Named::Composition { container, .. } => ("composition", container.value()),
            Named::Patient(number) => {
                return Ok(format!(
                    "This asks the patient index whether it knows a patient by the number in the file, of the system {}.",
                    number.system()
                ));
            }
        };
        let address = self.cdr()?.base_url();
        let host = crate::startup::host_of(address).unwrap_or_default();
        Ok(format!(
            "This asks the CDR at {}://{host}{} whether it holds the {kind} {id}.",
            address.scheme(),
            address.path()
        ))
    }

    /// Checks that `named` is gone where it was kept, that nothing of it waits for a
    /// person, and that the CDR that was asked is the right one.
    ///
    /// # Errors
    ///
    /// Returns [`ErasureError::Held`] and [`ErasureError::Known`] while the CDR or the
    /// patient index holds it, [`ErasureError::Unsettled`] while a composition of it is
    /// being moved or judged, [`ErasureError::NoControl`] and [`ErasureError::Unproven`]
    /// while nothing shows that the CDR is the right one, and the other errors when nobody
    /// can say.
    pub async fn check(&self, named: &Named) -> Result<(), ErasureError> {
        match named {
            Named::Ehr { ehr, control } => {
                if self.holds(ehr).await? {
                    return Err(ErasureError::Held);
                }
                self.settled(Erased::Ehr(ehr.as_str())).await?;
                self.is_right_cdr(Some(ehr), control.as_ref()).await
            }
            Named::Composition { container, control } => {
                self.gone_composition(container).await?;
                self.settled(Erased::Composition(container.value())).await?;
                self.is_right_cdr(None, control.as_ref()).await
            }
            Named::Patient(number) => self.unknown_patient(number).await,
        }
    }

    /// Checks `named` as [`Eraser::check`] does, records the step, forgets it, and records
    /// how that ended.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Eraser::check`], [`ErasureError::Unrecorded`] when the step
    /// cannot be recorded, and [`ErasureError::Forget`] when a repeat has to finish it.
    pub async fn forget(&self, named: &Named, order: &Order) -> Result<(), ErasureError> {
        self.check(named).await?;
        // Recorded before it is taken: what is gone cannot say who removed it.
        self.journal
            .keep(&named.noted(order, StatusCode::ACCEPTED))
            .await
            .map_err(ErasureError::Unrecorded)?;
        let forgotten = self.forgotten(named).await;
        let ended = match &forgotten {
            Ok(()) => StatusCode::OK,
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        if let Err(error) = self.journal.keep(&named.noted(order, ended)).await {
            tracing::warn!(
                reason = %crate::indicators::reason(&error),
                "how the step ended could not be recorded; that it was begun is"
            );
        }
        Ok(forgotten?)
    }

    /// Forgets `named` as the change feed or the feed of the patient index would.
    async fn forgotten(&self, named: &Named) -> Result<(), ForgetError> {
        let index = self.index.as_ref();
        let kept = (index, self.log.as_deref());
        match named {
            Named::Ehr { ehr, .. } => {
                forget::forget(&self.map, kept, Erased::Ehr(ehr.as_str())).await
            }
            Named::Composition { container, .. } => {
                forget::forget(&self.map, kept, Erased::Composition(container.value())).await
            }
            Named::Patient(number) => {
                self.map.forget_patient(number).await?;
                if let Some(index) = index {
                    index.forget_answers().await?;
                }
                Ok(())
            }
        }
    }

    /// Returns the CDR.
    fn cdr(&self) -> Result<&CdrClient, ErasureError> {
        self.cdr
            .as_ref()
            .ok_or(ErasureError::Missing("a [cdr] section"))
    }

    /// Checks that nothing of what was `erased` waits for a person.
    async fn settled(&self, erased: Erased<'_>) -> Result<(), ErasureError> {
        let open = self
            .map
            .unsettled_in(erased)
            .await
            .map_err(ErasureError::Map)?;
        if open.is_empty() {
            Ok(())
        } else {
            Err(ErasureError::Unsettled(open))
        }
    }

    /// Checks that the CDR is the one the bridge writes to: it holds `control`, or without
    /// one an EHR the bridge keeps beside the `erased` one. A wrong path and another CDR
    /// answer `404` for all of them.
    async fn is_right_cdr(
        &self,
        erased: Option<&EhrId>,
        control: Option<&EhrId>,
    ) -> Result<(), ErasureError> {
        let known = match control {
            Some(control) => vec![control.clone()],
            None => self
                .map
                .some_ehrs(erased)
                .await
                .map_err(ErasureError::Map)?,
        };
        if known.is_empty() {
            return Err(ErasureError::NoControl);
        }
        for ehr in &known {
            if self.holds(ehr).await? {
                return Ok(());
            }
        }
        Err(ErasureError::Unproven(known.len()))
    }

    /// Returns whether the CDR holds `ehr`.
    async fn holds(&self, ehr: &EhrId) -> Result<bool, ErasureError> {
        let answered = self
            .cdr()?
            .ehr(ehr)
            .await
            .map_err(|source| ErasureError::Cdr(Box::new(source)))?;
        match answered.outcome {
            EhrGetByIdOutcome::NotFound { .. } => Ok(false),
            EhrGetByIdOutcome::Ok { .. } => Ok(true),
        }
    }

    /// Checks that the CDR holds no version of the composition `container`, in each EHR
    /// the bridge knows it in, or in any when it knows of none.
    async fn gone_composition(&self, container: &HierObjectId) -> Result<(), ErasureError> {
        let cdr = self.cdr()?;
        let ehrs = self
            .map
            .ehrs_holding(container.value())
            .await
            .map_err(ErasureError::Map)?;
        for ehr in &ehrs {
            match deletions::presence(cdr, ehr, container)
                .await
                .map_err(|source| ErasureError::Cdr(Box::new(source)))?
            {
                Presence::Unknown => {}
                // A deleted composition can be read again in an earlier version.
                Presence::Extant | Presence::Deleted => return Err(ErasureError::Held),
            }
        }
        if ehrs.is_empty() {
            let found = deletions::present(cdr, &[container])
                .await
                .map_err(|source| ErasureError::Query(Box::new(source)))?;
            if !found.is_empty() {
                return Err(ErasureError::Held);
            }
        }
        Ok(())
    }

    /// Checks that the patient index knows nobody by `number`.
    async fn unknown_patient(&self, number: &SourceIdentifier) -> Result<(), ErasureError> {
        let index = self
            .index
            .as_ref()
            .ok_or(ErasureError::Missing("an [identity_source] section"))?;
        match index.recorded(number, &OnBehalfOf::System).await {
            Err(PseudonymError::NotFound { .. }) => Ok(()),
            Ok(_) | Err(PseudonymError::NotOne { .. } | PseudonymError::Undecided { .. }) => {
                Err(ErasureError::Known)
            }
            Err(error) => Err(ErasureError::Index(Box::new(error))),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use http::StatusCode;
    use secrecy::ExposeSecret as _;

    use super::{ErasureError, Named};
    use crate::cli::{Forget, Order};

    fn order(operator: &str, reason: &str) -> Order {
        Order {
            operator: operator.to_owned(),
            reason: reason.to_owned(),
            confirm: false,
        }
    }

    fn patient(number: &str, reason: &str) -> Result<(Named, Order), ErasureError> {
        let mut file = tempfile::NamedTempFile::new().expect("a file");
        file.write_all(number.as_bytes()).expect("written");
        Named::of(&Forget::Patient {
            system: String::from("urn:oid:2.999.1"),
            number_file: file.path().to_owned(),
            order: order("operator-1", reason),
        })
    }

    #[test]
    fn an_id_is_read_as_the_store_holds_it() {
        let (named, _) = Named::of(&Forget::Ehr {
            ehr_id: String::from("BD6B1E5A-3B9B-4A4A-9E0B-9F4B3A0C9F11"),
            order: order("operator-1", "request 12"),
            control_ehr: None,
        })
        .expect("an EHR");
        assert!(matches!(
            named,
            Named::Ehr { ref ehr, .. } if ehr.as_str() == "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11"
        ));
    }

    #[test]
    fn a_version_is_no_composition() {
        let version = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11::cdr.example.org::1";
        let refused = Named::of(&Forget::Composition {
            uid: String::from(version),
            order: order("operator-1", "request 12"),
            control_ehr: None,
        });
        assert!(matches!(refused, Err(ErasureError::Composition)));
    }

    #[test]
    fn a_step_without_a_name_or_a_reason_is_refused() {
        for (operator, reason) in [("", "request 12"), ("operator-1", "  ")] {
            let refused = Named::of(&Forget::Ehr {
                ehr_id: String::from("e-1"),
                order: order(operator, reason),
                control_ehr: None,
            });
            assert!(matches!(refused, Err(ErasureError::Unsaid(_))));
        }
    }

    #[test]
    fn a_number_is_read_without_what_stands_around_it() {
        for text in [
            "synthetic-77 ",
            "\t synthetic-77\r\n",
            "\u{feff}synthetic-77\n\n",
        ] {
            let (named, _) = patient(text, "request 12").expect("a patient");
            assert!(
                matches!(named, Named::Patient(ref number)
                    if number.value().expose_secret() == "synthetic-77"),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_file_of_no_number_or_of_more_than_one_is_refused() {
        for text in ["", " \r\n", "\u{feff}"] {
            assert!(matches!(
                patient(text, "request 12"),
                Err(ErasureError::NoNumber)
            ));
        }
        for text in ["synthetic-77\nsynthetic-78\n", "synthetic-77\rsynthetic-78"] {
            assert!(matches!(
                patient(text, "request 12"),
                Err(ErasureError::ManyLines)
            ));
        }
    }

    #[test]
    fn the_number_is_in_no_record_and_no_rendering() {
        let (named, order) = patient("synthetic-77\r\n", "request 12").expect("a patient");
        let noted = named.noted(&order, StatusCode::OK);
        assert_eq!("system=urn:oid:2.999.1", noted.object);
        assert_eq!(Some("request 12"), noted.reason.as_deref());
        assert!(!format!("{named:?} {noted:?}").contains("synthetic-77"));
        assert!(!named.takes().contains("synthetic-77"));
        assert!(matches!(
            patient("synthetic-77", "synthetic-77 asked for it"),
            Err(ErasureError::NumberInReason)
        ));
    }
}
