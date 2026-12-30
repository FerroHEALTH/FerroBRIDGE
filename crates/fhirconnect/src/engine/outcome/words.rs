// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a declared loss is called where a person reads it.

use core::fmt;

use super::Loss;
use super::SkipReason;
use super::Warning;

/// What [`Loss::NotStored`] says.
const NOT_STORED: &str = "the record does not hold this element, and it is stored without it";

/// What [`Loss::Contradicted`] says.
const CONTRADICTED: &str = "the status of the document and the one of its report contradict each other: the record holds the one that claims less or says that the report was changed, and does not hold this one";

/// What [`Loss::Corrected`] says.
const CORRECTED: &str = "this result was changed after it was final, and the record has no place for that status: it is stored and reads as a final one. Replace the earlier result with it, since an earlier one that stays beside it still reads as right";

/// What [`Loss::InWords`] says.
const IN_WORDS: &str = "the allergen is stored in words alone: a program that counts allergies cannot tell an allergy from the statement that there is none, and a check of a prescription against allergies does not recognise it, so send its code";

/// What [`Loss::OtherWords`] says.
const OTHER_WORDS: &str = "the resource has a name of its own, which is stored, and the words of the reference to it say something else: these words, such as a strength, are carried into no structured element of the composition";

/// What [`Loss::StillOrdered`] says.
const STILL_ORDERED: &str = "this prescription replaces an earlier one, and storing it changes nothing of that one: when the record holds it, it still stands there as an order, so take it back";

/// What [`Loss::InComment`] says.
const IN_COMMENT: &str = "these words stand in the comment of the order alone, and a program shows each medicine as an order to be carried out: send medicines of which the patient is to take one or the other as separate prescriptions";

/// What [`Loss::FurtherAuthor`] says.
const FURTHER_AUTHOR: &str = "the composition has one composer, the author who attests the document or else the first person among the authors, and holds this author as a participation with the function `author`";

/// What [`Loss::DayKept`] says.
const DAY_KEPT: &str = "the date of resolution that the record holds stays: when this illness ended on another day, send that day in abatementDateTime";

/// What [`Loss::ChangedResult`] says of a performer the update leaves out.
const WITHOUT_OBSERVER: &str = "the update changes this result and names nobody as its performer, so who reported the result before no longer stands with it: send who reported it as it is now, when you know";

/// What [`Loss::ChangedResult`] says of one it sends back.
const OBSERVER_OF_BEFORE: &str = "the update changes this result and sends the performer who stood with it before: they are stored as sent, so check who reported the result as it is now";

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.loss, f)
    }
}

impl fmt::Display for Loss {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Skipped {
                ref mapping,
                ref reason,
            } => write!(f, "the mapping {mapping} did not run: {reason}"),
            Self::Defaulted { ref field } => write!(f, "the engine filled {field}"),
            Self::LastOfMany { ref path, dropped } => write!(
                f,
                "{path} holds one value, so the write dropped {dropped} earlier occurrences"
            ),
            Self::OneWayFallback {
                ref cell,
                ref field,
            } => write!(f, "{cell} filled {field} by a rule that runs one way"),
            Self::UnmappedOccurrences {
                ref archetype,
                count,
            } => write!(
                f,
                "the composition holds {archetype} {count} more times, which this run over its first occurrence did not map"
            ),
            Self::InapplicableOccurrences {
                ref archetype,
                count,
            } => write!(
                f,
                "the context's condition does not hold at {count} occurrences of {archetype}, so no resource maps them"
            ),
            Self::Uncovered {
                ref archetype,
                count,
            } => uncovered(f, archetype, count),
            Self::AnotherSubject {
                ref archetype,
                count,
            } => another_subject(f, archetype, count),
            Self::Absent { ref reason } => write!(
                f,
                "the element is written absent, data-absent-reason `{reason}`"
            ),
            Self::Unread { ref node } => write!(
                f,
                "the composition holds the element {node}, which no mapping carries into the resource"
            ),
            Self::Beside { standing } => write!(
                f,
                "the record holds more than this resource says: {}",
                standing.beside_words()
            ),
            Self::NotStored => f.write_str(NOT_STORED),
            Self::EarlierTemplate { ref template } => earlier_template(f, template),
            Self::Unlinked(ref entry) => fmt::Display::fmt(entry, f),
            Self::Contradicted => f.write_str(CONTRADICTED),
            Self::Corrected => f.write_str(CORRECTED),
            Self::PartyParts { ref parts } => write!(
                f,
                "the record holds the name and one identifier of this party, and does not hold {}",
                parts.join(", ")
            ),
            Self::InWords => f.write_str(IN_WORDS),
            Self::StatedInWords { ref about } => write!(
                f,
                "the {about} is stored in words alone: a program that lists what the record holds cannot tell a {about} from the statement that there is none, so send its code"
            ),
            Self::OtherWords => f.write_str(OTHER_WORDS),
            Self::StillOrdered => f.write_str(STILL_ORDERED),
            Self::InComment => f.write_str(IN_COMMENT),
            Self::FurtherAuthor => f.write_str(FURTHER_AUTHOR),
            Self::Replaced { ref about } => replaced(f, about),
            Self::LeftOut { ref about } => write!(
                f,
                "the update leaves this element out, so the {about} is no longer in the record: send the element to keep it"
            ),
            Self::LeftBehind { ref about } => write!(
                f,
                "the update is about something else than the entry was, so the {about} that belonged to it is no longer in the record: the version before still holds it"
            ),
            Self::OfAnother { ref about } => write!(
                f,
                "the update is about something else than the entry was, and sends the {about} that belonged to it: it is stored as sent, so check that it belongs to what is named now"
            ),
            Self::Unseen { ref about } => unseen(f, about),
            Self::StillHeld { ref about } => still_held(f, about),
            Self::ChangedResult { is_sent } => f.write_str(observer(is_sent)),
            Self::DayKept => f.write_str(DAY_KEPT),
            Self::QuoteChanged { ref about } => write!(
                f,
                "a line of a note changes what it quotes of the record: the line is stored as a comment, and the {about} stays in the record as it was"
            ),
            Self::DisplayWarned {
                ref mapping,
                ref system,
                ref code,
                ref warnings,
            } => display_warned(f, (mapping, system, code), &warnings.join("; ")),
        }
    }
}

