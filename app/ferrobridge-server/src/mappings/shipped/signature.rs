// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether two templates of one identifier are the same template to a mapping.
//!
//! openEHR BASE `artefact_identification` master04 §Versionable 'interface' for
//! archetypes defines the signature of an archetype as the path, the RM type and
//! the constraint of every definition node, and §Interface preservation adds the
//! meaning of the codes. Those are compared here, over the Web Template a mapping
//! is compiled against, with the rules of the template. A terminology binding, an
//! annotation, a translation and a description change none of them, so two
//! templates that differ there alone are the same one.
//!
//! The name of a node and the label of a code are the meaning of the code in the
//! language the template is served in, and the bridge writes them into the record,
//! so they are compared too.

use std::fmt;

use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;
use openehr_sdt::flat::webtemplate::model::WebTemplateNode;

/// The first place in which the template a CDR holds is another one than the
/// template the server ships.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Difference {
    /// The CDR's template lacks a node.
    Lacks {
        /// The path of the node.
        path: String,
    },
    /// The CDR's template has a node the shipped one lacks.
    Adds {
        /// The path of the node.
        path: String,
    },
    /// The nodes below one node differ in their number or their order.
    Order {
        /// The path of the node above them.
        path: String,
    },
    /// Both have the node, and one part of it differs.
    Part {
        /// What differs.
        part: &'static str,
        /// The path of the node.
        path: String,
    },
    /// The rules of the templates differ.
    Rules,
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lacks { path } => write!(f, "it lacks the node `{path}`"),
            Self::Adds { path } => write!(f, "it has a node `{path}` more"),
            Self::Order { path } => {
                write!(
                    f,
                    "the nodes below `{path}` differ in their number or their order"
                )
            }
            Self::Part { part, path } => write!(f, "the {part} of `{path}` differs"),
            Self::Rules => f.write_str("its rules differ"),
        }
    }
}

/// Returns the first difference between the template `held` in the CDR and the
/// `shipped` one, `None` when a mapping over the shipped one serves both.
#[must_use]
pub fn difference(held: &WebTemplateIndex, shipped: &WebTemplateIndex) -> Option<Difference> {
    let signature = |index: &WebTemplateIndex| signed(index.web_template().tree.clone());
    between(signature(held), signature(shipped))
}

/// Returns [`Difference::Rules`] when the rules of `held` and `shipped` differ.
#[must_use]
pub fn rules(held: &TemplateSource, shipped: &TemplateSource) -> Option<Difference> {
    let stated = |source: &TemplateSource| match source {
        TemplateSource::Opt2 { template, .. } => template.rules.clone().unwrap_or_default(),
        TemplateSource::Opt14(_) => Vec::new(),
    };
    (stated(held) != stated(shipped)).then_some(Difference::Rules)
}

/// Returns `node` and all below it without what is no part of the signature.
fn signed(mut node: WebTemplateNode) -> WebTemplateNode {
    node.term_bindings.clear();
    node.annotations.clear();
    node.localized_names.clear();
    node.localized_descriptions.clear();
    for option in node.inputs.iter_mut().flat_map(|input| &mut input.list) {
        option.term_bindings.clear();
        option.localized_labels.clear();
        option.localized_descriptions.clear();
    }
    node.children = node.children.into_iter().map(signed).collect();
    node
}

/// Returns the first difference between two signatures of one node.
fn between(mut held: WebTemplateNode, mut shipped: WebTemplateNode) -> Option<Difference> {
    let below = std::mem::take(&mut held.children);
    let expected = std::mem::take(&mut shipped.children);
    if let Some(part) = part(&held, &shipped) {
        return Some(Difference::Part {
            part,
            path: path(&shipped),
        });
    }
    let among = |nodes: &[WebTemplateNode], node: &WebTemplateNode| {
        nodes.iter().any(|other| other.aql_path == node.aql_path)
    };
    if let Some(node) = expected.iter().find(|node| !among(&below, node)) {
        return Some(Difference::Lacks { path: path(node) });
    }
    if let Some(node) = below.iter().find(|node| !among(&expected, node)) {
        return Some(Difference::Adds { path: path(node) });
    }
    let paths = |nodes: &[WebTemplateNode]| -> Vec<String> {
        nodes.iter().map(|node| node.aql_path.clone()).collect()
    };
    if paths(&below) != paths(&expected) {
        return Some(Difference::Order {
            path: path(&shipped),
        });
    }
    below
        .into_iter()
        .zip(expected)
        .find_map(|(held, shipped)| between(held, shipped))
}

/// Returns what differs between two nodes, their children apart.
fn part(held: &WebTemplateNode, shipped: &WebTemplateNode) -> Option<&'static str> {
    if alike(held, shipped) {
        return None;
    }
    let named = [
        ("RM type", held.rm_type == shipped.rm_type),
        (
            "node identifier",
            (&held.node_id, &held.aql_path) == (&shipped.node_id, &shipped.aql_path),
        ),
        (
            "name",
            (&held.id, &held.name, &held.localized_name)
                == (&shipped.id, &shipped.name, &shipped.localized_name),
        ),
        (
            "occurrences",
            (held.min, held.max) == (shipped.min, shipped.max),
        ),
        (
            "constraint on the values",
            alike(&held.inputs, &shipped.inputs)
                && held.proportion_types == shipped.proportion_types,
        ),
        (
            "cardinality",
            alike(&held.cardinalities, &shipped.cardinalities),
        ),
    ];
    named
        .into_iter()
        .find_map(|(part, equal)| (!equal).then_some(part))
        .or(Some("constraint"))
}

/// Whether the Web Template document writes `held` and `shipped` the same.
fn alike<T: serde::Serialize>(held: &T, shipped: &T) -> bool {
    let written = |part: &T| serde_json::to_string(part);
    matches!((written(held), written(shipped)), (Ok(held), Ok(shipped)) if held == shipped)
}

/// Returns the path of `node`, and `/` for the root, whose own is empty.
fn path(node: &WebTemplateNode) -> String {
    match node.aql_path.as_str() {
        "" => String::from("/"),
        path => path.to_owned(),
    }
}
