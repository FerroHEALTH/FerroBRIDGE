// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOCL sets the server ships, which `[mappings] shipped_omocl` names.
//!
//! `library` is the published OMOCL library and `kds-person` the one file that
//! stands in for its `Person` mapping on KDS data. A set lies below the files a
//! deployment brings: a file at the same relative path, in `[mappings] omocl`
//! or saved in the console, takes the place of the shipped one. No
//! specification governs which mappings a server ships: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use super::omop_sources::KDS_PERSON;
use super::omop_sources::LEFT_OUT;
use super::omop_sources::LIBRARY;
use super::omop_sources::Source;
use crate::mappings::files::Language;
use crate::mappings::tree::Tree;

/// One OMOCL set the server ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OmoclSet {
    /// The published OMOCL library.
    Library,
    /// The `Person` mapping of the `KDS_Person` template.
    KdsPerson,
}

impl OmoclSet {
    /// Every set, in name order.
    pub const ALL: [Self; 2] = [Self::KdsPerson, Self::Library];

    /// Returns the name `[mappings] shipped_omocl` takes.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::KdsPerson => "kds-person",
        }
    }

    /// Returns the set called `name`, when the server ships it.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|set| set.name() == name)
    }

    /// Returns the files of the set, each by its path below the set.
    const fn files(self) -> &'static [Source] {
        match self {
            Self::Library => LIBRARY,
            Self::KdsPerson => KDS_PERSON,
        }
    }
}

/// Returns the files of the published library the server does not run, each by
/// its path with the reason.
#[must_use]
pub const fn left_out() -> &'static [(&'static str, &'static str)] {
    LEFT_OUT
}

/// Returns `own`, the OMOCL files a deployment brings, with the files of `sets`
/// below them.
///
/// The files of `directory`, the provisioned one, and the console's take the
/// place of a shipped file at the same relative path, and so does a file of a
/// set named later.
#[must_use]
pub fn below(mut own: Tree, directory: Option<&Path>, sets: &[OmoclSet]) -> Tree {
    let held: BTreeSet<PathBuf> = own
        .paths()
        .filter_map(|path| {
            directory
                .and_then(|directory| path.strip_prefix(directory).ok())
                .or_else(|| path.strip_prefix(Language::Omocl.root()).ok())
        })
        .map(Path::to_path_buf)
        .collect();
    let mut shipped: BTreeMap<&str, (OmoclSet, &str)> = BTreeMap::new();
    for set in sets {
        for (path, text) in set.files() {
            shipped.insert(path, (*set, text));
        }
    }
    for (path, (set, text)) in shipped {
        if !held.contains(Path::new(path)) {
            own.insert(
                PathBuf::from("shipped/omocl").join(set.name()).join(path),
                Arc::from(text.as_bytes()),
            );
        }
    }
    own
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::{LEFT_OUT, LIBRARY, OmoclSet, below};
    use crate::mappings::tree::{Tree, omocl_set};

    /// The published library, as it is vendored.
    fn published() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/specs/omocl")
    }

    /// The person file of the library, whose place `kds-person` takes.
    const PERSON: &str = "person_data/person_data_v0.yml";

    fn holds(tree: &Tree, path: &str) -> bool {
        tree.get(Path::new(path)).is_some()
    }

    #[test]
    fn every_published_file_is_shipped_or_left_out_with_its_reason() {
        let root = published();
        let found: BTreeSet<String> =
            crate::walk::files(&root, |path| crate::walk::has_extension(path, &["yml"]))
                .expect("the vendored library reads")
                .iter()
                .filter_map(|path| path.strip_prefix(&root).ok())
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
        let named: Vec<String> = LIBRARY
            .iter()
            .chain(LEFT_OUT)
            .map(|(path, _)| (*path).to_owned())
            .collect();
        assert_eq!(found, named.iter().cloned().collect::<BTreeSet<_>>());
        assert_eq!(found.len(), named.len(), "no file is named twice");
    }

    #[test]
    fn every_set_and_both_together_load() {
        for sets in [
            &[OmoclSet::Library][..],
            &[OmoclSet::KdsPerson][..],
            &[OmoclSet::Library, OmoclSet::KdsPerson][..],
        ] {
            let loaded = omocl_set(&below(Tree::default(), None, sets));
            assert!(loaded.is_ok(), "{sets:?}: {:?}", loaded.err());
        }
    }

    #[test]
    fn a_set_named_later_takes_the_place_of_an_earlier_file() {
        let tree = below(
            Tree::default(),
            None,
            &[OmoclSet::Library, OmoclSet::KdsPerson],
        );
        assert_eq!(LIBRARY.len(), tree.len());
        assert!(holds(&tree, &format!("shipped/omocl/kds-person/{PERSON}")));
        assert!(!holds(&tree, &format!("shipped/omocl/library/{PERSON}")));
    }

    #[test]
    fn a_file_of_the_deployment_takes_the_place_of_the_shipped_one() {
        for (own, directory) in [
            (
                format!("/etc/ferrobridge/omocl/{PERSON}"),
                Some(Path::new("/etc/ferrobridge/omocl")),
            ),
            (format!("omocl/{PERSON}"), None),
        ] {
            let mut tree = Tree::default();
            tree.insert(own.clone(), Arc::from(&b"own"[..]));
            let tree = below(tree, directory, &[OmoclSet::Library]);
            assert!(holds(&tree, &own));
            assert!(!holds(&tree, &format!("shipped/omocl/library/{PERSON}")));
            assert_eq!(LIBRARY.len(), tree.len());
        }
    }
}
