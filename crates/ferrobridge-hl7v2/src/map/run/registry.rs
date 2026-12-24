// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The guide's `IF CX.4 IN` identifier registry condition: an `HD` that
//! carries a universal id is written by the `HD` to `uri` map, and any other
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
use crate::map::terminology::{Registry, Terminology};
use crate::map::{MapError, Outcome, RowRef};
use crate::parse::Location;

/// The universal id types the `HD` to `uri` map writes as a URN
/// (`datatype-hd-to-uri`, HD.2 under `HD-3 = "ISO"` and `"UUID"`).
const UNIVERSAL_TYPES: [&str; 2] = ["ISO", "UUID"];

impl<'a> Run<'a> {
    /// Runs a row gated by the identifier registry over the valued `HD`
    /// `datum`.
    ///
    /// An `HD` with no namespace id and a universal id of a type in
    /// [`UNIVERSAL_TYPES`] names its system itself, so the row applies as
    /// written. Any other `HD` names its assigning authority by the
    /// namespace id, else the universal id, and the write waits for the
    /// registry search ([`Run::register`]).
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
        let universal = text(1).is_none()
            && text(2).is_some()
            && text(3).is_some_and(|kind| UNIVERSAL_TYPES.contains(&kind));
        if universal {
            return self.apply(scope, row, reference, datum, 0, base);
        }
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
        let Some(base) = self.instance(base, instance, &scope.at, reference) else {
            return Ok(());
        };
        let Some(slots) = self.slots(&base, steps, 0, &scope.at, reference) else {
            return Ok(());
        };
        let leaf = Base {
            resource: base.resource,
            slots,
        };
        let lookup = self.lookups.len();
        self.lookups.push(Lookup {
            registry: Registry::Identifier,
            name: authority,
            at: scope.at.clone(),
            row: reference.clone(),
            answer: None,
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
                parent.location(),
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
    /// unwritten. For a code system both are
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
            let key = (lookup.registry, lookup.name.clone());
            if answered.contains_key(&key) {
                continue;
            }
            let (systems, searched) = terminology
                .systems(lookup.registry, &lookup.name)
                .await
                .map_err(|source| MapError::Registry {
                    authority: lookup.name.clone(),
                    source: Box::new(source),
                })?;
            searches = searches.saturating_add(usize::from(searched));
            answered.insert(key, systems);
        }
        let mut outcomes = Vec::new();
        for lookup in &mut self.lookups {
            let systems = answered
                .get(&(lookup.registry, lookup.name.clone()))
                .map_or_default(Vec::as_slice);
            if let [system] = systems {
                lookup.answer = Some(system.clone());
            } else {
                outcomes.push(unsettled(lookup, systems));
            }
        }
        self.outcomes.extend(outcomes);
        Ok(searches)
    }
}

/// Returns the outcome of `lookup`, whose name the registry holds under
/// `systems`, none or several.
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
