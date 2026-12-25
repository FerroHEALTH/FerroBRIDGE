// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The R4 maps of the HL7 FHIR to OMOP guide 2.0.0 and its logical models,
//! read from the patched copy `[mappings] fhir_omop` names, and the maps each
//! resource type runs through (`docs/architecture.md` §5.6).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fhir_types::codec::Value;

use crate::etl::fhir_omop::systems::Evidence;
use crate::structuremap::engine::Engine;
use crate::structuremap::engine::vocabulary::Systems;
use crate::structuremap::model::{Known, LogicalError};
use crate::structuremap::parse::{ParseError, parse};
use crate::structuremap::syntax::{InputMode, ModelMode, StructureMap};

/// Each resource type the guide maps and the files of the maps it runs
/// through, in the order they run.
///
/// An `Observation` runs through all four of its maps, as `RecordSetMapV4`
/// sends each entry through each map it imports; the conditions of each map
/// pick the observations it writes. `RecordSetMapV4` itself is not run
/// (#2914), and `ObservationV4`, which it does not import, reads the
/// observations of the other categories.
const ROUTES: [(&str, &str); 11] = [
    ("Patient", "PersonMapV4.fml"),
    ("Condition", "ConditionMapV4.fml"),
    ("Encounter", "EncounterVisitV4.fml"),
    ("Procedure", "ProcedureV4.fml"),
    ("Immunization", "ImmunizationMapV4.fml"),
    ("MedicationStatement", "medicationV4.fml"),
    ("AllergyIntolerance", "AllergyV4.fml"),
    ("Observation", "MeasurementV4.fml"),
    ("Observation", "SimpleVitalSignsMapV4.fml"),
    ("Observation", "BloodPressureVitalSignsMapV4.fml"),
    ("Observation", "ObservationV4.fml"),
];

/// The guide's own resource, which names its package and version.
const GUIDE: &str = "ImplementationGuide-hl7.fhir.uv.omop.json";

/// The file prefix of the guide's logical models.
const MODELS: &str = "StructureDefinition-";

/// The file prefix of the guide's maps of codes.
const CODE_MAPS: &str = "ConceptMap-";

/// The guide's logical model that collects the rows of several tables.
const RECORD_SET: &str = "http://hl7.org/fhir/uv/omop/StructureDefinition/RecordSet";

/// A guide that does not load.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GuideError {
    /// A file or the directory could not be read.
    #[error("{path} could not be read")]
    Read {
        /// The file or directory.
        path: PathBuf,
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// The guide's own resource names no package or version.
    #[error("{path} names no package and version")]
    Version {
        /// The file.
        path: PathBuf,
    },
    /// A file of the guide is no JSON.
    #[error("{path} is no JSON")]
    Json {
        /// The file.
        path: PathBuf,
        /// What the parser reported.
        #[source]
        source: serde_json::Error,
    },
    /// A logical model is refused.
    #[error("{path} is no logical model the engine reads")]
    Model {
        /// The file.
        path: PathBuf,
        /// Why.
        #[source]
        source: LogicalError,
    },
    /// A map does not parse.
    #[error("{path} does not parse")]
    Map {
        /// The file.
        path: PathBuf,
        /// Where and why.
        #[source]
        source: ParseError,
    },
    /// A map names no target the route can write.
    #[error("{path} names no target logical model of the guide")]
    Target {
        /// The file.
        path: PathBuf,
    },
}

/// One map a resource type runs through.
#[derive(Debug, Clone)]
pub struct Route {
    /// The map's canonical URL.
    pub url: String,
    /// The map's name, which names the rows it writes.
    pub name: String,
    /// The type the map's first group writes, as the map names it.
    pub target: String,
    /// The CDM table the target is a row of; `None` for a `RecordSet`,
    /// whose members are the tables.
    pub table: Option<String>,
}

/// The guide, loaded: the engine over its R4 maps and logical models, and
/// the maps each resource type runs through.
#[derive(Debug)]
pub struct Guide {
    engine: Engine,
    routes: BTreeMap<&'static str, Vec<Route>>,
    version: String,
    evidence: Evidence,
    systems: Systems,
}

