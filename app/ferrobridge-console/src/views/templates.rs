// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The templates' props: each operational template of the running set with
//! the mapping files that name it, resolved to their pages.
//!
//! A template id, an archetype id and a mapping file's name and path are
//! the mapping set's own words, never a value a record carried. No
//! specification governs the shape: our own design.

use ferrobridge_operator_api::operator::{Language, Listed};
use ferrobridge_operator_api::templates::{
    Held, OperationalTemplate, TemplateSource, TemplateState,
};
use serde::Serialize;

/// A mapping file that names a template: a FHIRconnect context or an OMOCL
/// file, with its path when the running set lists one by that name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Naming {
    /// The `metadata.name` the file declares.
    pub name: String,
    /// The file's wire path, when the listing holds it.
    pub path: Option<String>,
    /// What it writes: FHIR resource types or CDM tables.
    pub targets: Vec<String>,
}

impl Naming {
    /// The file `name` of `language` as `files` lists it.
    fn of(name: String, language: Language, files: &[Listed]) -> Self {
        let listed = files.iter().find(|file| {
            file.language == language
                && file.name.as_deref() == Some(name.as_str())
                && (language != Language::Fhirconnect || file.kind.as_deref() == Some("context"))
        });
        Self {
            path: listed.map(|file| file.path.clone()),
            targets: listed.map_or_else(Vec::new, |file| file.targets.clone()),
            name,
        }
    }
}

/// One template as the page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Template {
    /// The template id.
    pub id: String,
    /// Where it came from; `None` for a template the load could not read.
    pub source: Option<TemplateSource>,
    /// The template file, for a template of the directory.
    pub file: Option<String>,
    /// The archetypes it holds, by id, sorted.
    pub archetypes: Vec<String>,
    /// The FHIRconnect contexts that name it.
    pub contexts: Vec<Naming>,
    /// The OMOCL files whose archetype it holds.
    pub mappings: Vec<Naming>,
    /// How the load took it.
    pub state: TemplateState,
    /// Why it waits for the CDR, and since when.
    pub held: Option<Held>,
}

impl Template {
    /// `template` with its contexts and OMOCL files found in `files`.
    #[must_use]
    pub fn of(template: OperationalTemplate, files: &[Listed]) -> Self {
        Self {
            contexts: template
                .contexts
                .into_iter()
                .map(|name| Naming::of(name, Language::Fhirconnect, files))
                .collect(),
            mappings: template
                .mappings
                .into_iter()
                .map(|name| Naming::of(name, Language::Omocl, files))
                .collect(),
            id: template.id,
            source: template.source,
            file: template.file,
            archetypes: template.archetypes,
            state: template.state,
            held: template.held,
        }
    }
}