/// Writes what [`Loss::Replaced`] says of `about`.
fn replaced(f: &mut fmt::Formatter<'_>, about: &str) -> fmt::Result {
    write!(
        f,
        "a note quotes the {about} of the record in words, and this new value takes its place: the words are no longer in the record"
    )
}

/// Writes what [`Loss::EarlierTemplate`] says of a record under `template`.
fn earlier_template(f: &mut fmt::Formatter<'_>, template: &str) -> fmt::Result {
    write!(
        f,
        "this element is not stored: the record stands under {template}, an earlier version of its template that has no place for it. What the record says of it in another place stays as it was. The rest of the update is stored"
    )
}

/// Returns what [`Loss::ChangedResult`] says of a performer that the update sends, or leaves out.
const fn observer(is_sent: bool) -> &'static str {
    if is_sent {
        OBSERVER_OF_BEFORE
    } else {
        WITHOUT_OBSERVER
    }
}

/// Writes what [`Loss::StillHeld`] says of `about`.
fn still_held(f: &mut fmt::Formatter<'_>, about: &str) -> fmt::Result {
    write!(
        f,
        "the record still holds {about}, which a read does not show, beside what this update changes: check in the application that wrote this that it is still true"
    )
}

/// Writes what [`Loss::Uncovered`] says of `count` entries of `archetype`.
fn uncovered(f: &mut fmt::Formatter<'_>, archetype: &str, count: usize) -> fmt::Result {
    write!(
        f,
        "the composition holds {count} entries of {archetype}, which no context of the mapping set maps, so no resource carries them"
    )
}

/// Writes what [`Loss::AnotherSubject`] says of `count` entries of `archetype`.
fn another_subject(f: &mut fmt::Formatter<'_>, archetype: &str, count: usize) -> fmt::Result {
    write!(
        f,
        "{count} entries of {archetype} are about somebody else than the patient, so no resource carries them"
    )
}

/// Writes what [`Loss::Unseen`] says of `about`.
fn unseen(f: &mut fmt::Formatter<'_>, about: &str) -> fmt::Result {
    write!(
        f,
        "the record held {about}, which a read does not show, with what this update replaces or takes out: it is no longer in the record, and the version before still holds it. Record it again if it is still true"
    )
}

/// Writes what [`Loss::DisplayWarned`] says of the `code` in `system` that `mapping` took.
fn display_warned(
    f: &mut fmt::Formatter<'_>,
    (mapping, system, code): (&str, &str, &str),
    warnings: &str,
) -> fmt::Result {
    write!(
        f,
        "the mapping {mapping} took the display of {code} in {system} from an answer the terminology server sent with a warning: {warnings}"
    )
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Unidirectional => {
                f.write_str("its unidirectional marker names the other direction")
            }
            Self::PreprocessorGate { ref model } => {
                write!(
                    f,
                    "the preprocessor gate of {model} did not admit the input"
                )
            }
            Self::UnresolvedReference { ref reference } => {
                write!(f, "the reference {reference} resolves to no resource")
            }
            Self::EmptyReference => f.write_str("the Reference names no resource"),
            Self::NoPlace => f.write_str(
                "the record has no place for what that resource states, such as that there is none, so it is left out and the rest is kept",
            ),
            Self::UnmappedLink { ref reference } => {
                write!(f, "no context mapping maps the resource {reference} links")
            }
            Self::LinkedResource { ref target } => write!(
                f,
                "the resource stands in the linked composition {target}, so no copy is created"
            ),
            Self::Untranslated { ref conceptmap } => {
                write!(
                    f,
                    "{conceptmap} translates its code to no equivalent concept"
                )
            }
            Self::TermMappingMatch {
                match_code,
                ref terminology,
                ref code,
            } => write!(
                f,
                "its TERM_MAPPING `{match_code}` to {code} of {terminology} is no equivalence, \
                 and only `=` maps to a Coding"
            ),
            Self::TermMappingUncarried {
                ref terminology,
                ref code,
            } => write!(
                f,
                "its TERM_MAPPING to {code} of {terminology} has no place in an element \
                 that carries no coding"
            ),
            Self::DefiningCodeUncarried {
                ref terminology,
                ref code,
            } => write!(
                f,
                "its defining_code {code} of {terminology} has no place in a string, \
                 which carries the rubric only"
            ),
            Self::EhrStatusSubject => f.write_str(
                "it writes the subject of the EHR, which the EHR_STATUS holds and no composition does",
            ),
            Self::EventFunctionUncarried { ref code } => write!(
                f,
                "the math_function {code} of its interval event has no place in a Period"
            ),
            Self::NullReasonUncarried => f.write_str(
                "its null_reason names no data-absent-reason code, and the extension has no \
                 place for text",
            ),
        }
    }
}
