// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferrobridge check`: whether everything around the bridge is there.
//!
//! It asks each server the configuration names for what the lanes need of it,
//! writes nothing anywhere, and says for each thing that is missing what to
//! do. `config check` reads the configuration alone. No specification governs
//! a check of a set-up: our own design.

use std::fmt;

use ferrobridge_operator_api::sources::Kind;
use ferrohealth_health::document::State;
use ferrohealth_health::registry::{HealthIndicator, Outcome};
use ferrohealth_server::run::chain;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::SecretString;
use serde::Serialize;

use crate::cdr::CdrClient;
use crate::config::Settings;
use crate::connections::About;
use crate::hl7v2::tables::{Tables, TablesError};
use crate::identity_source::demographics::DemographicsError;
use crate::identity_source::holder::WhoHas;
use crate::identity_source::{IdentitySource, PseudonymError};
use crate::mappings::shipped::holds::Fault;
use crate::mappings::shipped::provision::Keeper;
use crate::sources::store::SourceStore;
use crate::store::Store;

/// How one part of the set-up stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// It is as the lanes need it.
    Good,
    /// It works, and the reader should know this.
    Note,
    /// A lane does not work until this is done.
    Missing,
}

/// One part of the set-up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// The part, such as `CDR`.
    pub part: &'static str,
    /// How it stands.
    pub verdict: Verdict,
    /// What was found.
    pub found: String,
    /// What to do, when there is something to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub todo: Option<String>,
}

/// Every part that was checked, in the order a message meets them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The parts.
    pub findings: Vec<Finding>,
}

impl Report {
    /// Whether nothing is missing.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.findings
            .iter()
            .all(|finding| finding.verdict != Verdict::Missing)
    }

    /// Adds a part that is as it should be.
    fn good(&mut self, part: &'static str, found: impl Into<String>) {
        self.add(part, Verdict::Good, found.into(), None);
    }

    /// Adds a part the reader should know something about.
    fn note(&mut self, part: &'static str, found: impl Into<String>, todo: impl Into<String>) {
        self.add(part, Verdict::Note, found.into(), Some(todo.into()));
    }

    /// Adds a part that keeps a lane from working.
    fn missing(&mut self, part: &'static str, found: impl Into<String>, todo: impl Into<String>) {
        self.add(part, Verdict::Missing, found.into(), Some(todo.into()));
    }

    /// Adds one finding.
    fn add(&mut self, part: &'static str, verdict: Verdict, found: String, todo: Option<String>) {
        self.findings.push(Finding {
            part,
            verdict,
            found,
            todo,
        });
    }

    /// Adds what the probe of a server at `address` found, and returns whether
    /// it answers.
    fn reached(
        &mut self,
        part: &'static str,
        address: Option<&str>,
        outcome: &Outcome,
        section: &str,
    ) -> bool {
        let address = address.unwrap_or("the configured address");
        let up = outcome.state() == State::Up;
        if up {
            self.good(part, format!("{address} answers, and takes the sign-in"));
        } else {
            self.missing(
                part,
                format!("{address}: {}", outcome.detail().unwrap_or("no answer")),
                format!("check the address and the sign-in in [{section}], and that this machine reaches it"),
            );
        }
        up
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for finding in &self.findings {
            let mark = match finding.verdict {
                Verdict::Good => "ok     ",
                Verdict::Note => "note   ",
                Verdict::Missing => "MISSING",
            };
            writeln!(f, "{mark}  {}: {}", finding.part, finding.found)?;
            if let Some(ref todo) = finding.todo {
                writeln!(f, "         to do: {todo}")?;
            }
        }
        let missing = self
            .findings
            .iter()
            .filter(|finding| finding.verdict == Verdict::Missing)
            .count();
        match missing {
            0 => write!(f, "Everything the configuration needs is there."),
            1 => write!(f, "1 thing is missing."),
            _ => write!(f, "{missing} things are missing."),
        }
    }
}

/// Checks every server `settings` names, and what the lanes need of it.
///
/// It reads and asks alone: no template is stored, no table is made and no
/// pseudonym is minted.
pub async fn check(settings: &Settings) -> Report {
    let mut report = Report::default();
    cdr(settings, &mut report).await;
    patient_index(settings, &mut report).await;
    terminology(settings, &mut report).await;
    state(settings, &mut report).await;
    cdm(settings, &mut report).await;
    if report.findings.is_empty() {
        report.note(
            "Configuration",
            "it names no server, so there is nothing to check",
            "name the CDR in [cdr], and turn a lane on",
        );
    }
    report
}

/// Checks the CDR and the shipped templates it has to hold.
async fn cdr(settings: &Settings, report: &mut Report) {
    const PART: &str = "CDR";
    let Some(config) = settings.cdr.as_ref() else {
        return;
    };
    let client = match CdrClient::new(config) {
        Ok(client) => client,
        Err(error) => {
            report.missing(PART, chain(&error), "correct [cdr]");
            return;
        }
    };
    let about = About::cdr(&client);
    let outcome = crate::indicators::Cdr::new(client.clone()).check().await;
    if report.reached(PART, about.address.as_deref(), &outcome, about.section) {
        templates(settings, &client, report).await;
    }
}