impl Guide {
    /// Loads the guide's patched copy at `directory`: its version, every logical
    /// model (`StructureDefinition-*.json`), the R4 map of each route, and what
    /// its `ConceptMap`s say of a code system. No code system is read as a
    /// vocabulary until [`Guide::reading`] says which.
    ///
    /// # Errors
    ///
    /// Returns [`GuideError`] naming the file that does not read, parse or
    /// load.
    pub fn load(directory: &Path) -> Result<Self, GuideError> {
        let read = |path: &Path| {
            std::fs::read_to_string(path).map_err(|source| GuideError::Read {
                path: path.to_path_buf(),
                source,
            })
        };
        let json = |path: &Path| -> Result<serde_json::Value, GuideError> {
            serde_json::from_str(&read(path)?).map_err(|source| GuideError::Json {
                path: path.to_path_buf(),
                source,
            })
        };
        let path = directory.join(GUIDE);
        let version = version_of(&json(&path)?).ok_or(GuideError::Version { path })?;
        let mut known = Known::default();
        let entries = std::fs::read_dir(directory).map_err(|source| GuideError::Read {
            path: directory.to_path_buf(),
            source,
        })?;
        let (mut models, mut evidence) = (Vec::new(), Evidence::default());
        for entry in entries {
            let path = entry
                .map_err(|source| GuideError::Read {
                    path: directory.to_path_buf(),
                    source,
                })?
                .path();
            let resource = path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
            let named = |prefix: &str| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| resource && name.starts_with(prefix))
            };
            if named(CODE_MAPS) {
                evidence.add(&json(&path)?);
            } else if named(MODELS) {
                models.push(path);
            }
        }
        models.sort();
        for path in models {
            let definition = json(&path)?;
            known
                .logical
                .add(&Value::from_serde_json(definition))
                .map_err(|source| GuideError::Model { path, source })?;
        }
        let mut maps = Vec::new();
        let mut routes: BTreeMap<&'static str, Vec<Route>> = BTreeMap::new();
        for (resource, file) in ROUTES {
            let path = directory.join(file);
            let map = parse(&read(&path)?).map_err(|source| GuideError::Map {
                path: path.clone(),
                source,
            })?;
            let route = route_of(&map).ok_or(GuideError::Target { path })?;
            routes.entry(resource).or_default().push(route);
            maps.push(map);
        }
        Ok(Self {
            engine: Engine::new(maps, known).with_vocabulary(Systems::default()),
            routes,
            version,
            evidence,
            systems: Systems::default(),
        })
    }

    /// Returns the guide reading a code system as the vocabularies `systems`
    /// names.
    #[must_use]
    pub fn reading(mut self, systems: Systems) -> Self {
        self.engine = self.engine.with_vocabulary(systems.clone());
        self.systems = systems;
        self
    }

    /// Returns what the guide's `ConceptMap`s say of a code system.
    #[must_use]
    pub const fn evidence(&self) -> &Evidence {
        &self.evidence
    }

    /// Returns the vocabularies each code system is read as.
    #[must_use]
    pub const fn systems(&self) -> &Systems {
        &self.systems
    }

    /// Returns the engine the maps run on.
    #[must_use]
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Returns the guide's package and version, as `hl7.fhir.uv.omop 2.0.0`.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Returns the maps a resource of type `kind` runs through, empty when
    /// the guide maps no such resource.
    #[must_use]
    pub fn routes(&self, kind: &str) -> &[Route] {
        self.routes.get(kind).map_or(&[], Vec::as_slice)
    }
}

/// Returns the package and the version `guide`, an `ImplementationGuide`, names.
fn version_of(guide: &serde_json::Value) -> Option<String> {
    let text = |name: &str| guide.get(name).and_then(serde_json::Value::as_str);
    Some(format!("{} {}", text("packageId")?, text("version")?))
}

/// Returns the route of `map`: the type its first group writes and the
/// table that type is a row of.
fn route_of(map: &StructureMap) -> Option<Route> {
    let target = map
        .groups
        .first()?
        .parameters
        .iter()
        .find(|parameter| parameter.mode == InputMode::Target)?
        .type_name
        .clone()?;
    // NOTE: FHIR R5 §7.8.0.4; a type is named by its `uses` alias or, with
    // none, by the definition's name, which the guide's URLs end in.
    let url = map
        .uses
        .iter()
        .filter(|uses| uses.mode == ModelMode::Target)
        .find(|uses| {
            uses.alias.as_deref() == Some(target.as_str())
                || uses.url.rsplit('/').next() == Some(target.as_str())
        })?
        .url
        .clone();
    let table = if url == RECORD_SET {
        None
    } else {
        Some(snake_case(url.rsplit('/').next()?))
    };
    Some(Route {
        url: map.url.clone(),
        name: map.name.clone(),
        target,
        table,
    })
}

/// Returns the CDM table name of the logical model named `name`: its words
/// in lower case joined by `_` (`ConditionOccurrence` is
/// `condition_occurrence`).
fn snake_case(name: &str) -> String {
    let mut table = String::with_capacity(name.len().saturating_add(4));
    for (index, character) in name.chars().enumerate() {
        if character.is_ascii_uppercase() && index > 0 {
            table.push('_');
        }
        table.push(character.to_ascii_lowercase());
    }
    table
}

#[cfg(test)]
mod tests {
    use super::snake_case;

    #[test]
    fn a_model_name_becomes_its_table_name() {
        assert_eq!("condition_occurrence", snake_case("ConditionOccurrence"));
        assert_eq!("person", snake_case("Person"));
        assert_eq!("drug_exposure", snake_case("DrugExposure"));
    }
}
