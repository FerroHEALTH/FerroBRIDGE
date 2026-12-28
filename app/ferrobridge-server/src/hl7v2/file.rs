// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A file (OBX-2 `ED`) this receiver cannot store, and what a site has to do about it.
//!
//! The bridge guesses no media type, and a file that does not decode is none (HL7 v2.5.1
//! §2.A.24). No specification governs what the sender is told of it: our own design.

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::map::encapsulated::{Encapsulated, EncapsulatedError, MediaTypes};
use ferrobridge_hl7v2::parse::{ErrorCode, Location, Message};

use crate::hl7v2::answer::Settled;
use crate::hl7v2::correction::held::Fault;
use crate::sources::document::Mllp;

/// What is said of the rest of a message that is refused for a file.
const NOTHING_STORED: &str =
    "None of the message is in the record. The patient index may hold what it says of the patient";

/// Takes the files of `message` that cannot be read out of `lost`, and returns where they
/// are by why. `mllp` names the media types the site gives the names its sender writes.
///
/// # Errors
///
/// Returns [`Settled::Routes`] for a table of the source that cannot be read.
pub(super) fn faults(
    message: &Message,
    lost: &mut Vec<Location>,
    mllp: &Mllp,
) -> Result<Vec<Fault>, Settled> {
    let types = mllp.files().map_err(|_refused| Settled::Routes)?;
    let mut found: Vec<(EncapsulatedError, Vec<Location>)> = Vec::new();
    lost.retain(|at| {
        let Some(why) = refused(message, at, &types) else {
            return true;
        };
        match found.iter_mut().find(|(one, _)| *one == why) {
            Some((_, places)) => places.push(at.clone()),
            None => found.push((why, vec![at.clone()])),
        }
        false
    });
    let faults = found.into_iter();
    Ok(faults
        .map(|(why, places)| Fault::File(why, places))
        .collect())
}

/// Returns why the file at `at` cannot be read, `None` when it can be or is none.
fn refused(message: &Message, at: &Location, types: &MediaTypes) -> Option<EncapsulatedError> {
    if at.segment != "OBX" || at.field != Some(5) {
        return None;
    }
    let mut results = message.segments().iter().filter(|one| one.id() == "OBX");
    let result = results.nth(at.sequence.checked_sub(1)?)?;
    let place = at.repetition.unwrap_or(1).checked_sub(1)?;
    let value = result.field(5)?.repetitions().get(place)?;
    (result.text(2) == Some("ED"))
        .then(|| Encapsulated::read(value, types).err())
        .flatten()
}

/// Returns the reason code of a file that is refused for `why`, and the reason, which names
/// a component and never a value.
pub(super) const fn reason(why: EncapsulatedError) -> (&'static str, &'static str) {
    match why {
        EncapsulatedError::MediaType => (
            "file-type-unknown",
            "the type of this file is not known: ED.2 and ED.3 name no media type, such as `application` and `pdf`. Set `media_types` in the source of this sender, which gives the names it writes there a media type, and send the message again",
        ),
        EncapsulatedError::Encoding => (
            "file-encoding-unknown",
            "the encoding of this file is not known: ED.4 is none of `Base64`, `Hex` and `A` (HL7 table 0299). Let the sender name it and send the message again",
        ),
        _ => (
            "file-unreadable",
            "this file cannot be read: ED.5 is empty, does not decode in the encoding ED.4 names, or holds a separator that is not escaped, such as `&` or `^` in encoding `A`. Let the sender send the message again with the whole file, best in `Base64`",
        ),
    }
}

/// Returns the answer to a message that is refused for its files at `places`.
pub(super) fn answer(why: EncapsulatedError, places: &[Location]) -> (Code, Vec<Error>) {
    let error = |at: &Location| Error {
        severity: Severity::Error,
        locations: vec![at.clone()],
        code: ErrorCode::Application,
        text: format!("{}. {NOTHING_STORED}", reason(why).1),
    };
    (Code::Error, places.iter().map(error).collect())
}
