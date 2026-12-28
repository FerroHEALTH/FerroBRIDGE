// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The guide's `IF CX.4 IN` identifier registry condition: an `HD` that
//! carries an ISO or UUID universal id has the system of it, and any other
//! assigning authority is searched as an identifier `NamingSystem` on the
//! terminology server, whose `uri` unique id becomes the system.
//!
//! A code system the message names by a short name or an OID (CWE.3, HL7
//! table 0396) is searched there as a `codesystem` one. The guide's row says
//! that "the vocabulary table will give the actual uri" and names no table.

use std::collections::BTreeMap;

use fhir_types::codec::Value;

use crate::map::maps::Row;
use crate::map::run::datum::Datum;
use crate::map::run::write::resolve_path;
use crate::map::run::{Base, Lookup, Pending, Run, Scope};
use crate::map::terminology::{Contradicted, Registry, Terminology};
use crate::map::{MapError, Outcome, RowRef};
use crate::parse::Location;
use crate::parse::authority::Authority;

impl<'a> Run<'a> {
    /// Runs a row gated by the identifier registry over the valued `HD`
    /// `datum`.
    ///
    /// An `HD` with a universal id that has a URI ([`Authority::uri`]) names its
    /// system itself: alone, the row applies as written. With a namespace id
    /// beside it the write waits for the registry, which can hold both for one
    /// system ([`Run::register`]). Any other `HD` names its assigning authority
    /// by the namespace id, else the universal id, and waits too. A universal id beside
    /// the name that has no URI is asked for as well, so it can contradict the name.
    ///
    /// # Errors
    ///
    /// Returns what [`Run::apply`] returns for a universal id.
    pub(super) fn registry(
        &mut self,
        scope: &Scope<'a>,
        row: &Row,
        reference: &RowRef,
        datum: Datum<'a>,
        base: &Base,
    ) -> Result<(), MapError> {
        let text = |position: usize| datum.at(&[position]).text().filter(|text| !text.is_empty());
        let uri = Authority::of(text).and_then(|authority| authority.uri());
        if uri.is_some() && text(1).is_none() {
            return self.apply(scope, row, reference, datum, 0, base);
        }
        // NOTE: HL7 v2.5 §2.A.33: HD.1 names the same entity as HD.2 and HD.3 when all are valued.
        let universal = uri.zip(text(2)).map(|(uri, id)| (uri, String::from(id)));
        let untyped = text(1).and(text(2)).filter(|_| universal.is_none());
        let untyped = untyped.map(String::from);
        let Some(authority) = text(1).or_else(|| text(2)).map(String::from) else {
            return Ok(());
        };
        let Some((instance, steps)) = self.target(scope, row, reference) else {
            return Ok(());
        };
        if steps.iter().any(|step| step.reference.is_some()) {
            self.outcomes.push(Outcome::UnsupportedShape {
                at: scope.at.clone(),
                row: reference.clone(),
            });
            return Ok(());
        }
        let Some(leaf) = self.leaf(base, (instance, steps), &scope.at, reference) else {
            return Ok(());
        };
        let lookup = self.lookups.len();
        self.lookups.push(Lookup {
            registry: Registry::Identifier,
            name: authority,
            at: scope.at.clone(),
            row: reference.clone(),
            answer: universal.as_ref().map(|(uri, _)| uri.clone()),
            universal,
            untyped,
        });
        self.write(
            &leaf,
            Pending::Registry { lookup },
            &scope.at,
            reference,
            false,
        );
        Ok(())
    }

    /// Whether `leaf` is the `system` of a `Coding` or a `Quantity`, the URI
    /// that names a code system
    /// (<https://hl7.org/fhir/R4/datatypes.html#Coding>).
    pub(super) fn names_code_system(&self, leaf: &Base) -> bool {
        let Some((last, parents)) = leaf.slots.split_last() else {
            return false;
        };
        if &*last.name != "system" {
            return false;
        }
        let Some(resource) = self.resources.get(leaf.resource) else {
            return false;
        };
        let names: Vec<&str> = parents.iter().map(|slot| &*slot.name).collect();
        resolve_path(&resource.type_name, &names).is_ok_and(|parent| {
            matches!(
                parent.resolved.location(),
                fhirconnect::tree::element::Location::Complex(schema)
                    if matches!(schema.name, "Coding" | "Quantity")
            )
        })
    }

    /// Writes the code system the message names `sent` at `leaf`: a URI as it
    /// is, and a short name or an OID as what the registry holds for it.
    ///
    /// A name the registry does not settle stays as the sender wrote it, so
    /// no address is guessed. No specification governs that: our own design.
    pub(super) fn code_system(
        &mut self,
        sent: &str,
        leaf: &Base,
        at: &Location,
        reference: &RowRef,
    ) {
        let written = || Value::String(sent.to_owned());
        if sent.contains(':') {
            self.write(leaf, Pending::Ready(written()), at, reference, false);
            return;
        }
        let lookup = self.lookups.len();
        self.lookups.push(Lookup {
            registry: Registry::CodeSystem,
            name: sent.to_owned(),
            at: at.clone(),
            row: reference.clone(),
            answer: Some(sent.to_owned()),
            universal: None,
            untyped: None,
        });
        self.write(leaf, Pending::Registry { lookup }, at, reference, false);
    }