/// Checks that the CDR holds the templates of the shipped sets.
async fn templates(settings: &Settings, client: &CdrClient, report: &mut Report) {
    const PART: &str = "Templates in the CDR";
    let sets: Vec<&str> = settings.shipped.iter().map(|set| set.name()).collect();
    if sets.is_empty() {
        return;
    }
    let keeper = match crate::mappings::shipped::library(&settings.shipped) {
        Ok(library) => Keeper::new(library, client.clone(), false),
        Err(error) => {
            report.missing(PART, chain(&error), "report this: a shipped set is broken");
            return;
        }
    };
    if let Err(error) = keeper.settle().await {
        report.missing(
            PART,
            chain(&error),
            "give the client of the bridge the right to read templates",
        );
        return;
    }
    let held = keeper.holds().all();
    if held.is_empty() {
        report.good(PART, format!("the CDR holds those of {}", sets.join(", ")));
    }
    for (template, held) in held {
        match held.fault {
            Fault::Missing if settings.store_templates => report.note(
                PART,
                format!("the CDR lacks {template}"),
                "nothing: the server stores it at its first start, when its client may write templates",
            ),
            Fault::Missing => report.missing(
                PART,
                format!("the CDR lacks {template}"),
                format!(
                    "set [mappings] store_templates = true, or load the files of `ferrobridge mapping templates --directory templates {}`",
                    sets.join(" ")
                ),
            ),
            Fault::Differs | Fault::Refused => report.missing(
                PART,
                held.detail,
                "ask the administrator of the CDR why it holds another template of this name; the bridge never replaces one",
            ),
        }
    }
}

/// Checks that the patient index answers for each domain a caller may name a
/// patient in.
async fn patient_index(settings: &Settings, report: &mut Report) {
    const PART: &str = "Patient index";
    let Some(source) = settings.identity_source.as_deref() else {
        return;
    };
    let domains = source.source_domains().accepted();
    if domains.is_empty() {
        report.missing(
            PART,
            "[identity_source] source_domains names no domain, so no patient can be found",
            "name the identifier systems your patients' numbers are in",
        );
    }
    for domain in domains {
        ask(source, domain, PART, report).await;
    }
}

/// Asks the patient index for a number nobody has in `domain`.
async fn ask(source: &IdentitySource, domain: &str, part: &'static str, report: &mut Report) {
    // NOTE: PIXm 3.1.0 §2:3.83.4.1.2.2; the question names no target domain, so an index that
    // makes an identifier in a named domain makes none here.
    let number = SecretString::from("ferrobridge-check");
    let named = match SourceIdentifier::new(domain, number) {
        Ok(named) => named,
        Err(error) => {
            report.missing(
                part,
                chain(&error),
                "correct [identity_source] source_domains",
            );
            return;
        }
    };
    match source.recorded(&named, &OnBehalfOf::System).await {
        Ok(_) | Err(PseudonymError::NotFound { .. }) => {
            report.good(part, format!("it answers for the domain {domain}"));
            demographics(source, (&named, domain), part, report).await;
        }
        Err(error @ PseudonymError::DomainUnknown { .. }) => report.missing(
            part,
            chain(&error),
            "add the domain to the patient index, or correct [identity_source] source_domains",
        ),
        Err(error) => report.missing(
            part,
            chain(&error),
            "check the address and the sign-in in [identity_source], and that this machine reaches it",
        ),
    }
}

/// Asks the patient index who has `named`, a number nobody has in `domain` (ITI-78): without an
/// answer to that question nothing is written, since nobody can say whose a number is, unless the
/// configuration says that the index does not offer it.
async fn demographics(
    source: &IdentitySource,
    (named, domain): (&SourceIdentifier, &str),
    part: &'static str,
    report: &mut Report,
) {
    let refused = |report: &mut Report, error: &DemographicsError| {
        report.missing(
            part,
            format!("it does not say who has a number, so no message is stored: {}", chain(error)),
            "give the client of [identity_source] the right to search patients in the patient index (IHE ITI-78, `GET Patient`)",
        );
    };
    match (source.says_who_has(named).await, source.offers_patient_search()) {
        (Ok(WhoHas::Answered), true) => {
            report.good(part, format!("it says who has a number of the domain {domain}"));
        }
        (Ok(WhoHas::Answered), false) => report.missing(
            part,
            "it says who has a number (IHE ITI-78), and [identity_source] offers_patient_search says that it does not",
            "remove offers_patient_search from [identity_source], so a number of another person is always refused",
        ),
        (Ok(WhoHas::NotOffered), true) => report.missing(
            part,
            "it does not offer the question who has a number (IHE ITI-78), so no message is stored",
            "check the address in [identity_source] and its patient search; when the patient index has none, say so with offers_patient_search = false, and read in the book what is not protected then",
        ),
        (Ok(WhoHas::NotOffered), false) => report.note(
            part,
            "it does not offer the question who has a number (IHE ITI-78), as [identity_source] offers_patient_search says: no patient is compared with the patient index",
            "never give the number of one patient to another; a patient index that offers ITI-78 lets the bridge refuse such a message",
        ),
        (Ok(WhoHas::Refused(error)) | Err(error), _) => refused(report, &error),
    }
}

