// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose record a write goes into.
//!
//! A person into whom another was merged has an EHR under each pseudonym. What
//! stands in either is theirs, so a change is made where the composition
//! stands, whichever number it comes under. That is right after the merge is
//! undone as well: the EHR of the merged person, with every correction in it,
//! is their own again. What changes nothing goes into the EHR of the current
//! pseudonym. No specification governs this: our own design.

use std::collections::BTreeSet;
use std::sync::Arc;

use fhir_types::codec::Value;
use http::StatusCode;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use secrecy::ExposeSecret as _;

use super::refusal::{ehr_refusal, store_refusal, stored_identifier};
use super::{Cause, Ingest, Mapped, Refused};
use crate::cdr::ids::EhrId;
use crate::facade::Settings;
use crate::facade::outcome::{Issue, IssueType};
use crate::facade::patients::{Named, Patients, refused};
use crate::identity::came::RecordOf;
use crate::identity::person::Person;
use crate::identity::store::{Asked, Store};
use crate::identity::subject::{PATIENT, Subject, SubjectLink};
use crate::identity::{PersonId, ehr};
use crate::identity_source::day;
use crate::identity_source::demographics::DemographicsError;
use crate::identity_source::holder::{Compared, Found, Held, Stated};
use crate::identity_source::index::Keeps;

/// What a sender and the failures queue read while the patient index decides whose a number is.
pub(crate) const DECIDED_THERE: &str = "whose this patient number is, is answered in the patient index, under Same patient?: the patient it has under this number has another given name, birth date or sex, or this says nothing to compare. Nothing of this is stored. One patient: send this again once the patient index shows this given name, birth date and sex. Two persons: give the second one a number of their own at the source, and send this again under it; never write them over the first one in the patient index, which mixes their records. No question there: have the source register this person whole, as with an ADT A31";

/// Why nothing is stored for a patient who is not the one that has the number.
const ANOTHER_PERSON: &str = "the patient index has another person under this patient number: the given name and the birth date are both different. Nothing is stored. Look whose number it is. Two persons: give the second one a number of their own, and never write them over the first one in the patient index, which mixes their records. One patient: correct the patient index first. Then send this again";

/// Why nothing is stored for a patient whose number is in doubt.
const IN_DOUBT: &str = "the patient index refused a registration under this patient number, and this differs from the patient it has under it in the given name, the birth date or the sex, or does not state the same first given name, or names its patient by the number alone. Nothing is stored. Look at that registration in the failures queue first. Two persons: give the second one a number of their own, and send this again under it. One patient: have the registration taken, then send this again. When the entry of that registration is dismissed already, say there that the number has one patient now, and send this again";

/// Why nothing is stored of what changes a composition whose number is another patient's now.
pub const NUMBER_PASSED_ON: &str = "what this changes is in the record already, and the patient number it came in under is another patient's now. Nothing of this is stored, since the bridge cannot know for which of the two it is. Look whose the visit, the report or the document in the record is, and whom this is about. The one the number belongs to now: have it sent under a visit number or an order number of its own. The one who had the number before: when the failures queue lists the composition in the lane Patient record, close that entry first, then have this sent again under the number that patient has now. When it is not listed there, correct the record by hand";

/// Why nothing is stored under a number that has two active patients.
pub(crate) const TWO_PATIENTS: &str = "the patient index has two patients under this patient number, as around the day on which a number goes to somebody else, and nothing says to which of the two this belongs. Nothing is stored. Send this again once the patient index has one patient under the number. When it still has two after that day, correct the last day of the first one in the patient index. When the registration of the next patient waits in the failures queue (`pseudonym-refused`), retry it once the last day is over, before you send this again. One patient who is there twice: merge the two in the patient index first";

/// Why nothing is stored of what was done before the first day of who has the number.
pub(crate) const BEFORE_THEIRS: &str = "this was done before the first day on which the patient has this patient number, as the patient index states it, and nothing shows that it is not of the one who had the number before: the given name, the birth date or the sex differs, or there is neither a name nor a birth date to compare. Nothing is stored. Find out whose it is. Of the one before: send it under a number they have now. Of the patient who has the number: send it again with their given name, birth date and sex, or correct the first day of the number in the patient index";

/// What a message does to a composition that stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    /// It gets a new version, and the earlier ones stay.
    Change,
    /// It is deleted, with all it holds.
    Withdrawal,
}

impl Refused {
    /// Returns whether a person decides first whose the composition is (`Ingest::awaits_a_person`).
    #[must_use]
    pub const fn is_for_a_person(&self) -> bool {
        matches!(
            self.cause(),
            Some(Cause::AwaitsDecision | Cause::NumberPassedOn)
        )
    }
}

