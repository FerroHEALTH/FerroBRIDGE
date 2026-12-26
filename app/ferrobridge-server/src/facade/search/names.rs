// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The names a record may keep a code system under that a search names by its
//! address.
//!
//! A read gives a code the address of its code system
//! ([`Session::address`]), so a search by that address looks for the code
//! under every name the read would have answered with it. No specification
//! governs how a name of a record is found by its address: our own design.

use std::collections::{BTreeMap, BTreeSet};

use eehrxf::terminology::TerminologyError;
use eehrxf::terminology::system::OPENEHR_NAMES;
use fhir_search::token::System;

use crate::facade::outcome::{Issue, IssueType};
use crate::facade::search::Declared;
use crate::facade::search::criteria::{Criteria, Test};
use crate::facade::search::declaration::Parameter;
use crate::terminology::Session;

/// The names the terminology server registers for the code systems of one
/// search.
#[derive(Debug, Default)]
pub struct Names {
    /// The registered names of each address asked for.
    registered: BTreeMap<String, Vec<String>>,
    /// Each parameter with an address it was searched by alone, for want of a
    /// terminology server to ask.
    alone: BTreeSet<(String, String)>,
}

impl Names {
    /// Asks the terminology server of `session` for the names of every code
    /// system `criteria` names on a parameter `declarations` read a code
    /// system of.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a search the server did not answer, so a record
    /// is never left out without a word.
    pub(crate) async fn ask(
        session: &Session<'_>,
        declarations: &[Declared],
        criteria: &Criteria,
    ) -> Result<Self, TerminologyError> {
        let mut names = Self::default();
        for filter in &criteria.filters {
            let Test::Token(tokens) = &filter.test else {
                continue;
            };
            let asked: Vec<&Parameter> = declarations
                .iter()
                .filter_map(|declared| declared.parameters().get(&filter.name))
                .filter(|parameter| {
                    parameter.fixed().is_none() && parameter.system_path("n").is_some()
                })
                .collect();
            if asked.is_empty() {
                continue;
            }
            for token in tokens {
                let System::Is(uri) = token.system() else {
                    continue;
                };
                if names.registered.contains_key(uri) {
                    continue;
                }
                match session.names_of(uri).await? {
                    Some(registered) => {
                        names.registered.insert(uri.to_owned(), registered);
                    }
                    None if asked
                        .iter()
                        .any(|parameter| names.of(uri, parameter).len() == 1) =>
                    {
                        names.alone.insert((filter.name.clone(), uri.to_owned()));
                    }
                    None => {}
                }
            }
        }
        Ok(names)
    }

    /// Returns every terminology id a record may keep a code of `uri` under:
    /// the address itself, the name the declaration of `parameter` gives, the
    /// name openEHR gives the system ([`OPENEHR_NAMES`]) and those the
    /// terminology server registers, each once.
    pub(super) fn of<'a>(&'a self, uri: &'a str, parameter: &'a Parameter) -> Vec<&'a str> {
        let mut names = vec![uri];
        let declared = parameter.systems().get(uri).map(String::as_str);
        let published = OPENEHR_NAMES
            .iter()
            .filter(|(_, address)| *address == uri)
            .map(|(name, _)| *name);
        let registered = self.registered.get(uri).into_iter().flatten();
        for name in declared
            .into_iter()
            .chain(published)
            .chain(registered.map(String::as_str))
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    /// Returns one warning for each code system searched by its address alone.
    // NOTE: FHIR R4 search.html §3.1.1.3: a searchset may include an OperationOutcome "that
    // contains additional hints and warnings about the search process".
    pub(crate) fn issues(&self) -> impl Iterator<Item = Issue> + '_ {
        self.alone.iter().map(|(name, uri)| {
            Issue::warning(IssueType::NotSupported)
                .diagnosing(format!(
                    "the code system {uri} was searched by its address alone: no terminology server is configured to say which names a record may keep it under"
                ))
                .at(name.clone())
        })
    }
}
