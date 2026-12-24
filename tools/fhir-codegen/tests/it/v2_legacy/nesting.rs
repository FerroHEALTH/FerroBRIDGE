// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The nesting of every legacy tree, held against the v2.9.1 definitions HL7
//! publishes itself, which share nothing with the tables the trees come from.
//!
//! Where both know two groups of one structure, a group holds another in a
//! legacy tree only when it does so in v2.9.1. A structure HL7 withdrew
//! before v2.9.1 has nothing to be held against here.

use std::collections::BTreeSet;

use fhir_codegen::v2::lower::Node;

use crate::v2_legacy::{LEGACY, MODEL};

/// The trees that nest otherwise, with why.
///
/// The structures `P??_PC?` hold a choice, whose brackets the rule on the
/// row ids does not read (#3135). The rest differ between the versions, or
/// by a group's name, and are not compared with their chapters yet.
const OTHERWISE: &[(&str, &str)] = &[
    ("2.3.1", "PGL_PC6"),
    ("2.3.1", "PPG_PCG"),
    ("2.3.1", "PPP_PCB"),
    ("2.3.1", "PPR_PC1"),
    ("2.4", "PGL_PC6"),
    ("2.4", "PPG_PCG"),
    ("2.4", "PPP_PCB"),
    ("2.4", "PPR_PC1"),
    ("2.4", "RSP_Z82"),
    ("2.4", "RSP_Z86"),
    ("2.4", "RSP_Z88"),
    ("2.5", "ORL_O34"),
    ("2.5", "PGL_PC6"),
    ("2.5", "PPG_PCG"),
    ("2.5", "PPP_PCB"),
    ("2.5", "PPR_PC1"),
    ("2.5.1", "ORL_O34"),
    ("2.7.1", "ORU_R01"),
    ("2.8.2", "DPR_O48"),
];

/// Every pair of a group and a group it holds, at any depth.
fn held<'n>(nodes: &'n [Node], above: &mut Vec<&'n str>, out: &mut BTreeSet<(&'n str, &'n str)>) {
    for node in nodes {
        if let Node::Group { name, children, .. } = node {
            out.extend(above.iter().map(|holder| (*holder, name.as_str())));
            above.push(name);
            held(children, above, out);
            above.pop();
        }
    }
}

/// The names of every group, at any depth.
fn names<'n>(nodes: &'n [Node], out: &mut BTreeSet<&'n str>) {
    for node in nodes {
        if let Node::Group { name, children, .. } = node {
            out.insert(name.as_str());
            names(children, out);
        }
    }
}

#[test]
fn a_group_holds_another_only_where_the_published_definitions_say_so() {
    let mut against = BTreeSet::new();
    let mut compared = 0_usize;
    for version in &LEGACY.versions {
        for structure in version.structures.values() {
            // The definitions name the variants of one structure `ORU_R01-A` and so on.
            let published: Vec<&[Node]> = MODEL
                .structures
                .iter()
                .filter(|(id, _)| id.split('-').next() == Some(structure.id.as_str()))
                .map(|(_, current)| current.nodes.as_slice())
                .collect();
            if published.is_empty() {
                continue;
            }
            compared = compared.saturating_add(1);
            let mut known = BTreeSet::new();
            let mut allowed = BTreeSet::new();
            for nodes in published {
                names(nodes, &mut known);
                held(nodes, &mut Vec::new(), &mut allowed);
            }
            let mut found = BTreeSet::new();
            held(&structure.nodes, &mut Vec::new(), &mut found);
            if found.iter().any(|(holder, group)| {
                known.contains(holder)
                    && known.contains(group)
                    && !allowed.contains(&(*holder, *group))
            }) {
                against.insert((version.version.as_str(), structure.id.as_str()));
            }
        }
    }
    assert!(compared > 500, "{compared} trees were compared");
    assert_eq!(against, OTHERWISE.iter().copied().collect());
}