/// Whether `one` and `other` are the same number of the same domain.
fn is_one_number(one: &SourceIdentifier, other: &SourceIdentifier) -> bool {
    one.system() == other.system() && one.value().expose_secret() == other.value().expose_secret()
}

/// Returns the refusal of `entry`, which updates a resource of another person.
pub(super) fn in_another_ehr(entry: &Mapped) -> Refused {
    anothers().at(&entry.full_url)
}

/// Returns the refusal of a change to a composition that belongs to another person since
/// a merge was undone, or may, until a person decided.
fn separated() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(
            "two patients were separated again in the identity source, and this composition stands in the record of the other one or holds content of both; a person decides about it in the failures queue first",
        ),
    )
    .with_cause(Cause::AwaitsDecision)
}

/// Returns the refusal of a change to a composition whose number is another patient's now, while
/// nothing says that the two were one patient when it was stored.
fn passed_on() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(NUMBER_PASSED_ON),
    )
    .with_cause(Cause::NumberPassedOn)
}

/// Returns the refusal of a change to a composition of another person.
fn anothers() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(
            "the identity map binds this resource to a composition in another EHR than the Bundle's subject",
        ),
    )
}

/// Returns the refusal of a Bundle that changes both records of one person: a
/// CONTRIBUTION is of one EHR, and a transaction is one CONTRIBUTION.
fn in_two_records() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(
            "the patient was merged and has two records, and this changes something in each: nothing is changed; send the changes of each order in a message of its own",
        ),
    )
    .with_cause(Cause::TwoRecords)
}

/// Returns the refusal of what is sent for another person than the one who has the number.
pub(crate) fn another_person() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(ANOTHER_PERSON),
    )
    .with_cause(Cause::AnotherPerson)
}

/// Returns the refusal of a write under a number that has two active patients.
pub(crate) fn two_patients() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(TWO_PATIENTS),
    )
    .with_cause(Cause::TwoPatients)
}

/// Returns the refusal of what was done before the first day of who has the number.
fn before_theirs() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(BEFORE_THEIRS),
    )
    .with_cause(Cause::BeforeTheirs)
}

/// Returns the refusal of what was `compared` so, which an operator of the bridge can say is of the
/// one who has the number.
pub(crate) fn unlike_the_holder(compared: Compared) -> Refused {
    match compared {
        Compared::InDoubt => in_doubt(),
        Compared::BeforeTheirs => before_theirs(),
        Compared::TwoPatients => two_patients(),
        Compared::Another | Compared::Same | Compared::OtherName | Compared::OtherBirth => {
            another_person()
        }
    }
}

/// Whose a message is of whom something differs from the one who has the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Whose {
    /// Of the one who has it, as far as the bridge knows.
    OfTheHolder,
    /// Of one of the two active patients who have it, and nothing says of which.
    OfOneOfTwo,
    /// Of another person, and an operator of the bridge can say otherwise.
    Anothers,
    /// Of another person, and the identity source gave no answer now whether it decides that.
    AnothersUnanswered,
    /// Not surely of the one who has it, while a registration under the number is open. An operator
    /// of the bridge can say that it is.
    InDoubt,
    /// It is decided at the identity source, and nothing is stored before.
    DecidedThere,
    /// The identity source refused a registration under the number and asks nobody. Nothing is
    /// stored before a correction, which has to reach it.
    RefusedThere,
}

/// Returns whose a message is that was `found` to differ so from the one who has its number at the
/// identity source of `settings`, while `asked` is open about whose the number is.
///
/// While it is asked there, one difference is enough, and so it is for a message that
/// `hands_on_a_death`, which the identity source refuses then. One without a difference costs no
/// question.
pub(crate) async fn whose(
    settings: &Settings,
    asked: Option<Asked>,
    (found, hands_on_a_death): (&Found, bool),
) -> Whose {
    match asked {
        _ if found.compared == Compared::Same => return Whose::OfTheHolder,
        _ if found.compared == Compared::TwoPatients => return Whose::OfOneOfTwo,
        Some(Asked::InTheIndex) => return Whose::DecidedThere,
        Some(Asked::Nobody) => return Whose::RefusedThere,
        Some(Asked::Here | Asked::Coming) | None => {}
    }
    let keeps = if found.is_another || hands_on_a_death {
        settings.subject.identity().keeps_holder().await
    } else {
        Keeps::NotStated
    };
    match (keeps, found.compared) {
        (Keeps::Stated, _) => Whose::DecidedThere,
        _ if found.is_of_two => Whose::OfOneOfTwo,
        (Keeps::Unanswered, _) if found.is_another => Whose::AnothersUnanswered,
        (_, Compared::InDoubt | Compared::BeforeTheirs) => Whose::InDoubt,
        (_, Compared::Another) => Whose::Anothers,
        (_, Compared::TwoPatients) => Whose::OfOneOfTwo,
        (_, Compared::Same | Compared::OtherName | Compared::OtherBirth) => Whose::OfTheHolder,
    }
}