    /// Resolves every assigning authority and every code system the walk
    /// recorded, each once, and returns how many registry searches it sent.
    ///
    /// A name `terminology` resolved within its max age takes the held
    /// answer; any other is searched on the server, and the answer is held
    /// ([`Terminology`]).
    ///
    /// One `NamingSystem` answers the name with its `uri`. For an assigning
    /// authority none is [`Outcome::Unregistered`] and more than one
    /// [`Outcome::RegistryAmbiguous`], and either leaves the system
    /// unwritten. An authority with a universal id has the system of that id,
    /// whatever its name is registered for, which is
    /// [`Outcome::AuthorityContradicted`] when it is another; only when the
    /// registry holds the name and the id for one system is it that one.
    /// A universal id without a URI leaves the system to the name, unless the registry
    /// holds the id for another one: then it is [`Outcome::RegistryAmbiguous`].
    /// For a code system both are
    /// [`Outcome::CodeSystemUnresolved`], and the system stays as it was
    /// sent. With no terminology server each is [`Outcome::NoTerminology`].
    ///
    /// # Errors
    ///
    /// Returns [`MapError::Registry`] when the server refuses a search or
    /// cannot be reached.
    pub(in crate::map) async fn register(
        &mut self,
        terminology: Option<&Terminology>,
    ) -> Result<usize, MapError> {
        let Some(terminology) = terminology else {
            let unanswered: Vec<Outcome> = self
                .lookups
                .iter()
                .filter(|lookup| lookup.universal.is_none())
                .map(|lookup| Outcome::NoTerminology {
                    at: lookup.at.clone(),
                    row: lookup.row.clone(),
                })
                .collect();
            self.outcomes.extend(unanswered);
            return Ok(0);
        };
        let mut answered: BTreeMap<(Registry, String), Vec<String>> = BTreeMap::new();
        let mut searches = 0usize;
        for lookup in &self.lookups {
            let id = lookup.universal.as_ref().map(|(_, id)| id);
            let id = id.or(lookup.untyped.as_ref());
            for name in core::iter::once(&lookup.name).chain(id) {
                let key = (lookup.registry, name.clone());
                if answered.contains_key(&key) {
                    continue;
                }
                let (systems, sent) =
                    terminology
                        .systems(lookup.registry, name)
                        .await
                        .map_err(|source| MapError::Registry {
                            authority: name.clone(),
                            source: Box::new(source),
                        })?;
                searches = searches.saturating_add(usize::from(sent));
                answered.insert(key, systems);
            }
        }
        let mut outcomes = Vec::new();
        for lookup in &mut self.lookups {
            let held = |name: &String| {
                answered
                    .get(&(lookup.registry, name.clone()))
                    .map_or_default(Vec::as_slice)
            };
            let systems = held(&lookup.name);
            if let Some((uri, id)) = &lookup.universal {
                let [system] = systems else {
                    continue;
                };
                let of_id = held(id);
                if of_id == systems {
                    lookup.answer = Some(system.clone());
                } else if system != uri {
                    outcomes.push(Outcome::AuthorityContradicted {
                        at: lookup.at.clone(),
                        names: Contradicted {
                            name: lookup.name.clone(),
                            registered: system.clone(),
                            id: id.clone(),
                            uri: uri.clone(),
                            systems: of_id.to_vec(),
                        },
                    });
                }
            } else if let [system] = systems {
                let of_id = lookup.untyped.as_ref().map_or_default(held);
                if of_id.is_empty() || of_id.contains(system) {
                    lookup.answer = Some(system.clone());
                } else {
                    let both = [systems, of_id].concat();
                    outcomes.push(unsettled(lookup, &both));
                }
            } else {
                outcomes.push(unsettled(lookup, systems));
            }
        }
        self.outcomes.extend(outcomes);
        Ok(searches)
    }
}

/// Returns the outcome of `lookup`, which the registry holds under `systems`,
/// none or several.
fn unsettled(lookup: &Lookup, systems: &[String]) -> Outcome {
    let at = lookup.at.clone();
    let row = lookup.row.clone();
    match (lookup.registry, systems) {
        (Registry::CodeSystem, _) => Outcome::CodeSystemUnresolved {
            at,
            row,
            system: lookup.name.clone(),
            systems: systems.to_vec(),
        },
        (Registry::Identifier, []) => Outcome::Unregistered {
            at,
            row,
            authority: lookup.name.clone(),
        },
        (Registry::Identifier, _) => Outcome::RegistryAmbiguous {
            at,
            row,
            authority: lookup.name.clone(),
            systems: systems.to_vec(),
        },
    }
}
