// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The resolution of `[mappings]` into the mapping-set paths.
//!
//! No specification governs the configuration: our own design.

use crate::config::Config;
use crate::config::MappingSettings;
use crate::config::Settings;
use crate::config::error::Error;
use crate::mappings::shipped::Shipped;
use crate::mappings::shipped::omop::OmoclSet;

/// Returns the mapping-set paths `mappings` names, when it names both.
///
/// A set with no `templates` resolves to `None` here and is carried by
/// [`Settings::mapping_directory`] alone: the facade and the two operations
/// then take their templates from the CDR at boot. A `templates` with no
/// `directory` names nothing to compile.
///
/// # Errors
///
/// Returns [`Error::Missing`] when `templates` is set and `directory` is not.
///
/// [`Settings::mapping_directory`]: crate::config::Settings::mapping_directory
pub(in crate::config) fn resolve(config: &Config) -> Result<Option<MappingSettings>, Error> {
    let mappings = &config.mappings;
    match (mappings.directory.as_ref(), mappings.templates.as_ref()) {
        (Some(directory), Some(templates)) => Ok(Some(MappingSettings {
            directory: directory.clone(),
            templates: templates.clone(),
        })),
        (None, Some(_)) => Err(Error::Missing {
            key: String::from("mappings.directory"),
        }),
        _ => Ok(None),
    }
}

/// Returns the shipped sets `config` runs: the ones it names, and with the HL7
/// v2 face on and no mapping named, the sets for its messages.
///
/// # Errors
///
/// Returns the refusal of [`shipped`], and [`Error::ShippedProfile`] for two sets
/// that map one profile, so `config check` says it before a start does.
pub(in crate::config) fn sets(config: &Config) -> Result<Vec<Shipped>, Error> {
    let mappings = &config.mappings;
    if config.hl7v2.enabled && mappings.shipped.is_empty() && mappings.directory.is_none() {
        return Ok(crate::mappings::shipped::messages::sets().collect());
    }
    let sets = shipped(
        &mappings.shipped,
        config.cdr.as_ref().is_some_and(|cdr| cdr.demographic),
    )?;
    if sets.len() > 1 {
        let read = crate::mappings::shipped::load(&sets).map_err(|source| Error::ShippedLoad {
            source: Box::new(source),
        })?;
        if let Some(clash) = crate::mappings::claims::shared(&read)
            .iter()
            .find(|pair| pair.is_refused())
        {
            return Err(Error::ShippedProfile {
                clash: clash.explain(),
            });
        }
    }
    Ok(sets)
}

/// Returns the shipped sets called `names`, in the order written, with their
/// party contexts when `demographic`, `[cdr] demographic`, is on.
///
/// # Errors
///
/// Returns [`Error::ShippedSet`] for a name the server ships no set under and
/// for a name written twice.
pub(crate) fn shipped(names: &[String], demographic: bool) -> Result<Vec<Shipped>, Error> {
    let mut sets = Vec::with_capacity(names.len());
    for name in names {
        let refused = |reason| Error::ShippedSet {
            name: name.clone(),
            reason,
            known: Shipped::all()
                .map(Shipped::name)
                .collect::<Vec<_>>()
                .join(", "),
        };
        let set = Shipped::named(name)
            .ok_or_else(|| refused("which is no set it ships"))?
            .with_parties(demographic);
        if sets.contains(&set) {
            return Err(refused("which it already names"));
        }
        sets.push(set);
    }
    Ok(sets)
}

/// Returns the shipped OMOCL sets `config` runs, in the order written: the ones
/// it names, and the published library when a load from the CDR is set up and
/// no OMOCL file is named.
///
/// # Errors
///
/// Returns [`Error::ShippedOmocl`] for a name the server ships no set under and
/// for a name written twice.
pub(in crate::config) fn omocl_sets(config: &Config) -> Result<Vec<OmoclSet>, Error> {
    let mappings = &config.mappings;
    let Some(names) = mappings.shipped_omocl.as_ref() else {
        let loads = config.omop_incremental.enabled
            || config.etl.as_ref().is_some_and(|etl| !etl.aql.is_empty());
        return Ok(if loads && mappings.omocl.is_none() {
            vec![OmoclSet::Library]
        } else {
            Vec::new()
        });
    };
    let mut sets = Vec::with_capacity(names.len());
    for name in names {
        let refused = |reason| Error::ShippedOmocl {
            name: name.clone(),
            reason,
            known: OmoclSet::ALL.map(OmoclSet::name).join(", "),
        };
        let set = OmoclSet::named(name).ok_or_else(|| refused("which is no set it ships"))?;
        if sets.contains(&set) {
            return Err(refused("which it already names"));
        }
        sets.push(set);
    }
    Ok(sets)
}

impl Settings {
    /// Whether this deployment runs a FHIRconnect set: one the server ships
    /// or the site's own.
    #[must_use]
    pub fn maps_fhir(&self) -> bool {
        self.mapping_directory.is_some() || !self.shipped.is_empty()
    }
}
