// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Selecting the compiled program one request runs.
//!
//! A FHIR instance names the profiles it claims in `meta.profile`, a list of
//! canonical URLs that may each carry a version after a `|`
//! (<https://hl7.org/fhir/R4/resource.html#Meta>,
//! <https://hl7.org/fhir/R4/references.html#canonical>), so the FHIR side
//! selects by set membership. The openEHR side selects by the template
//! identifier a composition names. When several programs answer, the caller
//! pins the choice with a template identifier, and an unpinned ambiguity is a
//! refusal that names the candidates. FHIRconnect fixes no selection rule, so
//! everything but the two identifiers read here is FerroBRIDGE's own design.

use std::sync::Arc;

use crate::resolve::program::Program;
use crate::resolve::program::binding::TemplateId;

/// Why no single program answers a selection.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SelectError {
    /// No compiled program claims the profile or the template.
    #[error("no compiled program answers {wanted}")]
    NoMatch {
        /// What was asked for.
        wanted: String,
    },
    /// More than one program answers and nothing pins the choice.
    #[error("{} programs answer {wanted}: {}", candidates.len(), candidates.join(", "))]
    Ambiguous {
        /// What was asked for.
        wanted: String,
        /// The context name and template of each candidate.
        candidates: Vec<String>,
    },
    /// Every program claiming the profile pins another version.
    #[error(
        "no compiled program answers {wanted}; {} claim a profile with another version: {}",
        mismatches.len(),
        mismatches.join(", ")
    )]
    ProfileVersion {
        /// What was asked for.
        wanted: String,
        /// One line per program that claims the profile under another
        /// version, in program order.
        mismatches: Vec<String>,
    },
}

impl SelectError {
    /// Returns the refusal of `wanted`, which each of `programs` answers.
    pub(crate) fn ambiguous(wanted: String, programs: &[&Program]) -> Self {
        Self::Ambiguous {
            wanted,
            candidates: programs.iter().map(|program| describe(program)).collect(),
        }
    }
}

/// Returns the program whose profile the instance claims, pinned by template
/// when `template` names one.
///
/// `claimed` is the instance's `meta.profile`, each entry a canonical URL with
/// an optional `|version`. The `templateId` parameter of the FHIRconnect
/// operations is what pins the choice when several contexts map one profile.
///
/// # Errors
///
/// Returns [`SelectError::NoMatch`] when no program claims one of the
/// profiles, [`SelectError::Ambiguous`] when more than one does, and
/// [`SelectError::ProfileVersion`], naming every program that claims the
/// profile under another version, when that is why nothing matched.
pub fn select_by_profile<'a>(
    programs: &'a [Arc<Program>],
    claimed: &[String],
    template: Option<&TemplateId>,
) -> Result<&'a Arc<Program>, SelectError> {
    let wanted = format!("the profiles [{}]", claimed.join(", "));
    let mut found: Vec<&'a Arc<Program>> = Vec::new();
    let mut mismatches: Vec<String> = Vec::new();
    for program in programs {
        let url = program.profile().url().as_str();
        let Some(entry) = claimed.iter().find(|entry| profile_url(entry) == url) else {
            continue;
        };
        if let (Some(claimed_version), Some(pinned)) = (
            profile_version(entry),
            program.profile().version().version(),
        ) && claimed_version != pinned
        {
            mismatches.push(format!(
                "the instance claims `{claimed_version}` where {} pins `{pinned}`",
                program.context()
            ));
            continue;
        }
        found.push(program);
    }
    narrow(found, template, wanted).map_err(|error| match error {
        SelectError::NoMatch { wanted } if !mismatches.is_empty() => {
            SelectError::ProfileVersion { wanted, mismatches }
        }
        error => error,
    })
}

/// Returns every program compiled against the template a composition names, by the name of its
/// context, so the order in which they were loaded decides nothing.
///
/// Of several, one whose resources another creates in its own run
/// ([`Program::creates_every`]) is left out: the enclosing one gives the
/// whole.
///
/// # Errors
///
/// Returns [`SelectError::NoMatch`] when no program was compiled against the
/// template.
pub fn every_by_template<'a>(
    programs: &'a [Arc<Program>],
    template: &TemplateId,
) -> Result<Vec<&'a Arc<Program>>, SelectError> {
    let mut found: Vec<&'a Arc<Program>> = programs
        .iter()
        .filter(|program| program.template().id() == template)
        .filter(|program| !programs.iter().any(|whole| whole.creates_every(program)))
        .collect();
    if found.is_empty() {
        return Err(SelectError::NoMatch {
            wanted: of_template(template),
        });
    }
    found.sort_by(|one, other| one.context().as_str().cmp(other.context().as_str()));
    Ok(found)
}

/// Returns the one program compiled against the template a composition names.
///
/// # Errors
///
/// Returns [`SelectError::NoMatch`] when no program was compiled against the
/// template and [`SelectError::Ambiguous`] when [`every_by_template`] gives more than one.
pub fn select_by_template<'a>(
    programs: &'a [Arc<Program>],
    template: &TemplateId,
) -> Result<&'a Arc<Program>, SelectError> {
    let found = every_by_template(programs, template)?;
    narrow(found, None, of_template(template))
}

/// Names what a selection by `template` asks for.
fn of_template(template: &TemplateId) -> String {
    format!("the template `{template}`")
}

/// Narrows a candidate set to one program, with the template as the pin.
fn narrow<'a>(
    found: Vec<&'a Arc<Program>>,
    template: Option<&TemplateId>,
    wanted: String,
) -> Result<&'a Arc<Program>, SelectError> {
    let narrowed: Vec<&'a Arc<Program>> = match template {
        Some(pin) => found
            .into_iter()
            .filter(|program| program.template().id() == pin)
            .collect(),
        None => found,
    };
    match *narrowed.as_slice() {
        [only] => Ok(only),
        [] => Err(SelectError::NoMatch { wanted }),
        _ => Err(SelectError::Ambiguous {
            wanted,
            candidates: narrowed.iter().map(|program| describe(program)).collect(),
        }),
    }
}

/// Names one candidate program for a refusal.
fn describe(program: &Program) -> String {
    format!("{} ({})", program.context(), program.template().id())
}

/// Returns the URL half of a canonical reference.
fn profile_url(canonical: &str) -> &str {
    canonical.split('|').next().unwrap_or(canonical)
}

/// Returns the version half of a canonical reference, when it carries one.
fn profile_version(canonical: &str) -> Option<&str> {
    let mut parts = canonical.splitn(2, '|');
    let _url = parts.next();
    parts.next().filter(|version| !version.is_empty())
}
