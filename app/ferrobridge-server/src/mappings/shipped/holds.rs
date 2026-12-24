// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped templates the CDR does not serve as shipped, and since when.
//!
//! A held template holds back the programs that map over it and nothing
//! else: a request that needs one is answered so that it can be repeated,
//! and every other program runs. No specification governs this: our own
//! design.

use std::collections::BTreeMap;
use std::sync::PoisonError;
use std::sync::RwLock;

use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};

use crate::mappings::Error;

/// What is wrong with a held template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The CDR lacks it, and the server may not store it.
    Missing,
    /// The CDR holds another template under its identifier.
    Differs,
    /// The CDR did not take it.
    Refused,
}

impl Fault {
    /// Returns the fault `error` names, or `None` when it says nothing about
    /// the template: a CDR that is not ready is asked again instead.
    #[must_use]
    pub fn of(error: &Error) -> Option<Self> {
        match error {
            Error::TemplateMissing { .. } => Some(Self::Missing),
            Error::TemplateDiffers { .. } | Error::CdrTemplate { .. } => Some(Self::Differs),
            Error::TemplateNotStored { .. } | Error::TemplateRefused { .. } => Some(Self::Refused),
            Error::TemplateStore { source, .. } if !source.is_retryable() => Some(Self::Refused),
            _ => None,
        }
    }
}

/// One held template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// What is wrong with it.
    pub fault: Fault,
    /// What was found and what to do, for the operator.
    pub detail: String,
    /// When it was first found so.
    pub since: jiff::Timestamp,
}

/// Every held template, by identifier, shared by the lanes and the check that
/// settles them.
#[derive(Debug, Default)]
pub struct Holds {
    /// The templates.
    held: RwLock<BTreeMap<String, Held>>,
}

impl Holds {
    /// Holds `template` for `fault`. Returns whether this is news: a template
    /// that was not held, or was for another reason.
    pub fn hold(&self, template: &str, fault: Fault, detail: String) -> bool {
        let mut held = self.held.write().unwrap_or_else(PoisonError::into_inner);
        let known = held.get(template);
        let news = known.is_none_or(|known| known.fault != fault);
        let since = known.map_or_else(jiff::Timestamp::now, |known| known.since);
        held.insert(
            template.to_owned(),
            Held {
                fault,
                detail,
                since,
            },
        );
        news
    }

    /// Releases `template`. Returns whether it was held.
    pub fn release(&self, template: &str) -> bool {
        self.held
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(template)
            .is_some()
    }

    /// Returns how `template` is held, when it is.
    #[must_use]
    pub fn of(&self, template: &str) -> Option<Held> {
        self.held
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(template)
            .cloned()
    }

    /// Returns every held template, by identifier.
    #[must_use]
    pub fn all(&self) -> BTreeMap<String, Held> {
        self.held
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl HealthIndicator for Holds {
    fn name(&self) -> &'static str {
        "shipped_templates"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let held = self.all();
            if held.is_empty() {
                return Outcome::up();
            }
            Outcome::degraded(
                held.into_values()
                    .map(|held| held.detail)
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        })
    }
}
