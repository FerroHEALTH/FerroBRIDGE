// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which contexts claim one profile, and whether a caller can tell them apart.
//!
//! A context names "the profile being mapped, as specified in the `meta.url` of
//! a FHIR profile instance" (FHIRconnect `context-mappings.adoc`, §profileUrl
//! & templateId), and a resource names no more than its profiles. Several
//! contexts for one profile are allowed: `templateId` "is particularly relevant
//! when several context mappings exist for the same profile or template and the
//! engine would otherwise have to guess" (`engine/rest-api.adoc`). So two are
//! refused where that pin cannot choose, over one template, and where nobody
//! would know to send it, between sets the server ships. The site that writes
//! two of its own over two templates sends it. No specification governs the
//! refusal at the start: our own design.

use std::collections::BTreeMap;
use std::path::Path;

use fhirconnect::model::ast::ContextMappingFile;
use fhirconnect::model::load::MappingSet;

use crate::cdr::versions::succeeds;
use crate::mappings::compile::roots;
use crate::mappings::compile::template_of;

/// How the id of a definition of the openEHR demographic model starts.
const DEMOGRAPHIC: &str = "openEHR-DEMOGRAPHIC-";

/// One context, and what it claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// The context's `metadata.name`.
    context: String,
    /// The shipped set it belongs to; `None` for one of the site's own.
    set: Option<String>,
    /// The template it maps.
    template: String,
}

impl Claim {
    /// Returns the claim of `context` with its profile, when it names both a
    /// profile and a template.
    fn of(context: &ContextMappingFile) -> Option<(String, Self)> {
        let profile = context.context().profile.url.as_ref()?.value().clone();
        let claim = Self {
            context: context.header().name().value().as_str().to_owned(),
            set: shipped_set(context.file()),
            template: template_of(context)?,
        };
        Some((profile, claim))
    }

    /// Names the context for a reader: its name, its set and its template.
    fn describe(&self) -> String {
        match &self.set {
            Some(set) => format!(
                "{} of the shipped set `{set}` (template {})",
                self.context, self.template
            ),
            None => format!("{} (template {})", self.context, self.template),
        }
    }
}

/// Two contexts that claim one profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shared {
    /// The profile both claim.
    profile: String,
    /// The one read first.
    first: Claim,
    /// The one read after it.
    second: Claim,
}

impl Shared {
    /// Whether a caller has no way to choose between the two.
    #[must_use]
    pub fn is_refused(&self) -> bool {
        self.first.template == self.second.template
            || (self.first.set.is_some() && self.second.set.is_some())
    }

    /// Says which contexts share which profile, and what to do.
    #[must_use]
    pub fn explain(&self) -> String {
        let remedy = match (&self.first.set, &self.second.set) {
            (Some(first), Some(second)) if first != second => {
                format!("name one of `{first}` and `{second}` in [mappings] shipped")
            }
            _ if self.is_refused() => {
                String::from("give each a profile of its own, or take one of them out")
            }
            _ => format!(
                "a write that claims it is refused unless it sends the header X-FerroBRIDGE-Template-Id with {} or {}",
                self.first.template, self.second.template
            ),
        };
        format!(
            "{} and {} both map the profile {}, and a resource says no more than its profile: {remedy}",
            self.first.describe(),
            self.second.describe(),
            self.profile
        )
    }
}

/// The contexts read so far, by the profile each claims.
#[derive(Debug, Default)]
pub struct Claims {
    by_profile: BTreeMap<String, Vec<Claim>>,
}

impl Claims {
    /// Files `context`, and returns each earlier one it shares its profile
    /// with.
    pub fn file(&mut self, context: &ContextMappingFile) -> Vec<Shared> {
        let Some((profile, claim)) = Claim::of(context) else {
            return Vec::new();
        };
        let held = self.by_profile.entry(profile.clone()).or_default();
        let shared = held
            .iter()
            .filter(|first| !is_one_party(&first.template, &claim.template))
            .map(|first| Shared {
                profile: profile.clone(),
                first: first.clone(),
                second: claim.clone(),
            })
            .collect();
        held.push(claim);
        shared
    }
}

/// Whether `one` and `other` are two major versions of one demographic definition. The
/// context over the later one serves the resource, and the one over the earlier reads what
/// still stands under it ([`crate::facade::programs::Programs::reader`]), so nobody chooses.
fn is_one_party(one: &str, other: &str) -> bool {
    one.starts_with(DEMOGRAPHIC) && (succeeds(one, other) || succeeds(other, one))
}

/// Returns every pair of root contexts of `sets` that claim one profile.
#[must_use]
pub fn shared(sets: &[MappingSet]) -> Vec<Shared> {
    let mut claims = Claims::default();
    sets.iter()
        .flat_map(roots)
        .flat_map(|context| claims.file(context))
        .collect()
}

/// Logs each pair of `sets` a caller has to choose from with a pin.
pub fn say(sets: &[MappingSet]) {
    for pair in shared(sets).iter().filter(|pair| !pair.is_refused()) {
        tracing::warn!(lane = "facade", "{}", pair.explain());
    }
}

/// Returns the shipped set `file` belongs to: each lies under
/// `shipped/<set>/` ([`crate::mappings::shipped::Shipped::mappings`]).
fn shipped_set(file: &Path) -> Option<String> {
    let mut parts = file.strip_prefix("shipped").ok()?.components();
    let set = parts.next()?.as_os_str().to_str()?.to_owned();
    parts.next().map(|_| set)
}
