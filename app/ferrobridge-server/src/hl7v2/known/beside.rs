// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message stores although the record may hold it already.
//!
//! Where nobody can say whether an earlier message brought the same, one too many is
//! safer in a record than one that is missing. So it is stored, its sender is warned,
//! and the failures queue lists its composition for a person to compare. No
//! specification governs this: our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::parse::Location;
use fhir_types::codec::Value;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::open::Open;
use super::underway::Holder;
use super::{Note, Sent, answer};

/// The reason code such a thing is listed under.
const CODE: &str = "may-stand-twice";

/// Why something a message stores may stand in the record twice.
#[derive(Debug, Clone)]
pub(in crate::hl7v2) enum Beside {
    /// Nobody knows whether this earlier message is stored.
    Unanswered(Option<Sent>),
    /// A person let go of these earlier messages.
    LetGo(Vec<Option<Sent>>),
    /// Another message stored one while this one was stored.
    Another,
    /// An earlier delivery of the message stored it, which is of this kind, and nobody
    /// knew when later messages were stored.
    Unacknowledged(&'static str),
    /// An earlier delivery of the message stored this visit, and the bridge follows the one in
    /// this container, `None` when it does not say which.
    Visit(Option<String>),
}

/// Something that is stored and that a person has to look at.
#[derive(Debug)]
pub(in crate::hl7v2) struct LookAt {
    /// The field that shows it.
    pub(super) at: Location,
    /// What the sender is told of it.
    pub(super) note: Note,
    /// What the failures queue lists of it.
    pub(in crate::hl7v2) open: Open,
}

/// What the rows of a stored message leave to tell its sender and a person.
#[derive(Debug, Default)]
pub(in crate::hl7v2) struct Looked {
    /// What the sender is told, each with the field that shows it.
    pub(in crate::hl7v2) notes: Vec<(Location, Note)>,
    /// What the failures queue lists.
    pub(in crate::hl7v2) open: Vec<Open>,
    /// What the queue lists by these and no longer has to ask.
    pub(in crate::hl7v2) over: Vec<String>,
}

impl Looked {
    /// Tells the sender and a person of `one`.
    pub(super) fn push(&mut self, one: LookAt) {
        self.notes.push((one.at, one.note));
        self.open.push(one.open);
    }
}

/// Whether `resource` says that it happened on a day after `holder` came, so that the
/// message of that one cannot have brought it. A day between the two is left for the
/// zones and the clocks.
fn is_later(resource: &Value, holder: &Holder) -> bool {
    let day = resource.get("occurrenceDateTime").and_then(Value::as_str);
    let day = day.and_then(|time| time.get(..10)?.parse::<Date>().ok());
    let came = TimeZone::UTC.to_datetime(holder.since).date();
    day.zip(came.tomorrow().ok())
        .is_some_and(|(day, last)| day > last)
}

impl Beside {
    /// Returns why `resource` may stand twice once a person let go of `holders`, `None`
    /// when none of their messages can have brought it.
    pub(super) fn those(holders: &[Holder], resource: &Value) -> Option<Self> {
        let before: Vec<Option<Sent>> = (holders.iter())
            .filter(|holder| !is_later(resource, holder))
            .map(|holder| holder.message.clone())
            .collect();
        (!before.is_empty()).then_some(Self::LetGo(before))
    }

    /// Returns why the failures queue lists it.
    fn reason(&self) -> String {
        const COMPARE: &str = "compare the two in the record of the patient, and delete one by hand if they are the same";
        match self {
            Self::Unanswered(earlier) => format!(
                "this is stored, and it may stand twice: nobody knows whether an earlier message{} that brought it too is in the record: {COMPARE}",
                answer::found_by(earlier.as_ref())
            ),
            Self::LetGo(earlier) => {
                let named: Vec<String> = (earlier.iter())
                    .map(|one| answer::found_by(one.as_ref()))
                    .collect();
                format!(
                    "this is stored, and it may stand twice, beside what an earlier message{} stored that was let go of here: {COMPARE}",
                    named.join(",")
                )
            }
            Self::Another => format!(
                "this is stored, and it may stand twice: another message stored one like it at the same time: {COMPARE}"
            ),
            Self::Unacknowledged(kind) => format!(
                "the first delivery of this message stored this {kind} and was not acknowledged, and later messages were stored meanwhile without it: look in the record of the patient whether it stands twice, or still says what a later message changed or took away, and delete it by hand then",
            ),
            Self::Visit(followed) => {
                let named = (followed.as_ref())
                    .map_or_else(String::new, |uid| format!(", the composition {uid}"));
                format!(
                    "the first delivery of this message stored this visit and was not acknowledged, and the bridge follows another one of the same number{named}: a transfer, a discharge or a cancellation changes that one alone. Look in the record of the patient whether the visit stands twice. When it does, keep the one the bridge follows: take over in it by hand what only this one says, such as the ward or the class, and then delete this one. When the visit the bridge follows was cancelled meanwhile, this one stands alone and does not hold: then delete this one"
                )
            }
        }
    }

    /// Returns what is told of the composition of `version`, stored for the field `at`
    /// shows, which a person finds at its sender by `who`.
    pub(in crate::hl7v2) fn told(
        &self,
        at: Location,
        who: &str,
        version: &ObjectVersionId,
    ) -> LookAt {
        let composition = version.versioned_object_id().value().to_owned();
        LookAt {
            at,
            note: Note::Beside,
            open: Open {
                key: format!("{CODE}/{composition}"),
                code: CODE,
                reason: Cow::Owned(format!("{who}{}", self.reason())),
                composition: Some(composition),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use fhir_types::codec::Value;

    use super::{Beside, is_later};
    use crate::hl7v2::known::underway::Holder;

    #[test]
    fn a_visit_that_may_stand_twice_names_the_one_the_bridge_follows() {
        let named = Beside::Visit(Some(String::from("visit-2"))).reason();
        assert!(named.contains("the composition visit-2"), "{named}");
        let unnamed = Beside::Visit(None).reason();
        assert!(!unnamed.contains("the composition"), "{unnamed}");
        for reason in [named, unnamed] {
            assert!(
                reason.contains("keep the one the bridge follows"),
                "{reason}"
            );
            assert!(reason.contains("what only this one says"), "{reason}");
            assert!(reason.contains("was cancelled meanwhile"), "{reason}");
        }
    }

    #[test]
    fn what_happened_after_the_earlier_message_came_is_not_what_it_brought() {
        let holder: Holder = serde_json::from_str(
            r#"{"contribution": "c", "since": "2026-12-04T23:30:00Z", "ehrs": [], "message": null}"#,
        )
        .expect("a holder");
        for (time, expected) in [
            ("2026-12-04", false),
            ("2026-12-05T09:00:00+01:00", false),
            ("2026-12-06", true),
            ("2027-10-01T10:00:00+02:00", true),
            ("2027", false),
        ] {
            let resource = Value::Object(BTreeMap::from([(
                String::from("occurrenceDateTime"),
                Value::String(time.to_owned()),
            )]));
            assert_eq!(expected, is_later(&resource, &holder), "{time}");
        }
    }
}
