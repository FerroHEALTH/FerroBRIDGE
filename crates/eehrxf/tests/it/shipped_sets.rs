// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Every shipped mapping set loads against the shipped templates, and a run
//! names every diagnostic of every set at once, each with its file, its line
//! and its code.
//!
//! The `mappings` job of CI runs this first, so a file the loader refuses is
//! known before a lane that starts the bridge begins. No specification governs
//! the check: our own design.

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::library::Library;
use fhirconnect::model::ast::keyword::ContextScope;
use fhirconnect::model::load::load_set;
use fhirconnect::resolve::compile::compile;
use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;

/// The crate, whose `mappings/` and `templates/` hold what it ships.
const CRATE: &str = env!("CARGO_MANIFEST_DIR");

/// Returns every file below `directory` with one of `extensions`, in path
/// order.
fn files(directory: &Path, extensions: &[&str]) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let mut found = Vec::new();
    let mut open = vec![directory.to_path_buf()];
    while let Some(directory) = open.pop() {
        for entry in std::fs::read_dir(directory)? {
            let path = entry?.path();
            if path.is_dir() {
                open.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| extensions.iter().any(|wanted| extension == *wanted))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// What the sets are loaded against, and every refusal met on the way.
#[derive(Default)]
struct Shipped {
    /// The templates by their identifier.
    templates: BTreeMap<String, WebTemplateIndex>,
    /// Each refusal as one line, its file named from the repository's root.
    refused: Vec<String>,
}

impl Shipped {
    /// Keeps the refusal `said`, a rendering that names its file.
    fn refuse(&mut self, said: &str) {
        self.refused
            .push(said.replace(&format!("{CRATE}/"), "crates/eehrxf/"));
    }

    /// Serves the template `path` builds into, or keeps why it does not.
    fn serve(&mut self, path: &Path, source: Result<TemplateSource, String>) {
        let built = source.and_then(|source| {
            WebTemplateIndex::build(&source).map_err(|error| format!("{error:?}"))
        });
        match built {
            Ok(index) => {
                self.templates.insert(index.template_id().to_owned(), index);
            }
            Err(error) => self.refuse(&format!("{}: {error}", path.display())),
        }
    }

    /// Builds every shipped template: each OPT 1.4, and each ADL 2 artefact
    /// against the archetypes beside it.
    fn build_templates(&mut self) -> Result<(), Box<dyn Error>> {
        let root = Path::new(CRATE);
        let mut operational = files(&root.join("templates"), &["opt"])?;
        operational.extend(files(&root.join("mappings"), &["opt"])?);
        for path in operational {
            let text = std::fs::read_to_string(&path)?;
            let source = TemplateSource::opt14(&text).map_err(|error| format!("{error:?}"));
            self.serve(&path, source);
        }
        let mut repository = ArchetypeRepository::default();
        let mut roots = Vec::new();
        for path in files(&root.join("templates"), &["adl", "adls", "adlt"])? {
            let adl2 = path.extension().is_some_and(|extension| extension != "adl");
            let dialect = if adl2 { Dialect::Adl2 } else { Dialect::Adl14 };
            match parse_artefact(&std::fs::read_to_string(&path)?, dialect) {
                Ok(artefact) => {
                    if adl2 {
                        roots.push((path, artefact.clone()));
                    }
                    repository.insert(artefact);
                }
                Err(errors) => {
                    for error in errors {
                        self.refuse(&format!("{}: {error}", path.display()));
                    }
                }
            }
        }
        for (path, artefact) in roots {
            let source = create_opt(&artefact, &repository)
                .map(|raw| TemplateSource::Opt2 {
                    resolved_id: raw.template.archetype_id.physical_id(),
                    template: Box::new(raw.template),
                    prohibited_attributes: raw.prohibited_attributes,
                })
                .map_err(|error| format!("{error:?}"));
            self.serve(&path, source);
        }
        Ok(())
    }

    /// Loads the set in `directory` and compiles each of its root contexts,
    /// answering how many programs it has.
    fn load(&mut self, directory: &Path) -> Result<usize, Box<dyn Error>> {
        let mappings = files(directory, &["yml"])?.into_iter().filter(|path| {
            !path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(".search.yml"))
        });
        let set = match load_set(mappings, &Library) {
            Ok(set) => set,
            Err(diagnostics) => {
                for diagnostic in diagnostics {
                    self.refuse(&diagnostic.to_string());
                }
                return Ok(0);
            }
        };
        let mut programs = 0_usize;
        for context in set
            .contexts()
            .filter(|context| context.context().scope() == ContextScope::Root)
        {
            let template = context.context().template.id.as_ref();
            let template = template.map_or("no template id", |id| id.value().as_str());
            let Some(index) = self.templates.get(template) else {
                self.refuse(&format!(
                    "{}: the context maps `{template}`, which no shipped template provides",
                    context.file().display()
                ));
                continue;
            };
            match compile(
                &set,
                context.header().name().value(),
                index,
                &SCHEMAS,
                &Library,
            ) {
                Ok(_program) => programs = programs.saturating_add(1),
                Err(diagnostics) => {
                    for diagnostic in diagnostics {
                        self.refuse(&diagnostic.to_string());
                    }
                }
            }
        }
        Ok(programs)
    }
}

#[test]
fn every_shipped_set_loads_against_the_shipped_templates() -> Result<(), Box<dyn Error>> {
    let mut shipped = Shipped::default();
    shipped.build_templates()?;
    let mut sets: Vec<PathBuf> = std::fs::read_dir(Path::new(CRATE).join("mappings"))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    sets.retain(|path| path.is_dir());
    sets.sort();
    let mut empty = Vec::new();
    for set in &sets {
        if shipped.load(set)? == 0 {
            empty.push(set.display().to_string());
        }
    }
    assert!(
        shipped.refused.is_empty(),
        "the loader refuses {} things in the shipped sets and templates:\n{}",
        shipped.refused.len(),
        shipped.refused.join("\n")
    );
    assert!(
        !sets.is_empty() && empty.is_empty(),
        "every set has a program: {empty:?}"
    );
    Ok(())
}
