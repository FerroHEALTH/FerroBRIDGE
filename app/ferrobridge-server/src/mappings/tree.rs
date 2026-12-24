// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The mapping files of one load, held in memory: each file's bytes by the
//! path its diagnostics name.
//!
//! The load path compiles from a tree and never reads the disk itself. A
//! configured directory is one producer ([`Tree::read`]); the running
//! revision of the state store is the other, keyed by wire path
//! (`crate::mappings::revisions`). No specification governs this: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "this module handles JSON documents whose members take any JSON type at its wire"
)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use openehr_mapping_core::diagnostic::Diagnostic;
use openehr_mapping_core::diagnostic::DiagnosticCode;

/// The files of one load, by path.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Tree {
    /// Each file's bytes, by the path its diagnostics name.
    files: BTreeMap<PathBuf, Arc<[u8]>>,
}

impl fmt::Debug for Tree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tree")
            .field("files", &self.files.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Tree {
    /// Reads every one of `paths` into a tree keyed by those paths.
    ///
    /// # Errors
    ///
    /// Returns the [`crate::walk::Error`] of the first file that cannot be
    /// read.
    pub fn read(paths: impl IntoIterator<Item = PathBuf>) -> Result<Self, crate::walk::Error> {
        let mut tree = Self::default();
        for path in paths {
            let bytes = std::fs::read(&path).map_err(|source| crate::walk::Error {
                path: path.clone(),
                source,
            })?;
            tree.files.insert(path, Arc::from(bytes));
        }
        Ok(tree)
    }

    /// Adds `bytes` as the file at `path`, replacing any file there.
    pub fn insert(&mut self, path: impl Into<PathBuf>, bytes: Arc<[u8]>) {
        self.files.insert(path.into(), bytes);
    }

    /// Adds every file of `other`, replacing any file at the same path.
    pub fn append(&mut self, mut other: Self) {
        self.files.append(&mut other.files);
    }

    /// Returns the bytes of the file at `path`.
    #[must_use]
    pub fn get(&self, path: &Path) -> Option<&Arc<[u8]>> {
        self.files.get(path)
    }

    /// Returns every path, in order.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.files.keys().map(PathBuf::as_path)
    }

    /// Returns every file, in path order.
    pub fn iter(&self) -> impl Iterator<Item = (&Path, &Arc<[u8]>)> {
        self.files
            .iter()
            .map(|(path, bytes)| (path.as_path(), bytes))
    }

    /// Returns how many files the tree holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether the tree holds no file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Returns the text of every file, and an `unreadable` diagnostic for
    /// each file that is not UTF-8, as the loader reports a file it cannot
    /// read.
    #[must_use]
    pub fn texts(&self) -> (Vec<(PathBuf, &str)>, Vec<Diagnostic>) {
        let mut texts = Vec::with_capacity(self.files.len());
        let mut unreadable = Vec::new();
        for (path, bytes) in &self.files {
            match std::str::from_utf8(bytes) {
                Ok(text) => texts.push((path.clone(), text)),
                Err(error) => unreadable.push(Diagnostic::error(
                    path,
                    DiagnosticCode::Unreadable,
                    error.to_string(),
                )),
            }
        }
        (texts, unreadable)
    }
}

/// Loads `tree` with `load`, which takes each file's path and text, so a
/// file that is not UTF-8 refuses the set beside every other diagnostic.
///
/// # Errors
///
/// Returns every diagnostic of the files that are not UTF-8, then every one
/// `load` raised.
pub fn load_texts<S>(
    tree: &Tree,
    load: impl FnOnce(Vec<(PathBuf, &str)>) -> Result<S, Vec<Diagnostic>>,
) -> Result<S, Vec<Diagnostic>> {
    let (texts, mut unreadable) = tree.texts();
    match load(texts) {
        Ok(set) if unreadable.is_empty() => Ok(set),
        Ok(_) => Err(unreadable),
        Err(mut diagnostics) => {
            unreadable.append(&mut diagnostics);
            Err(unreadable)
        }
    }
}

/// Loads and validates the FHIRconnect files of `tree` as one set.
///
/// # Errors
///
/// Returns what [`load_texts`] returns over the FHIRconnect loader.
pub fn fhirconnect_set(
    tree: &Tree,
) -> Result<fhirconnect::model::load::MappingSet, Vec<Diagnostic>> {
    load_texts(tree, |texts| {
        fhirconnect::model::load::load_set_from_text(texts, &fhirconnect::engine::library::Library)
    })
}

/// Loads and validates the OMOCL files of `tree` as one set.
///
/// # Errors
///
/// Returns what [`load_texts`] returns over the OMOCL loader.
pub fn omocl_set(tree: &Tree) -> Result<omocl::model::load::MappingSet, Vec<Diagnostic>> {
    load_texts(tree, |texts| {
        omocl::model::load::load_set_from_text(texts, &omocl::model::semantic::FirstPartyConverters)
    })
}