/// Returns the refusal of what is sent while it is decided at the identity source whose the number
/// is.
pub(crate) fn decided_there() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(DECIDED_THERE),
    )
    .with_cause(Cause::DecidedInTheIndex)
}

/// Returns the refusal, for now, of what an operator said is of the one who has the number, while
/// the identity source does not say whether it decides that itself.
pub(crate) fn not_known_who_decides() -> Refused {
    Refused::new(
        StatusCode::SERVICE_UNAVAILABLE,
        Issue::error(IssueType::Transient).diagnosing(
            "the identity source did not say whether it decides itself whose the patient number is: nothing is stored; send this again",
        ),
    )
}

/// Returns the refusal of what is not surely about the one who has the number, while a
/// registration under it is refused.
pub(crate) fn in_doubt() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(IN_DOUBT),
    )
    .with_cause(Cause::NumberInDoubt)
}

/// Returns the refusal, for now, of what is not surely about the one who has the number, while a
/// registration under it is on its way.
fn before_its_registration() -> Refused {
    Refused::new(
        StatusCode::SERVICE_UNAVAILABLE,
        Issue::error(IssueType::Transient).diagnosing(
            "a registration under this patient number is on its way to the patient index, and this differs from the patient it has under it now, or names its patient by the number alone: nothing is stored; send this again",
        ),
    )
}

/// Returns what `store` holds open about whose the number of `patient` is, a FHIR `Patient`:
/// nothing for one without a number.
///
/// # Errors
///
/// Returns the refusal of a store that does not answer.
pub(crate) async fn asked_whose(
    (settings, store): (&Settings, &dyn Store),
    patient: &Value,
) -> Result<Option<Asked>, Refused> {
    let Ok(Subject::Identified(number)) = settings.subject.patient(patient) else {
        return Ok(None);
    };
    let asked = store.asked_whose(&number).await;
    asked.map_err(|error| store_refusal(&error))
}

/// What the identity source said of a number before the patient of it was read whole.
pub(crate) struct Ahead {
    /// The number.
    number: SourceIdentifier,
    /// Who has it.
    held: Result<Held, DemographicsError>,
}

/// Asks the identity source of `settings` on behalf of `on_behalf` who has the number of
/// `patient`, a FHIR `Patient` whose table values may be missing, `None` when nothing is to be
/// asked yet.
pub(crate) async fn asked_ahead(
    settings: &Settings,
    patient: &Value,
    on_behalf: &OnBehalfOf,
) -> Option<Ahead> {
    let Ok(Subject::Identified(number)) = settings.subject.patient(patient) else {
        return None;
    };
    let identity = settings.subject.identity();
    let stated = Stated::of(patient);
    if !stated.tells() || identity.is_confirmed(&number, &stated) {
        return None;
    }
    // The pseudonym is a read that a write needs next, so both questions are asked at once.
    let (held, ()) = tokio::join!(
        identity.held(&number, on_behalf),
        identity.look_ahead(&number, on_behalf),
    );
    Some(Ahead { number, held })
}

