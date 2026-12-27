// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the discharge disposition of a visit says that the patient died.
//!
//! PV1-36 is of HL7 table 0112, which a site fills with codes of its own (HL7
//! v2.5.1 §3.4.3.36). The terminology server says what one means, through any
//! `ConceptMap` it holds from that table to HL7's FHIR code system of discharge
//! dispositions. The bridge lists no code of the table. No specification governs
//! what is asked: our own design.

use ferrobridge_hl7v2::parse::Message;
use ferrobridge_term::client::Client;
use ferrobridge_term::request::Translation;

/// The code system of HL7 table 0112, and its name in a coded field.
const TABLE: &str = "http://terminology.hl7.org/CodeSystem/v2-0112";
const TABLE_NAME: &str = "HL70112";

/// HL7's FHIR code system of discharge dispositions.
const DISPOSITIONS: &str = "http://terminology.hl7.org/CodeSystem/discharge-disposition";

/// The disposition of a patient who died, and the one that names none of the others.
// NOTE: HL7 terminology, `CodeSystem/discharge-disposition`: `exp` is "Expired", and `oth` is
// "Other", which does not say that the patient lives.
const EXPIRED: &str = "exp";
const OTHER: &str = "oth";

/// What a discharge disposition says of a death.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Disposition {
    /// Nobody knows: the server has no translation for the code, translates it to one
    /// that says no more, or did not answer.
    #[default]
    Unknown,
    /// The patient died.
    Died,
    /// The patient left another way.
    Left,
}

/// Returns what PV1-36 of `message` says of a death, as the terminology server
/// behind `client` has it.
pub async fn of(message: &Message, client: Option<&Client>) -> Disposition {
    let (Some(code), Some(client)) = (code(message), client) else {
        return Disposition::Unknown;
    };
    let asked = Translation::new(TABLE, code).with_target_system(DISPOSITIONS);
    let answer = match client.translate(&asked).await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::debug!(error = %ferrohealth_server::run::chain(&error), "the terminology server does not say what a discharge disposition means");
            return Disposition::Unknown;
        }
    };
    let meant: Vec<&str> = answer
        .accepted()
        .filter_map(|one| one.concept.as_ref())
        .filter(|concept| concept.system.as_deref() == Some(DISPOSITIONS))
        .filter_map(|concept| concept.code.as_deref())
        .collect();
    if meant.contains(&EXPIRED) {
        Disposition::Died
    } else if meant.is_empty() || meant.contains(&OTHER) {
        Disposition::Unknown
    } else {
        Disposition::Left
    }
}

/// Returns the code in PV1-36 of `message`, `None` for one of another code system
/// than the table's.
fn code(message: &Message) -> Option<&str> {
    let visit = message.segments().iter().find(|one| one.id() == "PV1")?;
    let disposition = visit.field(36)?.repetitions().first()?;
    let part = |position: usize| disposition.component(position)?.subcomponent(1);
    let is_of_the_table = part(3).is_none_or(|system| system == TABLE_NAME);
    part(1).filter(|_| is_of_the_table)
}