/// Parses the FHIR Mapping Language maps of `tree`, one map per `.map`
/// file, and the logical models they read, one per `.json` file.
///
/// # Errors
///
/// Returns what [`load_texts`] returns: a diagnostic for each map outside the
/// grammar, at its line and column, for each map whose URL an earlier file
/// already carries, and for each JSON file that is no logical model.
pub fn structuremap_set(tree: &Tree) -> Result<crate::structuremap::Set, Vec<Diagnostic>> {
    load_texts(tree, |texts| {
        let mut set = crate::structuremap::Set::default();
        let mut diagnostics = Vec::new();
        for (path, text) in texts {
            let logical = path
                .extension()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
            if logical {
                if let Err(message) = logical_model(&mut set.logical, text) {
                    diagnostics.push(crate::mappings::compile::structuremap(
                        &path,
                        crate::mappings::compile::STRUCTUREMAP_LOGICAL,
                        message,
                    ));
                }
                continue;
            }
            match crate::structuremap::parse::parse(text) {
                Ok(map) if set.maps.iter().any(|known| known.url == map.url) => {
                    diagnostics.push(crate::mappings::compile::structuremap(
                        &path,
                        crate::mappings::compile::STRUCTUREMAP_URL,
                        format!("another map already carries the URL {}", map.url),
                    ));
                }
                Ok(map) => set.maps.push(map),
                Err(error) => diagnostics.push(
                    crate::mappings::compile::structuremap(
                        &path,
                        crate::mappings::compile::STRUCTUREMAP_SYNTAX,
                        format!("expected {}", error.expected),
                    )
                    .with_position(position(text, error.at)),
                ),
            }
        }
        if diagnostics.is_empty() {
            Ok(set)
        } else {
            Err(diagnostics)
        }
    })
}

/// Adds the logical model `text` holds to `logical`, or says why it holds
/// none.
fn logical_model(
    logical: &mut crate::structuremap::model::Logical,
    text: &str,
) -> Result<(), String> {
    let json: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("the file is no JSON: {error}"))?;
    logical
        .add(&fhir_types::codec::Value::from_serde_json(json))
        .map_err(|error| error.to_string())
}

/// Returns the line and column, both from one, of the byte offset `at` in
/// `text`.
fn position(text: &str, at: usize) -> openehr_mapping_core::position::Position {
    let before = text.get(..at).unwrap_or(text);
    let line = before.matches('\n').count();
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count());
    openehr_mapping_core::position::Position::new(
        u64::try_from(line).unwrap_or(u64::MAX).saturating_add(1),
        u64::try_from(column).unwrap_or(u64::MAX).saturating_add(1),
    )
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use openehr_mapping_core::diagnostic::DiagnosticCode;

    use super::{Tree, fhirconnect_set, structuremap_set};

    #[test]
    fn a_file_that_is_not_utf8_is_an_unreadable_diagnostic_on_its_path() {
        let mut tree = Tree::default();
        tree.insert("fhirconnect/a.yml", Arc::from(&b"\xff\xfe"[..]));
        let diagnostics = fhirconnect_set(&tree).expect_err("the file is no text");
        assert_eq!(Path::new("fhirconnect/a.yml"), diagnostics[0].file());
        assert_eq!(DiagnosticCode::Unreadable, *diagnostics[0].code());
    }

    #[test]
    fn a_map_outside_the_grammar_and_a_repeated_url_are_refused_at_their_files() {
        let mut tree = Tree::default();
        let map = "/// url = 'http://example.org/StructureMap/a'\n/// name = 'a'\ngroup g(source s : A, target t : B) { s.x -> t.x; }\n";
        tree.insert("structuremap/a.map", Arc::from(map.as_bytes()));
        tree.insert("structuremap/b.map", Arc::from(map.as_bytes()));
        tree.insert(
            "structuremap/c.map",
            Arc::from(&b"/// url = 'u'\n/// name broken"[..]),
        );
        let diagnostics = structuremap_set(&tree).expect_err("two files are refused");
        assert_eq!(2, diagnostics.len());
        assert_eq!(Path::new("structuremap/b.map"), diagnostics[0].file());
        assert_eq!(Path::new("structuremap/c.map"), diagnostics[1].file());
        assert_eq!(
            Some(2),
            diagnostics[1]
                .position()
                .map(openehr_mapping_core::position::Position::line)
        );
    }

    #[test]
    fn the_maps_of_a_tree_parse_in_path_order() {
        let mut tree = Tree::default();
        for name in ["b", "a"] {
            let map = format!(
                "/// url = 'http://example.org/StructureMap/{name}'\n/// name = '{name}'\ngroup g(source s : A, target t : B) {{ s.x -> t.x; }}\n"
            );
            tree.insert(
                format!("structuremap/{name}.map"),
                Arc::from(map.as_bytes()),
            );
        }
        let set = structuremap_set(&tree).expect("both maps parse");
        assert_eq!(
            vec![
                "http://example.org/StructureMap/a",
                "http://example.org/StructureMap/b"
            ],
            set.maps
                .iter()
                .map(|map| map.url.as_str())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_json_file_is_a_logical_model_or_refused_at_its_file() {
        use crate::structuremap::model::Structures as _;

        let mut tree = Tree::default();
        let model = r#"{"resourceType": "StructureDefinition", "kind": "logical",
            "differential": {"element": [{"path": "Client"},
            {"path": "Client.name", "max": "1", "type": [{"code": "string"}]}]}}"#;
        tree.insert("structuremap/client.json", Arc::from(model.as_bytes()));
        let set = structuremap_set(&tree).expect("the model reads");
        assert!(set.logical.element("Client", "name").is_some());
        tree.insert(
            "structuremap/patient.json",
            Arc::from(&br#"{"resourceType": "Patient"}"#[..]),
        );
        let diagnostics = structuremap_set(&tree).expect_err("a Patient is no model");
        assert_eq!(
            Path::new("structuremap/patient.json"),
            diagnostics[0].file()
        );
    }

    #[test]
    fn the_debug_form_names_paths_and_never_bytes() {
        let mut tree = Tree::default();
        tree.insert("fhirconnect/a.yml", Arc::from(&b"secret: 1"[..]));
        let rendered = format!("{tree:?}");
        assert!(rendered.contains("fhirconnect/a.yml"), "{rendered}");
        assert!(!rendered.contains("secret"), "{rendered}");
    }
}