/// Compares `patient`, a FHIR `Patient` of whom something is said that was `done` then, with the one who has their number at the identity source of `settings`, asked on
/// behalf of `on_behalf`, or `ahead` of this for the same number when that answer still stands.
///
/// One without a number is compared with nobody. One without a given name or a birth date is no
/// other person, but can be either of two active patients or the one who had the number before. It
/// is judged by who has the number now all the same, so a pseudonym that is kept of another is
/// dropped.
///
/// # Errors
///
/// Returns a `422` with [`Cause::DomainUnknown`] for a number of a domain the identity source does
/// not know, a `503` when it may answer later, and a `502` when it refuses the question.
pub(crate) async fn compared(
    settings: &Settings,
    (patient, done, ahead): (&Value, &[String], Option<Ahead>),
    on_behalf: &OnBehalfOf,
) -> Result<Found, Refused> {
    let Ok(Subject::Identified(number)) = settings.subject.patient(patient) else {
        return Ok(Compared::Same.into());
    };
    let identity = settings.subject.identity();
    let stated = Stated::of(patient).done_at(done);
    if !stated.tells() {
        let (held, ()) = tokio::join!(
            identity.held(&number, on_behalf),
            identity.look_ahead(&number, on_behalf),
        );
        return match held {
            // NOTE: no specification governs this: our own design; what names its patient is refused
            // then, and this has nothing to compare.
            Err(error) if error.is_not_offered() => {
                identity.ask_again(&number, on_behalf).await;
                Ok(Compared::Same.into())
            }
            Err(error) => Err(unsaid(&error)),
            Ok(held) => Ok(identity.judged((&number, &stated), held).await),
        };
    }
    if identity.is_confirmed(&number, &stated) {
        return Ok(Compared::Same.into());
    }
    let is_of = |ahead: &Ahead| {
        ahead.number.system() == number.system()
            && ahead.number.value().expose_secret() == number.value().expose_secret()
            && !matches!(&ahead.held, Ok(held) if !identity.stands(held))
    };
    let held = if let Some(ahead) = ahead.filter(is_of) {
        ahead.held
    } else {
        // Both answers are in before they are judged, so the pseudonym is known to be of the holder.
        let (held, ()) = tokio::join!(
            identity.held(&number, on_behalf),
            identity.look_ahead(&number, on_behalf),
        );
        held
    };
    let held = held.map_err(|error| unsaid(&error))?;
    Ok(identity.judged((&number, &stated), held).await)
}

/// Returns the refusal of a write for which the identity source did not say who has the number.
fn unsaid(error: &DemographicsError) -> Refused {
    if let DemographicsError::DomainUnknown(unknown) = error {
        return refused(unknown);
    }
    let (status, kind) = if error.transient() {
        (StatusCode::SERVICE_UNAVAILABLE, IssueType::Transient)
    } else {
        (StatusCode::BAD_GATEWAY, IssueType::Exception)
    };
    let text = ferrohealth_server::run::chain(error);
    Refused::new(status, Issue::error(kind).diagnosing(text))
}

/// Compares `patient` more strictly than [`compared`] does, and always asks: one difference, or
/// nothing to compare, is [`Compared::InDoubt`], and a number of two active patients
/// [`Compared::TwoPatients`]. So is another first given name, or none, while it is `asked` whose the
/// number is.
///
/// # Errors
///
/// Returns the refusals of [`compared`].
pub(crate) async fn compared_while_open(
    settings: &Settings,
    (patient, asked): (&Value, Option<Asked>),
    on_behalf: &OnBehalfOf,
) -> Result<Found, Refused> {
    let Ok(Subject::Identified(number)) = settings.subject.patient(patient) else {
        return Ok(Compared::Same.into());
    };
    let identity = settings.subject.identity();
    let held = identity.held(&number, on_behalf).await;
    let held = held.map_err(|error| unsaid(&error))?;
    let stated = Stated::of(patient);
    Ok(identity
        .judged_while_open((&number, &stated), held, asked)
        .await)
}

/// Returns the number `resource` names its patient by, `None` when it names them otherwise, or by
/// one the caller may not name, which is refused where the subject is read.
fn number_alone(link: &SubjectLink, resource: &Value) -> Option<SourceIdentifier> {
    let named = resource
        .get("subject")
        .or_else(|| resource.get("patient"))?;
    let identifier = named.get("identifier")?;
    let system = identifier.get("system").and_then(Value::as_str);
    let value = identifier.get("value").and_then(Value::as_str)?;
    match link.identified(system, value) {
        Ok(Subject::Identified(number)) => Some(number),
        Ok(Subject::Patient(_)) | Err(_) => None,
    }
}

/// Returns each `Patient` among `resources` and contained in one of them.
fn patients_in<'a>(resources: impl Iterator<Item = &'a Value>) -> Vec<&'a Value> {
    let with_contained = resources.flat_map(|resource| {
        let contained = resource.get("contained").and_then(Value::as_array);
        std::iter::once(resource).chain(contained.unwrap_or_default())
    });
    with_contained
        .filter(|one| one.get("resourceType").and_then(Value::as_str) == Some(PATIENT))
        .collect()
}

/// Returns the refusal of the rest of a message whose number names another record than the one
/// an earlier delivery was stored in.
fn another_record() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(
            "a part of this was stored in another record than the one the patient number names now, so the rest is not stored",
        ),
    )
    .with_cause(Cause::AnotherRecord)
}

