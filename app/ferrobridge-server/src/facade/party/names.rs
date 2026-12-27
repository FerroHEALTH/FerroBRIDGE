// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each name of a person is used for on the day it is stored.
//!
//! FHIR R4 says it in up to three places: `HumanName.use`, `HumanName.period`,
//! "the period of time when this name was valid for the named person"
//! (`datatypes.html`, `HumanName`), and the extension `name-usage` for a usage
//! that has no code. A `PARTY_IDENTITY` says it in one, its name (RM Demographic
//! IM, the `PARTY` class). So [`stated`] settles the three into one before the
//! mapping runs: a name whose period has ended is an old one, but for a maiden
//! name, which stays one; `use` wins over the extension; and a newborn's name is
//! `temp` with the words for it. No specification governs the order: our own
//! design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::functions::MappingCodeError;
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

/// The types whose `name` is a list of `HumanName` a party context maps.
const PERSONS: [&str; 3] = ["Patient", "Practitioner", "RelatedPerson"];

/// The extension that says what a name with no `use` of its own is used for.
const NAME_USAGE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/name-usage";

/// The words the shipped definitions and mappings hold each `HumanName.use` under.
const USES: [(&str, &str); 7] = [
    ("usual", "Reporting name"),
    ("official", "Legal name"),
    (TEMPORARY, "Temporary name"),
    (MAIDEN, "Maiden name"),
    ("nickname", "Nickname"),
    ("anonymous", "Anonymous name"),
    (OLD, "Old name"),
];

/// The use of a name that is no longer the person's.
const OLD: &str = "old";

/// The use of a name before a marriage, which is a former name by itself.
const MAIDEN: &str = "maiden";

/// The use of a name given for the time being.
const TEMPORARY: &str = "temp";

/// The words that make a temporary name that of a newborn.
const NEWBORN: &str = "Newborn name";

/// What an identity with no usage is called, and the codes of the usages, which
/// the mappings read as one of the usages itself.
const TAKEN: [&str; 8] = [
    "Name",
    "Person name",
    "at20",
    "at21",
    "at22",
    "at23",
    "at24",
    "at25",
];

/// Returns `document` with one statement of what each name of the person is used
/// for at `now`, and a loss for each element that has no place in the record.
///
/// # Errors
///
/// Returns [`EngineError::MappingCode`] for an extension that does not say what
/// the name is used for or says it in words that stand for a `use`, for a
/// `use` that is no code of FHIR R4 and for an end of a period that is no date.
pub(crate) fn stated(
    document: &Value,
    now: &Timestamp,
) -> Result<(Value, Vec<Warning>), EngineError> {
    let mut settled = document.clone();
    let mut lost = Vec::new();
    let Value::Object(ref mut resource) = settled else {
        return Ok((settled, lost));
    };
    let Some(kind) = resource
        .get("resourceType")
        .and_then(Value::as_str)
        .filter(|kind| PERSONS.contains(kind))
        .map(String::from)
    else {
        return Ok((settled, lost));
    };
    if let Some(Value::Array(names)) = resource.get_mut("name") {
        for (index, name) in names.iter_mut().enumerate() {
            if let Value::Object(name) = name {
                settle(name, &format!("{kind}.name[{index}]"), now, &mut lost)?;
            }
        }
    }
    Ok((settled, lost))
}

