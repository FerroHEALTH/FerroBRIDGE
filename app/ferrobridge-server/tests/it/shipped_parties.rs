// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `[mappings] shipped` with `[cdr] demographic` off: a set runs its
//! clinical contexts, and leaves its party contexts out.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::facade::programs;
use ferrobridge_server::mappings::shipped::Library;
use ferrobridge_server::mappings::shipped::Shipped;

#[test]
fn a_set_without_its_parties_loads_with_no_demographic_api() -> Result<(), Box<dyn Error>> {
    let mut left_out = Vec::new();
    for set in Shipped::all() {
        let alone = set.with_parties(false);
        left_out.extend(alone.left_out());
        assert_eq!(
            0,
            set.left_out().count(),
            "{} leaves nothing out",
            set.name()
        );
        let sets = programs::read_sets(&[alone], None)?;
        let library = Library::of(&sets)?;
        let indexes = library
            .iter()
            .map(|template| (template.id().to_owned(), Arc::clone(template.index())))
            .collect();
        let compiled = programs::compile_sets(&sets, &indexes)?;
        programs::check_parties(&compiled, false)?;
        assert!(!compiled.is_empty(), "{} serves something", set.name());
    }
    left_out.sort_unstable();
    assert_eq!(
        vec![
            "ferrobridge_ehds_health_professional.context.yml",
            "ferrobridge_ehds_organisation.context.yml",
            "ferrobridge_ehds_patient.context.yml",
            "ferrobridge_ehds_patient_v1.context.yml",
            "ferrobridge_ehds_related_person.context.yml",
        ],
        left_out
    );
    Ok(())
}
