// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who is the author of a report or an allergy once a message that states no author changes it.
//!
//! The composer is "the person primarily responsible for the content of the Composition"
//! (openEHR RM EHR IM, `COMPOSITION.composer`), and each version has its own. So nobody stays
//! the author of a value they did not report: the new version has the composer the message
//! gives it, marked as filled in, and the version before keeps the one it has. That the
//! system which sent the message can be it is our own design.

use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::audit::keep_composer;

use super::Refused;
use super::binding::{canonical_of, strict_read};
use super::files::brings_a_value;
use super::observers;
use super::standing::is_by_its_system;

/// The attribute that says who wrote a composition.
const COMPOSER: &str = "composer";

/// Returns `next`, the version a message makes after `before`, with the composer of `said`,
/// what the message alone says, when that message brings a result `before` does not have and
/// states no author of it. Each result that says what it said keeps its own observer
/// ([`observers::kept`]).
///
/// Who only ordered the test takes the place of a stated author, and of nobody else.
///
/// # Errors
///
/// Returns the refusal of a composition that does not read back.
pub(super) fn authored(
    before: &CanonicalComposition,
    next: CanonicalComposition,
    said: &CanonicalComposition,
) -> Result<CanonicalComposition, Refused> {
    let next = observers::kept(before, next, said)?;
    let is_replaced = !before.has_no_stated_composer() || is_by_its_system(said.value());
    if !said.has_no_stated_composer() || !is_replaced {
        return Ok(next);
    }
    // What stands was read from the repository, so the next version is compared as it reads there.
    let read = canonical_of(&strict_read(&next)?, said)?;
    if !brings_a_value(before.value(), read.value()) {
        return Ok(next);
    }
    Ok(by_who_says_it(next, said))
}

/// Returns `next`, the version a message makes of an allergy that says something else, with the
/// composer of `said`, what the message alone says.
///
/// Whoever recorded the allergy before did not say what it says now.
pub(super) fn by_who_says_it(
    next: CanonicalComposition,
    said: &CanonicalComposition,
) -> CanonicalComposition {
    let Some(composer) = said.value().get(COMPOSER) else {
        return next;
    };
    let mut value = next.value().clone();
    if let Some(members) = value.as_object_mut() {
        members.insert(String::from(COMPOSER), composer.clone());
    }
    keep_composer(said.value(), said.value(), &mut value);
    CanonicalComposition::new(value, next.template_id(), next.generation())
}
