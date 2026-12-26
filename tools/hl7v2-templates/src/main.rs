// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Writes the operational templates of what comes in over HL7 v2 (#3079, #3086, #3087,
//! #3088).
//!
//! Each template is a [`TemplateDefinition`] over the published archetypes of
//! the CKM, which `openehr_its::opt14_writer` flattens into an OPT 1.4. The
//! committed files are the writer's output, so a change to a template is a
//! change to its definition here.
//!
//! ```text
//! hl7v2-templates           # write the templates
//! hl7v2-templates --check   # fail when a committed template differs
//! ```
//!
//! [`TemplateDefinition`]: openehr_its::opt14_writer::TemplateDefinition

mod document;
mod laboratory;
mod parts;
mod vaccination;
mod visit;

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use openehr_its::opt14::types::Archetype;
use openehr_its::opt14_writer::{ArchetypeLibrary, TemplateDefinition};

/// The vendored archetypes, in the CKM's XML form.
const ARCHETYPES: &str = "crates/eehrxf/templates/ckm/hl7v2-xml";

/// One template this tool writes.
struct Template {
    /// The file it is written to.
    path: &'static str,
    /// The archetypes it names.
    archetypes: &'static [&'static str],
    /// Its definition.
    definition: fn() -> TemplateDefinition,
}

/// The templates this tool writes.
const TEMPLATES: &[Template] = &[
    Template {
        path: "crates/eehrxf/templates/hl7v2-document/ferrobridge_document.opt",
        archetypes: &document::ARCHETYPES,
        definition: document::definition,
    },
    Template {
        path: "crates/eehrxf/templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt",
        archetypes: &laboratory::ARCHETYPES,
        definition: laboratory::definition,
    },
    Template {
        path: "crates/eehrxf/templates/hl7v2-vaccination/ferrobridge_vaccination.opt",
        archetypes: &vaccination::ARCHETYPES,
        definition: vaccination::definition,
    },
    Template {
        path: "crates/eehrxf/templates/hl7v2-visit/ferrobridge_visit.opt",
        archetypes: &visit::ARCHETYPES,
        definition: visit::definition,
    },
];

/// Returns the repository's root, two levels above this crate.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

impl Template {
    /// Returns the template, written from the archetypes below `root`.
    fn written(&self, root: &Path) -> Result<String> {
        let mut library = ArchetypeLibrary::default();
        for id in self.archetypes {
            let path = root.join(ARCHETYPES).join(format!("{id}.xml"));
            let xml = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            let archetype = openehr_its::xml::runtime::from_xml::<Archetype>(&xml)
                .with_context(|| format!("parsing {}", path.display()))?;
            library.insert(archetype);
        }
        openehr_its::opt14_writer::write(&(self.definition)(), &library)
            .with_context(|| format!("writing {}", self.path))
    }
}

fn main() -> Result<()> {
    let check = match std::env::args().nth(1).as_deref() {
        None => false,
        Some("--check") => true,
        Some(_) => bail!("usage: hl7v2-templates [--check]"),
    };
    let root = root();
    let mut out = io::stdout().lock();
    for template in TEMPLATES {
        let name = template.path;
        let path = root.join(name);
        let written = template.written(&root)?;
        if check {
            let committed = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            if committed != written {
                bail!("{name} differs from its definition: run cargo run -p hl7v2-templates");
            }
            writeln!(out, "{name} matches its definition")?;
        } else {
            std::fs::write(&path, written)
                .with_context(|| format!("writing {}", path.display()))?;
            writeln!(out, "wrote {name}")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TEMPLATES, root};

    #[test]
    fn each_committed_template_is_its_definitions_output() {
        let root = root();
        for template in TEMPLATES {
            let name = template.path;
            let committed =
                std::fs::read_to_string(root.join(name)).expect("the committed template reads");
            let written = template.written(&root).expect("the definition writes");
            assert!(
                committed == written,
                "{name} differs from its definition: run cargo run -p hl7v2-templates"
            );
        }
    }

    #[test]
    fn a_definition_writes_the_same_bytes_twice() {
        let root = root();
        for template in TEMPLATES {
            assert_eq!(
                template.written(&root).expect("writes"),
                template.written(&root).expect("writes again")
            );
        }
    }
}