/// Checks the terminology server, and the table maps HL7 v2 is read with.
async fn terminology(settings: &Settings, report: &mut Report) {
    const PART: &str = "Terminology server";
    const MAPS: &str = "HL7 table maps";
    let Some(client) = settings.terminology.as_ref() else {
        return;
    };
    let about = About::terminology(client);
    let outcome = crate::indicators::Terminology::new(client.clone())
        .check()
        .await;
    if !report.reached(PART, about.address.as_deref(), &outcome, about.section)
        || settings.hl7v2.is_none()
    {
        return;
    }
    let load = "load HL7's package hl7.fhir.uv.v2mappings into the terminology server";
    match Tables::new(client.clone()).missing().await {
        Ok(missing) if missing.is_empty() => {
            report.good(
                MAPS,
                "the terminology server holds the maps of the HL7 tables",
            );
        }
        Ok(missing) => report.note(
            MAPS,
            format!(
                "the terminology server lacks {}; the codes of these tables stay as sent",
                missing.join(", ")
            ),
            load,
        ),
        Err(error @ TablesError::NoneHeld { .. }) => report.missing(MAPS, chain(&error), load),
        Err(error) => report.missing(
            MAPS,
            chain(&error),
            "check the log of the terminology server",
        ),
    }
}

/// Checks the state store, and the senders it holds.
async fn state(settings: &Settings, report: &mut Report) {
    const PART: &str = "State store";
    let Some(config) = settings.state.as_deref() else {
        return;
    };
    let store = match Store::connect(config).await {
        Ok(store) => store,
        Err(error) => {
            report.missing(
                PART,
                chain(&error),
                "check the URL in [state], and that this machine reaches the database",
            );
            return;
        }
    };
    report.good(PART, "the database answers");
    if settings.hl7v2.is_some() {
        senders(&store, report).await;
    }
}

/// Checks that a sender of HL7 v2 messages is named, and its patients' domains.
async fn senders(store: &Store, report: &mut Report) {
    const PART: &str = "HL7 v2 senders";
    let add = "add one with POST /operator/sources, or on the console's Sources page";
    let sources = match SourceStore::new(store.pool().clone()).list().await {
        Ok(sources) => sources,
        // NOTE: PostgreSQL 19, Appendix A: 42P01 is undefined_table, which a database the server
        // has not started on yet answers.
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => {
            report.note(
                PART,
                "the database is new, so no sender is named yet",
                format!("start the server once, then {add}"),
            );
            return;
        }
        Err(error) => {
            report.missing(
                PART,
                chain(&error),
                "check the rights of the user in [state]",
            );
            return;
        }
    };
    let senders: Vec<_> = sources
        .iter()
        .filter(|source| source.kind == Kind::Mllp)
        .collect();
    if !senders.iter().any(|sender| sender.enabled) {
        report.missing(PART, "no sender is named and switched on", add);
    }
    for sender in senders {
        if !sender.enabled {
            report.note(
                PART,
                format!("{} is switched off", sender.name),
                "switch it on to take its messages",
            );
        } else if sender.undomained() {
            report.missing(
                PART,
                format!(
                    "{} names no patient_domains, so each of its messages is refused",
                    sender.name
                ),
                "name the identifier systems of its patient numbers",
            );
        } else {
            report.good(PART, format!("{} is named", sender.name));
        }
    }
}

/// Checks the OMOP database and the vocabulary in it.
async fn cdm(settings: &Settings, report: &mut Report) {
    const PART: &str = "OMOP database";
    let Some(cdm) = settings.cdm.as_ref() else {
        return;
    };
    let pool = match crate::jobs::cdm_pool(cdm, cdm.schema.clone()).await {
        Ok(pool) => pool,
        Err(error) => {
            report.missing(
                PART,
                format!("{error:#}"),
                "check the URL in [cdm], and that this machine reaches the database",
            );
            return;
        }
    };
    match omop_cdm::athena::release(&pool).await {
        Ok(Some(release)) => report.good(PART, format!("it holds the vocabulary {release}")),
        Ok(None) => report.missing(
            PART,
            "its vocabulary tables are empty",
            "load a download from Athena with `ferrobridge vocab load`",
        ),
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => report
            .missing(
                PART,
                format!("the schema {} holds no OMOP tables", cdm.schema),
                "make them with `ferrobridge cdm init`",
            ),
        Err(error) => report.missing(PART, chain(&error), "check the rights of the user in [cdm]"),
    }
    pool.pool().close().await;
}
