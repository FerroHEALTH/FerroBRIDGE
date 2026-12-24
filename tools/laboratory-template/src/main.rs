// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Writes the operational template of a laboratory report over HL7 v2 (#3079).
//!
//! The template is a [`TemplateDefinition`] over the published archetypes of
//! the CKM, which `openehr_its::opt14_writer` flattens into an OPT 1.4. The
//! committed file is the writer's output, so a change to the template is a
//! change to its definition here.
//!
//! ```text
//! laboratory-template           # write the template
//! laboratory-template --check   # fail when the committed template differs
//! ```
//!
//! [`TemplateDefinition`]: openehr_its::opt14_writer::TemplateDefinition

mod definition;

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use openehr_its::opt14::types::Archetype;
use openehr_its::opt14_writer::ArchetypeLibrary;

/// The vendored archetypes, in the CKM's XML form.
const ARCHETYPES: &str = "crates/eehrxf/templates/ckm/laboratory-xml";

/// The template this tool writes.
const TEMPLATE: &str = "crates/eehrxf/templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt";

/// Returns the repository's root, two levels above this crate.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Returns the template, written from the archetypes below `root`.
fn written(root: &Path) -> Result<String> {
    let mut library = ArchetypeLibrary::default();
    for id in definition::ARCHETYPES {
        let path = root.join(ARCHETYPES).join(format!("{id}.xml"));
        let xml = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let archetype = openehr_its::xml::runtime::from_xml::<Archetype>(&xml)
            .with_context(|| format!("parsing {}", path.display()))?;
        library.insert(archetype);
    }
    openehr_its::opt14_writer::write(&definition::definition(), &library)
        .context("writing the laboratory report template")
}

fn main() -> Result<()> {
    let check = match std::env::args().nth(1).as_deref() {
        None => false,
        Some("--check") => true,
        Some(_) => bail!("usage: laboratory-template [--check]"),
    };
    let root = root();
    let path = root.join(TEMPLATE);
    let template = written(&root)?;
    let mut out = io::stdout().lock();
    if check {
        let committed = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        if committed != template {
            bail!("{TEMPLATE} differs from its definition: run cargo run -p laboratory-template");
        }
        writeln!(out, "{TEMPLATE} matches its definition")?;
    } else {
        std::fs::write(&path, template).with_context(|| format!("writing {}", path.display()))?;
        writeln!(out, "wrote {TEMPLATE}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TEMPLATE, root, written};

    #[test]
    fn the_committed_template_is_its_definitions_output() {
        let root = root();
        let committed =
            std::fs::read_to_string(root.join(TEMPLATE)).expect("the committed template reads");
        let template = written(&root).expect("the definition writes");
        assert!(
            committed == template,
            "{TEMPLATE} differs from its definition: run cargo run -p laboratory-template"
        );
    }

    #[test]
    fn the_definition_writes_the_same_bytes_twice() {
        let root = root();
        assert_eq!(
            written(&root).expect("writes"),
            written(&root).expect("writes again")
        );
    }
}
