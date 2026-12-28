// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADL templates of a template directory, built into operational
//! templates the way an ADL 2 CDR builds the body of its `adl2` route.
//!
//! An `.adl` file is an archetype in ADL 1.4, the form CKM publishes, and an
//! `.adls` or `.adlt` file is an artefact in ADL 2
//! (<https://specifications.openehr.org/releases/AM/Release-2.4.0/ADL2.html>).
//! Every archetype of the directory is a constituent the others may name, and
//! every ADL 2 artefact is a root built into an OPT2 against them
//! (<https://specifications.openehr.org/releases/AM/Release-2.4.0/OPT2.html>).
//! No specification governs which files of a directory are roots: our own
//! design.

use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;

use openehr_adl::adl14::convert::ConvertConfig;
use openehr_adl::adl14::convert::parse_and_convert;
use openehr_adl::adl14::log::ConversionLog;
use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::meta::summarize;
use openehr_adl::opt::RawOpt;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_mapping_core::template::TemplateSource;

/// The extension of an archetype in ADL 1.4.
pub(super) const ADL14_EXTENSION: &str = "adl";

/// The extensions of an artefact in ADL 2: a source archetype or template,
/// and a template.
pub(super) const ADL2_EXTENSIONS: [&str; 2] = ["adls", "adlt"];

/// Why one ADL file of a template directory did not build.
#[derive(Debug, thiserror::Error)]
pub enum AdlError {
    /// The file does not parse in its dialect.
    #[error("the {dialect} artefact does not parse: {errors}")]
    Parse {
        /// The dialect, `ADL 1.4` or `ADL 2`.
        dialect: &'static str,
        /// Every syntax error, one per line.
        errors: String,
    },
    /// An ADL 1.4 archetype does not convert into ADL 2.
    #[error("the archetype does not convert into ADL 2")]
    Convert {
        /// Why `openehr-adl` refused it.
        #[source]
        source: Box<openehr_adl::adl14::convert::ConvertError>,
    },
    /// The artefact does not build into an operational template.
    #[error("the operational template does not build")]
    Opt {
        /// Why `openehr-adl` refused it.
        #[source]
        source: openehr_adl::opt::OptError,
    },
}

/// One root built into its operational template.
#[derive(Debug)]
pub(super) struct Built {
    /// The file of the root.
    pub(super) file: PathBuf,
    /// The archetype the root specialises, as its source writes it.
    pub(super) parent: Option<String>,
    /// The languages its source defines its terms in.
    pub(super) languages: Vec<String>,
    /// The operational template.
    pub(super) template: Result<RawOpt, AdlError>,
}

/// The ADL files of a template directory, parsed.
#[derive(Debug, Default)]
pub(super) struct AdlTree {
    /// Every archetype of the directory, the constituents a root may name.
    repository: ArchetypeRepository,
    /// Every ADL 2 artefact with its file, in file order.
    roots: Vec<(PathBuf, Archetype)>,
}

impl AdlTree {
    /// Adds the ADL file at `path` holding `text`.
    ///
    /// # Errors
    ///
    /// Returns [`AdlError::Parse`] when the file does not parse.
    pub(super) fn insert(&mut self, path: &Path, text: &str) -> Result<(), AdlError> {
        let adl2 = crate::walk::has_extension(path, &ADL2_EXTENSIONS);
        let (dialect, name) = if adl2 {
            (Dialect::Adl2, "ADL 2")
        } else {
            (Dialect::Adl14, "ADL 1.4")
        };
        let archetype = parse_artefact(text, dialect).map_err(|errors| AdlError::Parse {
            dialect: name,
            errors: errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        })?;
        if adl2 {
            self.roots.push((path.to_path_buf(), archetype.clone()));
        }
        self.repository.insert(archetype);
        Ok(())
    }

    /// Adds the ADL file at `path` holding `text` in its ADL 2 form, whose
    /// every object node has an identifier, as AOM2 asks (VCOID, openEHR AM
    /// Release-2.4.0 AOM2 `master04.5`), and which states the occurrences that
    /// ADL 1.4 leaves to a default (ADL 1.4 `master05` §Occurrences). The ADL 1.4
    /// codes stay as written.
    ///
    /// # Errors
    ///
    /// Returns [`AdlError::Convert`] when an ADL 1.4 archetype does not convert,
    /// and [`AdlError::Parse`] when an ADL 2 artefact does not parse.
    pub(super) fn insert_as_adl2(&mut self, path: &Path, text: &str) -> Result<(), AdlError> {
        if !crate::walk::has_extension(path, &[ADL14_EXTENSION]) {
            return self.insert(path, text);
        }
        let converted = parse_and_convert(
            text,
            &ConvertConfig::default(),
            &mut ConversionLog::default(),
        )
        .map_err(|source| AdlError::Convert {
            source: Box::new(source),
        })?;
        self.repository.insert(converted);
        Ok(())
    }

    /// Returns the operational template of every root, each with its file.
    pub(super) fn build(&self) -> Vec<(PathBuf, Result<TemplateSource, AdlError>)> {
        self.roots
            .iter()
            .map(|(path, root)| {
                let built = self.operational(root).map(|raw| TemplateSource::Opt2 {
                    resolved_id: raw.template.archetype_id.physical_id(),
                    template: Box::new(raw.template),
                    prohibited_attributes: raw.prohibited_attributes,
                });
                (path.clone(), built)
            })
            .collect()
    }

    /// Returns the operational template of every root whose identifier is in
    /// `ids`, each with its file and the parent its source names.
    pub(super) fn build_only(&self, ids: &BTreeSet<String>) -> Vec<Built> {
        self.roots
            .iter()
            .filter_map(|(path, root)| {
                let source = summarize(root);
                ids.contains(&source.archetype_id).then(|| Built {
                    file: path.clone(),
                    parent: source.parent_archetype_id,
                    languages: languages(root),
                    template: self.operational(root),
                })
            })
            .collect()
    }

    /// Builds `root` against the archetypes of the directory.
    fn operational(&self, root: &Archetype) -> Result<RawOpt, AdlError> {
        create_opt(root, &self.repository).map_err(|source| AdlError::Opt { source })
    }
}

/// Returns the languages `root` defines its terms in.
fn languages(root: &Archetype) -> Vec<String> {
    let terminology = match root {
        Archetype::AuthoredArchetype(authored) => match authored.as_ref() {
            AuthoredArchetype::AuthoredArchetype(archetype) => &archetype.terminology,
            AuthoredArchetype::Template(template) => &template.terminology,
            AuthoredArchetype::OperationalTemplate(template) => &template.terminology,
        },
        Archetype::TemplateOverlay(overlay) => overlay.terminology.as_ref(),
    };
    terminology.term_definitions.keys().cloned().collect()
}
