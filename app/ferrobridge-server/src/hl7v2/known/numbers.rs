// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The order number a vaccination gets that was stored without one.
//!
//! A sender that says two doses alike without a number (ORC-3) is asked for their
//! numbers. The first number that comes for the one that stands becomes its number,
//! so the second is another dose. No specification governs this: our own design.

use std::collections::BTreeMap;

use super::doses::{self, Said};
use super::{Settling, Standing, row};
use crate::facade::Facade;
use crate::identity::placed::{self, Digest, Key};
use crate::identity::store::StoreError;
use crate::identity::vaccination::Vaccinations;

/// The numbers a message brings for vaccinations that stand without one, by the row
/// each stands in and its logical id.
#[derive(Debug, Default)]
pub(super) struct Numbers(BTreeMap<Key, BTreeMap<String, Digest>>);

impl Numbers {
    /// Gives the first vaccination of `standing` that says the same as `one` and has no
    /// number the number of `one`.
    pub(super) fn take(&mut self, standing: &mut Standing, one: &Said) {
        if let Some(dose) = doses::take_number(&mut standing.doses, one)
            && let Some(stood) = standing.stood.get(&dose.immunization)
            && let Some(number) = dose.number.clone()
        {
            let of_row = self.0.entry(stood.key.clone()).or_default();
            of_row.insert(dose.immunization.clone(), number);
        }
    }
}

impl Settling<'_> {
    /// Writes the numbers the message brings into the rows of the vaccinations that
    /// stand without one.
    ///
    /// Answers `false` when another replica changed one of the rows meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a row cannot be read or written.
    pub(in crate::hl7v2) async fn number(&self, facade: &Facade) -> Result<bool, StoreError> {
        for (key, numbers) in &self.numbers.0 {
            let (after, mut held) = row::<Vaccinations>(facade, key).await?;
            for dose in held.doses.iter_mut().filter(|dose| dose.number.is_none()) {
                dose.number = numbers.get(&dose.immunization).cloned();
            }
            if !placed::write(facade.store(), key, &held, after).await? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