impl Ingest<'_> {
    /// Returns this ingest asking the identity source on behalf of
    /// `on_behalf`; the default asks for the bridge itself.
    #[must_use]
    pub fn with_on_behalf(mut self, on_behalf: OnBehalfOf) -> Self {
        self.on_behalf = on_behalf;
        self
    }

    /// Returns this ingest storing only what is missing of a message of which a part is stored
    /// in each of `ehrs`.
    #[must_use]
    pub(crate) fn beside_what_is_in(mut self, ehrs: Vec<EhrId>) -> Self {
        self.stored_in = ehrs;
        self
    }

    /// Refuses to store what is missing of a message when `person` has not each EHR a part of
    /// it is stored in. The EHRs of who was merged into `person` are theirs.
    ///
    /// # Errors
    ///
    /// Returns a `409` with [`Cause::AnotherRecord`], and the refusals of `Ingest::ehrs_of`.
    async fn is_where_it_was(&self, person: &Person) -> Result<(), Refused> {
        if self.stored_in.is_empty() {
            return Ok(());
        }
        let own = self.ehrs_of(person).await?;
        let is_theirs = self.stored_in.iter().all(|ehr| own.contains(ehr));
        is_theirs.then_some(()).ok_or_else(another_record)
    }

    /// Returns this ingest storing nothing for a patient who is not surely the one who has the
    /// number, but refusing with `unsure` when there is one. What stands already is found and
    /// answered as before.
    #[must_use]
    pub(crate) fn storing_nothing_for(mut self, unsure: Option<Refused>) -> Self {
        self.unsure = unsure;
        self
    }

    /// Refuses to store anything more while the patient is not surely the one who has the number.
    pub(super) fn refuse_the_unsure(&self) -> Result<(), Refused> {
        self.unsure.clone().map_or(Ok(()), Err)
    }

    /// Returns the person `subject` is, its pseudonym asked of the identity
    /// source, with the number it was asked with.
    pub(super) async fn person_of(&self, subject: Subject) -> Result<Named, Refused> {
        Patients {
            link: &self.settings.subject,
            store: self.store,
            programs: Arc::clone(&self.programs),
            client: &self.client,
            renders: (self.translator, self.demographics),
            on_behalf: self.on_behalf.clone(),
            asked: std::sync::Mutex::default(),
            unknown: std::sync::atomic::AtomicBool::default(),
            withheld: std::sync::atomic::AtomicBool::default(),
        }
        .named(subject)
        .await
    }

    /// Returns the person `patient`, a FHIR `Patient`, is, with the number the identity source
    /// was asked with.
    async fn named(&self, patient: &Value) -> Result<Named, Refused> {
        self.person_of(self.subject_of(patient)?).await
    }

    /// Refuses a write of `resources` when a patient it names is another person than the one who
    /// has their number at the identity source. While a registration under a number is open, a
    /// resource that names its patient by that number alone says nothing to compare.
    ///
    /// # Errors
    ///
    /// Returns a `409` with [`Cause::AnotherPerson`], [`Cause::TwoPatients`],
    /// [`Cause::BeforeTheirs`], [`Cause::DecidedInTheIndex`] or
    /// [`Cause::NumberInDoubt`], a `503` while a registration that can settle it is on its way, and
    /// the refusals of [`compared`] and [`asked_whose`].
    pub(crate) async fn about_the_holder(&self, resources: &[&Value]) -> Result<(), Refused> {
        let patients = patients_in(resources.iter().copied());
        let done = day::done(resources.iter().copied());
        for patient in &patients {
            let asked = asked_whose((self.settings, self.store), patient).await?;
            let found = if asked.is_some() {
                compared_while_open(self.settings, (patient, asked), &self.on_behalf).await?
            } else {
                compared(self.settings, (patient, &done, None), &self.on_behalf).await?
            };
            if asked == Some(Asked::Coming) && found.compared.can_be_settled() {
                return Err(before_its_registration());
            }
            match whose(self.settings, asked, (&found, false)).await {
                Whose::OfTheHolder => {}
                Whose::OfOneOfTwo => return Err(two_patients()),
                Whose::Anothers => return Err(another_person()),
                Whose::AnothersUnanswered if asked.is_none() => return Err(another_person()),
                Whose::AnothersUnanswered => return Err(in_doubt()),
                Whose::InDoubt => return Err(unlike_the_holder(found.compared)),
                Whose::DecidedThere | Whose::RefusedThere => return Err(decided_there()),
            }
        }
        let link = &self.settings.subject;
        for number in resources.iter().filter_map(|one| number_alone(link, one)) {
            let is_carried = patients.iter().any(|patient| {
                let own = link.patient(patient);
                matches!(own, Ok(Subject::Identified(own)) if is_one_number(&own, &number))
            });
            if is_carried {
                continue;
            }
            let asked = self.store.asked_whose(&number).await;
            match asked.map_err(|error| store_refusal(&error))? {
                None => {}
                Some(Asked::Coming) => return Err(before_its_registration()),
                Some(Asked::Here) => return Err(in_doubt()),
                Some(Asked::Nobody | Asked::InTheIndex) => return Err(decided_there()),
            }
        }
        Ok(())
    }

    /// Returns the EHRs `person` has, that of the current pseudonym first and
    /// then those of the persons merged into them. It creates and records
    /// nothing.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a CDR or an identity map that does not answer.
    pub(super) async fn ehrs_of(&self, person: &Person) -> Result<Vec<EhrId>, Refused> {
        let mut ehrs = Vec::new();
        for pseudonym in person.pseudonyms() {
            let held = ehr::held(&self.client, self.store, pseudonym).await;
            ehrs.extend(held.map_err(|error| ehr_refusal(&error))?);
        }
        Ok(ehrs)
    }

    /// Returns the EHRs `patient`, a FHIR `Patient`, has: more than one when
    /// another person was merged into them.
    ///
    /// # Errors
    ///
    /// Returns a `422` for a patient without an accepted identifier, the
    /// identity source's refusal of it, and the refusals of a CDR or an
    /// identity map that does not answer.
    pub async fn ehrs_of_patient(&self, patient: &Value) -> Result<Vec<EhrId>, Refused> {
        let named = self.named(patient).await?;
        self.ehrs_of(&named.person).await
    }

    /// Returns each pseudonym of `patient`, a FHIR `Patient`, the current one first and then those
    /// of the persons merged into them, with the EHRs [`Ingest::ehrs_of_patient`] returns.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Ingest::ehrs_of_patient`].
    pub(crate) async fn pseudonyms_and_ehrs(
        &self,
        patient: &Value,
    ) -> Result<(Vec<PersonId>, Vec<EhrId>), Refused> {
        let person = self.named(patient).await?.person;
        let ehrs = self.ehrs_of(&person).await?;
        Ok((person.pseudonyms().cloned().collect(), ehrs))
    }

    /// Returns each composition that came in under the number of `patient`, a FHIR
    /// `Patient`, with its EHR and its version container, but of those a person
    /// left where they stand.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Ingest::ehrs_of_patient`].
    pub async fn came_under(&self, patient: &Value) -> Result<Vec<(String, String)>, Refused> {
        let named = self.named(patient).await?;
        let came = named.number.iter();
        let numbers: Vec<_> = came.map(|came| came.number().clone()).collect();
        self.store
            .came_under(&numbers)
            .await
            .map_err(|error| store_refusal(&error))
    }

    /// Returns the numbers the version container `container` came in under, none when none was
    /// kept.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a store that does not answer.
    pub(super) async fn numbers_under(
        &self,
        container: &str,
    ) -> Result<Vec<SourceIdentifier>, Refused> {
        let numbers = self.store.numbers_of(container).await;
        numbers.map_err(|error| store_refusal(&error))
    }

    /// Refuses a change of the composition `container`, which stands in the record of
    /// another person than `patient`, when one of the numbers it came in under names `patient`
    /// now: a merge was undone, and a person decides about it, listed for one or not yet.
    ///
    /// The number of `patient` can be another one than it came in under. One without a kept
    /// number waits when it is listed, since nothing says whose it is.
    ///
    /// # Errors
    ///
    /// Returns that refusal, a `409` of `Ingest::awaits_a_person`, and the refusals of a
    /// store or an identity source that does not answer.
    pub async fn came_under_another(
        &self,
        patient: &Value,
        container: &HierObjectId,
    ) -> Result<(), Refused> {
        let numbers = self.numbers_under(container.value()).await?;
        if numbers.is_empty() {
            return self.decided(container).await;
        }
        let named = match self.named(patient).await {
            Ok(named) => named,
            Err(refused)
                if matches!(
                    refused.cause(),
                    Some(Cause::PatientUnknown | Cause::DomainUnknown)
                ) =>
            {
                return Ok(());
            }
            Err(refused) => return Err(refused),
        };
        for number in &numbers {
            if self.is_number_of(&named, number).await? == Some(true) {
                return self.undismissed(&numbers, container).await;
            }
        }
        Ok(())
    }

    /// Refuses a change of the composition `container`, which came in under `numbers`, but when
    /// a person left it where it stands.
    ///
    /// # Errors
    ///
    /// Returns that refusal, a `409` of `Ingest::awaits_a_person`, and the one of a store
    /// that does not answer.
    async fn undismissed(
        &self,
        numbers: &[SourceIdentifier],
        container: &HierObjectId,
    ) -> Result<(), Refused> {
        let undismissed = self.store.came_under(numbers).await;
        let undismissed = undismissed.map_err(|error| store_refusal(&error))?;
        if undismissed.iter().any(|(_, one)| one == container.value()) {
            Err(self.awaits_a_person(container, numbers).await)
        } else {
            Ok(())
        }
    }

    /// Returns the refusal of a change to the composition `container`, which came in under
    /// `numbers`, until a person decided about it: that two patients were separated where the
    /// bridge knows that they were one when it was stored, and else that a number is another
    /// patient's now. It is the refusal of a store or an identity source that does not answer.
    pub(super) async fn awaits_a_person(
        &self,
        container: &HierObjectId,
        numbers: &[SourceIdentifier],
    ) -> Refused {
        let identity = self.settings.subject.identity();
        let mut is_anothers = false;
        for number in numbers {
            let person = match identity.recorded(number, &self.on_behalf).await {
                Ok(Some(person)) => person,
                Err(error) if error.transient() => return refused(&error),
                // NOTE: no specification governs this: our own design; a number that names nobody
                // says nothing of whose the composition is.
                Ok(None) | Err(_) => continue,
            };
            match self.store.whose(container.value(), person.current()).await {
                Ok(RecordOf::Own) => {}
                Ok(RecordOf::Joined) => return separated(),
                Ok(RecordOf::Another) => is_anothers = true,
                Err(error) => return store_refusal(&error),
            }
        }
        if is_anothers {
            passed_on()
        } else {
            separated()
        }
    }

    /// Refuses to do `what` to the composition `container` in the record of `patient`, who
    /// asks for it, when the numbers it came in under name another person now: each of them
    /// for a change, and one of them for a withdrawal, which takes what is of both.
    ///
    /// A merge was undone then, and the check that lists the composition has yet to run. One
    /// that a person left where it stands belongs here.
    ///
    /// # Errors
    ///
    /// Returns that refusal, a `409` of `Ingest::awaits_a_person`, and the refusals of a
    /// store or an identity source that does not answer.
    pub async fn is_of_the_patient(
        &self,
        patient: &Value,
        (container, what): (&HierObjectId, Touch),
    ) -> Result<(), Refused> {
        let numbers = self.numbers_under(container.value()).await?;
        if numbers.is_empty() {
            return Ok(());
        }
        let named = self.named(patient).await?;
        let mut is_anothers = false;
        for number in &numbers {
            match self.is_number_of(&named, number).await? {
                Some(true) if what == Touch::Change => return Ok(()),
                Some(false) => is_anothers = true,
                Some(true) | None => {}
            }
        }
        if !is_anothers {
            return Ok(());
        }
        self.undismissed(&numbers, container).await
    }

    /// Returns whether `number` names the person `named` now, `None` when it names nobody.
    ///
    /// # Errors
    ///
    /// Returns the refusal of an identity source that does not answer.
    async fn is_number_of(
        &self,
        named: &Named,
        number: &SourceIdentifier,
    ) -> Result<Option<bool>, Refused> {
        let identity = self.settings.subject.identity();
        match identity.recorded(number, &self.on_behalf).await {
            Ok(Some(person)) => Ok(Some(person.current() == named.person.current())),
            Err(error) if error.transient() => Err(refused(&error)),
            // NOTE: no specification governs this: our own design; a number that names nobody
            // says nothing of whose the composition is.
            Ok(None) | Err(_) => Ok(None),
        }
    }

    /// Returns those of the version `containers` in the record of `patient` whose numbers
    /// all name another person now, as [`Ingest::is_of_the_patient`] tells it of a change.
    ///
    /// Each number is asked about once, so a long list costs no question for each entry.
    ///
    /// # Errors
    ///
    /// Returns the refusals of a store or an identity source that does not answer.
    pub async fn of_another(
        &self,
        patient: &Value,
        containers: BTreeSet<String>,
    ) -> Result<BTreeSet<String>, Refused> {
        let mut numbered = Vec::new();
        for container in containers {
            let numbers = self.numbers_under(&container).await?;
            if !numbers.is_empty() {
                numbered.push((container, numbers));
            }
        }
        let mut others = BTreeSet::new();
        if numbered.is_empty() {
            return Ok(others);
        }
        let named = self.named(patient).await?;
        let mut asked: Vec<(SourceIdentifier, Option<bool>)> = Vec::new();
        for (container, numbers) in numbered {
            let mut said = Vec::new();
            for number in &numbers {
                let known = asked.iter().find(|(one, _)| is_one_number(one, number));
                said.push(if let Some((_, known)) = known {
                    *known
                } else {
                    let found = self.is_number_of(&named, number).await?;
                    asked.push((number.clone(), found));
                    found
                });
            }
            if said.contains(&Some(false)) && !said.contains(&Some(true)) {
                others.insert(container);
            }
        }
        if others.is_empty() {
            return Ok(others);
        }
        let of_others = asked.into_iter().filter(|(_, found)| *found == Some(false));
        let of_others: Vec<SourceIdentifier> = of_others.map(|(number, _)| number).collect();
        let undismissed = self.store.came_under(&of_others).await;
        let undismissed = undismissed.map_err(|error| store_refusal(&error))?;
        let undismissed: BTreeSet<String> = undismissed.into_iter().map(|(_, one)| one).collect();
        others.retain(|container| undismissed.contains(container));
        Ok(others)
    }

    /// Refuses the changes and the withdrawals this makes for `patient` while a person has
    /// to decide in whose record one of the compositions belongs, and already before it is
    /// listed for one.
    ///
    /// A patient nobody knows is left to the ingest, which refuses them itself.
    ///
    /// # Errors
    ///
    /// Returns that refusal, a `409` of `Ingest::awaits_a_person`, and the refusals of a
    /// store or an identity source that does not answer.
    pub async fn touches_only_its_own(&self, patient: &Value) -> Result<(), Refused> {
        let mut touched = Vec::new();
        for update in self.updates.values() {
            let of = |error| stored_identifier(&error);
            let ehr = update.binding.ehr(&update.id).map_err(of)?;
            let container = update.binding.container(&update.id).map_err(of)?;
            touched.push((ehr, container, Touch::Change));
        }
        for (container, ehr) in self
            .withdrawals
            .iter()
            .zip(self.withdrawn_from.iter().cycle())
        {
            touched.push((ehr.clone(), container.clone(), Touch::Withdrawal));
        }
        if touched.is_empty() {
            return Ok(());
        }
        let own = match self.known_ehrs(patient).await {
            Ok(own) => own,
            Err(refused) if refused.status().is_server_error() => return Err(refused),
            // NOTE: no specification governs this: our own design; the ingest asks for the same
            // patient and refuses them with its own words.
            Err(_refused) => return Ok(()),
        };
        for (ehr, container, what) in &touched {
            if !own.contains(ehr) {
                self.decided(container).await?;
                self.came_under_another(patient, container).await?;
                continue;
            }
            match what {
                Touch::Change => self.changeable(container).await?,
                Touch::Withdrawal => self.decided(container).await?,
            }
            self.is_of_the_patient(patient, (container, *what)).await?;
        }
        Ok(())
    }

    /// Returns the EHR in which something stands that this changes or withdraws, `None`
    /// when it changes nothing that stands.
    #[must_use]
    pub fn changes_in(&self) -> Option<String> {
        let changed = self.updates.values().next();
        let changed = changed.map(|update| update.binding.ehr_id.clone());
        let withdrawn = self.withdrawn_from.as_ref();
        changed.or_else(|| withdrawn.map(|ehr| ehr.as_str().to_owned()))
    }

    /// Returns the EHR in which what `mapped` changes and this withdraws
    /// stands, `None` when nothing that stands is changed.
    ///
    /// # Errors
    ///
    /// Returns a `409` when it is no EHR of `person` and when it is two, and
    /// the refusals of `Ingest::is_where_it_was`.
    pub(super) async fn changed_in(
        &self,
        person: &Person,
        mapped: &[Mapped],
    ) -> Result<Option<EhrId>, Refused> {
        self.is_where_it_was(person).await?;
        let mut standing = Vec::new();
        for entry in mapped {
            if let Some(update) = self.updates.get(&entry.position) {
                let ehr = update.binding.ehr(&update.id);
                let ehr = ehr.map_err(|error| stored_identifier(&error))?;
                standing.push((ehr, Some(entry)));
            }
        }
        standing.extend(self.withdrawn_from.clone().map(|ehr| (ehr, None)));
        let Some((first, _)) = standing.first() else {
            return Ok(None);
        };
        let own = self.ehrs_of(person).await?;
        if let Some((_, entry)) = standing.iter().find(|(ehr, _)| !own.contains(ehr)) {
            return Err(entry.map_or_else(anothers, in_another_ehr));
        }
        if standing.iter().any(|(ehr, _)| ehr != first) {
            return Err(in_two_records());
        }
        Ok(Some(first.clone()))
    }
}
