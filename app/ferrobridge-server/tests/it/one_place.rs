// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where a shipped mapping lets a FHIR list end in one openEHR value.
//!
//! FHIRconnect maps the last entry of such a list
//! (`recurrence/TransformingList.adoc`), so a second dose, note or flag would
//! go. The facade refuses a write that loses one, and this list names each
//! place where that can happen, so no new one comes in unseen (no
//! specification governs it: our own design).

use std::collections::BTreeSet;
use std::error::Error;
use std::path::Path;

use ferrobridge_server::mappings;
use ferrobridge_server::mappings::Selection;
use ferrobridge_server::mappings::shipped::Shipped;
use ferrobridge_server::mappings::tree::Tree;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::MappingFunctions as _;
use fhirconnect::model::ast::keyword::DataType;
use fhirconnect::resolve::program::mapping::Derived;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::program::target::FhirTarget;
use fhirconnect::resolve::program::target::OpenehrTarget;
use fhirconnect::tree::element::Move;

/// The mapping set of a site, which the load asks for beside the shipped ones.
const SITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/fixtures");

/// Returns the lists `target` steps through, as the path up to each.
fn lists(target: &FhirTarget) -> Vec<String> {
    let mut walked = format!("{}{}", target.level(), target.resolved().resource());
    let mut found = Vec::new();
    for step in target.resolved().moves() {
        match step {
            Move::Member(field) => {
                walked = format!("{walked}.{}", field.key());
                if field.repeats() {
                    found.push(walked.clone());
                }
            }
            Move::Choice { field, .. } => walked = format!("{walked}.{}", field.key()),
            // One url names one entry, so an extension is no list here.
            Move::Extension { url, .. } => walked = format!("{walked}.extension({url})"),
            Move::Ordinal(_) | Move::Index(_) => {
                found.pop();
            }
            Move::Predicate(_) | Move::Resolve { .. } => {}
        }
    }
    found
}

/// What the mappings above one mapping bound.
#[derive(Clone, Default)]
struct Bound {
    /// The FHIR lists they took entries of.
    lists: BTreeSet<String>,
    /// How many openEHR lists and repeating nodes they wrote entries of.
    axes: usize,
    /// The list whose entries have no place of their own yet.
    waiting: Option<String>,
}

impl Bound {
    /// Returns what is bound below a mapping of `fhir` to `openehr`.
    fn below(&self, fhir: Option<&FhirTarget>, openehr: Option<&OpenehrTarget>) -> Self {
        let mut next = self.clone();
        let mut entered = None;
        for list in fhir.map_or_default(lists) {
            if next.lists.insert(list.clone()) {
                entered = Some(list);
            }
        }
        let axes = openehr.map_or(0, |target| {
            target.occurrences().len() + target.lists().len()
        });
        if axes > next.axes {
            next.axes = axes;
            next.waiting = None;
        } else if entered.is_some() {
            next.waiting = entered;
        }
        next
    }
}

/// Collects each place where `mappings`, below what `bound` holds, let a list
/// end in one value.
fn narrows(context: &str, mappings: &[Mapping], bound: &Bound, found: &mut BTreeSet<String>) {
    for mapping in mappings {
        let inward = mapping
            .direction()
            .is_none_or(|only| only == fhirconnect::model::ast::keyword::Direction::FhirToOpenehr);
        if !inward {
            continue;
        }
        let next = bound.below(mapping.fhir(), mapping.openehr());
        let writes = match mapping.method() {
            Method::Value => {
                !mapping.manual().is_empty()
                    || (mapping.data_type() != Some(DataType::None)
                        && !matches!(mapping.derived(), Some(Derived::Anchor))
                        && mapping.fhir().is_some())
            }
            Method::Programmed { code, .. } => !Library.takes_whole_list(code),
            Method::Slot { mappings, .. }
            | Method::SlotContext { mappings, .. }
            | Method::Reference { mappings, .. } => {
                narrows(context, mappings, &next, found);
                false
            }
            Method::Link { .. } | Method::Participation { .. } => false,
        };
        if writes && let (Some(list), Some(target)) = (next.waiting.as_ref(), mapping.openehr()) {
            let chosen = if mapping.fhir_condition().is_some() {
                " (one is chosen by a condition)"
            } else {
                ""
            };
            found.insert(format!(
                "{context}: {} takes {} into {}{}{chosen}",
                mapping.name(),
                list.trim_start_matches(|digit: char| digit.is_ascii_digit()),
                target.node().aql_path().as_str(),
                if target.tail().segments.is_empty() {
                    String::new()
                } else {
                    format!("/{}", target.tail())
                },
            ));
        }
        narrows(context, mapping.followed_by(), &next, found);
    }
}

#[tokio::test]
async fn no_new_list_of_a_shipped_set_ends_in_one_value() -> Result<(), Box<dyn Error>> {
    let sets: Vec<Shipped> = Shipped::all().collect();
    let templates = tempfile::tempdir()?;
    std::fs::write(
        templates.path().join("diagnose.opt"),
        ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
    )?;
    let own = Tree::read(ferrobridge_server::walk::mapping_files(Path::new(SITE))?)?;
    let programs = mappings::load_selection(Selection {
        own: Some((Path::new(SITE), &own)),
        shipped: &sets,
        templates: Some(templates.path()),
        cdr: None,
    })
    .await?;
    let mut found = BTreeSet::new();
    for program in programs.programs() {
        let root = program.inbound_root();
        let bound = Bound {
            axes: root.axes().len(),
            ..Bound::default()
        };
        narrows(
            program.context().as_str(),
            root.mappings(),
            &bound,
            &mut found,
        );
    }
    for line in &found {
        println!("NARROW {line}");
    }
    let known: BTreeSet<String> = KNOWN.iter().map(ToString::to_string).collect();
    assert_eq!(known, found);
    Ok(())
}

/// Each place a shipped set lets a list end in one value.
const KNOWN: [&str; 0] = [];
