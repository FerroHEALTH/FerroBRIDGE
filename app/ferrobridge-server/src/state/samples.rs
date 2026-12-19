// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the operator's sample runs and test cases read from the state: the
//! OMOP dry run and the test cases of the state store.

use std::sync::Arc;

use super::AppState;

impl AppState {
    /// Returns this state answering the operator's OMOP dry runs through
    /// `dry_run`.
    #[must_use]
    pub fn with_dry_run(mut self, dry_run: Arc<crate::etl::dry_run::DryRun>) -> Self {
        self.dry_run = Some(dry_run);
        self
    }

    /// Returns the OMOP dry run, when the bridge has a CDM vocabulary and an
    /// `[etl]` section.
    #[must_use]
    pub const fn dry_run(&self) -> Option<&Arc<crate::etl::dry_run::DryRun>> {
        self.dry_run.as_ref()
    }

    /// Returns this state keeping its test cases in `store`.
    #[must_use]
    pub fn with_test_cases(mut self, store: &crate::store::Store) -> Self {
        self.test_cases = Some(Arc::new(crate::mappings::test_cases::TestCases::new(store)));
        self
    }

    /// Returns the test cases, when `[state]` is configured.
    #[must_use]
    pub const fn test_cases(&self) -> Option<&Arc<crate::mappings::test_cases::TestCases>> {
        self.test_cases.as_ref()
    }

    /// Returns this state validating over `packages`, the package set of
    /// `[facade] packages`.
    #[must_use]
    pub fn with_packages(mut self, packages: Arc<ferrobridge_validator::set::PackageSet>) -> Self {
        self.packages = Some(packages);
        self
    }

    /// Returns the package set of `[facade] packages`, when configured.
    #[must_use]
    pub const fn packages(&self) -> Option<&Arc<ferrobridge_validator::set::PackageSet>> {
        self.packages.as_ref()
    }
}
