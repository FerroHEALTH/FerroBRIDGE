// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The address of a code system the record names by a short name.
//!
//! openEHR keeps a code under an identifier "that is mapped elsewhere to the
//! full URI identifying the terminology" (openEHR BASE Release 1.1.0,
//! Foundation Types, `TERMINOLOGY_CODE.terminology_id`), and FHIRconnect
//! writes that identifier as `Coding.system`, which FHIR R4 defines as the
//! URI of the code system. [`Session::address`] puts the address in its place:
//! the one a published text gives for SNOMED CT, LOINC and ICD-10, or the one
//! the terminology server registers for the name. A name with no address
//! stays as recorded. No specification governs the lookup: our own design.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::PoisonError;
use std::time::Instant;

use eehrxf::terminology::Terminology;
use eehrxf::terminology::TerminologyError;
use eehrxf::terminology::Unwalkable;
use eehrxf::terminology::system;
use fhir_types::codec::Object;

use crate::facade::summary::terminology::Server;
use crate::terminology::Session;
use crate::terminology::cache::Address;

/// Why the code systems of a resource have no answer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AddressError {
    /// The terminology server did not answer the search for a name.
    #[error("the terminology server did not say which code system a name of the record stands for")]
    Terminology(#[from] TerminologyError),
    /// The resource holds an element the R4 element table does not describe.
    #[error("the mapped resource cannot be read")]
    Unwalkable(#[from] Unwalkable),
}

impl Session<'_> {
    /// Gives every coding of `resource`, a resource of type `kind`, whose
    /// system is a name the address of that code system, and answers how many
    /// names stay as recorded for want of one.
    ///
    /// # Errors
    ///
    /// Returns [`AddressError`] for a search the server does not answer and
    /// for a resource that cannot be walked.
    pub async fn address(&self, resource: &mut Object, kind: &str) -> Result<usize, AddressError> {
        let mut addresses: BTreeMap<String, Option<String>> = BTreeMap::new();
        for name in system::names(resource, kind)? {
            let address = self.system_named(&name).await?;
            addresses.insert(name, address);
        }
        if addresses.is_empty() {
            return Ok(0);
        }
        system::rewrite_systems(resource, kind, |name| {
            addresses.get(name).cloned().flatten()
        })?;
        Ok(addresses
            .values()
            .filter(|address| address.is_none())
            .count())
    }

    /// Returns every name the terminology server registers for the code system
    /// of the address `uri` that a read answers as `uri`, `None` with no
    /// terminology server to ask.
    ///
    /// A name the server registers for several addresses stands for none
    /// ([`Session::address`]), so it is not among them.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a search the server did not answer.
    pub(crate) async fn names_of(
        &self,
        uri: &str,
    ) -> Result<Option<Vec<String>>, TerminologyError> {
        let Some(client) = self.client else {
            return Ok(None);
        };
        if let Some(held) = self
            .cache
            .and_then(|cache| cache.names_of(uri, Instant::now()))
        {
            return Ok(Some(held));
        }
        let registered = Server::new(client.clone()).names_registered(uri).await?;
        let mut kept = Vec::with_capacity(registered.len());
        for name in registered {
            if self.system_named(&name).await?.as_deref() == Some(uri) {
                kept.push(name);
            }
        }
        if let Some(cache) = self.cache {
            cache.put_names(uri, &kept, Instant::now());
        }
        Ok(Some(kept))
    }

    /// Returns the address of the code system `name` names, from this
    /// session, the shared cache or the server, in that order.
    async fn system_named(&self, name: &str) -> Result<Option<String>, TerminologyError> {
        if let Some(uri) = system::known(name) {
            return Ok(Some(uri));
        }
        if let Some(held) = self
            .names
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
        {
            return Ok(held.clone());
        }
        let cached = self
            .cache
            .and_then(|cache| cache.system_named(name, Instant::now()));
        let address = if let Some(Address(address)) = cached {
            address
        } else {
            let terminology = self.client.map_or_else(Terminology::none, |client| {
                Terminology::server(Arc::new(Server::new(client.clone())))
            });
            let address = terminology.system_named(name).await?;
            if let (Some(cache), Some(_)) = (self.cache, self.client) {
                cache.put_system(name, address.as_deref(), Instant::now());
            }
            address
        };
        self.names
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_owned(), address.clone());
        Ok(address)
    }
}