/// Leaves one statement of what `name`, at `path`, is used for at `now`, and
/// adds what the record does not hold of it to `lost`.
fn settle(
    name: &mut Object,
    path: &str,
    now: &Timestamp,
    lost: &mut Vec<Warning>,
) -> Result<(), EngineError> {
    let mut leave = |below: &str| {
        lost.push(Warning::new(
            Loss::NotStored,
            Location::default().with_fhir(format!("{path}.{below}")),
        ));
    };
    let words = usage(name, path)?;
    let sent = name.get("use").and_then(Value::as_str).map(String::from);
    if let Some(sent) = &sent
        && !USES.iter().any(|(used, _)| used == sent)
    {
        return Err(refused(format!(
            "`{path}.use` is no code of FHIR R4 `name-use`"
        )));
    }
    let mut over = false;
    if let Some(period) = name.get("period") {
        leave("period");
        if let Some(end) = period.get("end").and_then(Value::as_str) {
            over = ended(end, now)
                .ok_or_else(|| refused(format!("`{path}.period.end` is no date")))?
                && sent.as_deref() != Some(MAIDEN);
        }
    }
    if over {
        if sent.as_deref().is_some_and(|used| used != OLD) {
            leave("use");
        }
        name.insert(String::from("use"), Value::String(String::from(OLD)));
    }
    let Some((place, words)) = words else {
        return Ok(());
    };
    let used = if over { Some(OLD) } else { sent.as_deref() };
    match used {
        // The extension alone tells the mapping of a newborn's name.
        Some(TEMPORARY) if words == NEWBORN => {
            name.remove("use");
        }
        Some(used) => {
            if !USES.contains(&(used, words.as_str())) {
                leave(&format!("extension[{place}]"));
            }
            without_usage(name);
        }
        None if words == NEWBORN
            || TAKEN.contains(&words.as_str())
            || USES.iter().any(|&(_, taken)| taken == words) =>
        {
            return Err(refused(format!(
                "`{path}.extension[{place}]` names a usage that `{path}.use` has a code for, or \
                 a word the record keeps for itself: send the `use`"
            )));
        }
        None => {}
    }
    Ok(())
}

/// Returns the words the extension of `name`, at `path`, says it is used for in,
/// with the place of the extension.
fn usage(name: &Object, path: &str) -> Result<Option<(usize, String)>, EngineError> {
    let mut found = name
        .get("extension")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, extension)| is_usage(extension));
    let Some((place, extension)) = found.next() else {
        return Ok(None);
    };
    let words = extension
        .get("valueString")
        .and_then(Value::as_str)
        .filter(|words| !words.trim().is_empty() && found.next().is_none())
        .ok_or_else(|| {
            refused(format!(
                "`{path}.extension` has to say once, as a `valueString`, what the name is used for"
            ))
        })?;
    Ok(Some((place, String::from(words))))
}

/// Whether `extension` says what a name is used for.
fn is_usage(extension: &Value) -> bool {
    extension.get("url").and_then(Value::as_str) == Some(NAME_USAGE)
}

/// Takes the extension that says what `name` is used for out of it.
fn without_usage(name: &mut Object) {
    if let Some(Value::Array(extensions)) = name.get_mut("extension") {
        extensions.retain(|extension| !is_usage(extension));
        if extensions.is_empty() {
            name.remove("extension");
        }
    }
}

/// Whether a period that ends at `end` is over at `now`, `None` when `end` is no
/// FHIR `dateTime`.
///
/// "If the end of the period has a value of 2012-02-03, then this includes that
/// whole day" (R4 `datatypes.html`, `Period`), and a year or a month its whole
/// length. A day with no zone is one of UTC, the zone the bridge dates in.
pub(crate) fn ended(end: &str, now: &Timestamp) -> Option<bool> {
    let first = match end.len() {
        4 => format!("{end}-12-01"),
        7 => format!("{end}-01"),
        10 => String::from(end),
        _ => return end.parse::<Timestamp>().ok().map(|end| end < *now),
    };
    let first: Date = first.parse().ok()?;
    let last = if end.len() == 10 {
        first
    } else {
        first.last_of_month()
    };
    Some(last < TimeZone::UTC.to_datetime(*now).date())
}

/// Returns the refusal of a name for `reason`, which carries no part of it.
fn refused(reason: String) -> EngineError {
    let code = String::from("nameUsage");
    EngineError::MappingCode {
        mapping: String::from("name"),
        code: code.clone(),
        element: None,
        source: Box::new(MappingCodeError::Refused { code, reason }),
    }
}
