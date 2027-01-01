// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update of a record that stays under an earlier version of its template.
//!
//! Every version of a composition over an ADL 2 template has the root id of
//! the first one ([`super::binding::as_the_record_stands`]), so the CDR judges
//! an update by the version the record was stored under, and refuses what that
//! has no place for. A sender can leave such an element out, unless R4 requires
//! it: then no update of the record could ever be stored. So an element that R4
//! requires is left out here and told, and the rest is stored. One that R4 does
//! not require stays, and the CDR refuses it by name. So does a modifier element,
//! such as a status, since the rest means something else without it
//! (<https://hl7.org/fhir/R4/conformance-rules.html#isModifier>). What an open slot
//! of the template admits has a place.
//!
//! The record can say the same as such an element in a place of its own, as an
//! earlier release kept the class of a visit in the setting of care. An update
//! cannot correct that there, so one that says something else is refused. No
//! specification governs this: our own design.

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::arrival::Arrival;
use fhirconnect::engine::kept::settled::within;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::resolve::versions::line;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::unplaced::Unplaced;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::PathError;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::facade::handlers::complete::absent_required;
use crate::facade::programs::Loaded;
use crate::facade::request::Inbound;
use crate::mappings::held_template;

use super::Ingest;
use super::Provenance;
use super::Refused;
use super::linked::Linker;
use super::order::just_written;
use super::refusal::engine_refusal;
use super::refusal::held_template_refusal;
use super::refusal::of_another_value;
use super::refusal::unreadable_template;
use super::replace::left_out;
use super::revision::Revision;

/// What a resource maps to: the composition, and the elements of the resource in it.
pub(super) type Built<'a> = (&'a CanonicalComposition, &'a [Arrival]);

/// A resource without what the record has no place for, and what is said of that.
pub(super) type Fitted = (Inbound, Vec<Warning>);

impl Ingest<'_> {
    /// Returns `inbound` as the record that `revision` updates can hold it ([`Ingest::fitted`]),
    /// `None` when it can hold all of it.
    ///
    /// The resource is mapped once to see where each element would stand, and nothing of that
    /// run is stored.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Ingest::fitted`], and that of a resource the program cannot map.
    pub(super) async fn fitting(
        &self,
        inbound: &Inbound,
        program: &Loaded,
        revision: &Revision<'_>,
        provenance: &Provenance,
    ) -> Result<Option<Fitted>, Refused> {
        if earlier(revision.standing, program).is_none() {
            return Ok(None);
        }
        let linked = Linker::default();
        let built = self
            .run_linking(
                program,
                inbound,
                provenance,
                (Some(&linked), None, &just_written()),
            )
            .await
            .map_err(|error| {
                left_out(program, revision, &error).unwrap_or_else(|| engine_refusal(&error))
            })?;
        let built = (&built.composition, built.arrived.as_slice());
        self.fitted(inbound, program, revision, built).await
    }

    /// Returns `inbound`, which `program` maps to `built`, without each element that R4 requires
    /// and that the template of the record `revision` updates has no place for, and says so of
    /// each. `None` when there is none.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the call when the CDR does not give the template, a `500` when
    /// it cannot be read, and a `422` when the record says something else than the element in a
    /// place that the update does not change.
    pub(super) async fn fitted(
        &self,
        inbound: &Inbound,
        program: &Loaded,
        revision: &Revision<'_>,
        built: Built<'_>,
    ) -> Result<Option<Fitted>, Refused> {
        let Some(held) = earlier(revision.standing, program) else {
            return Ok(None);
        };
        let Some(document) = inbound.document().as_object() else {
            return Ok(None);
        };
        let (_source, index) = held_template(&self.client, held)
            .await
            .map_err(|error| held_template_refusal(&error))?;
        let mut unplaced = index.unplaced(built.0);
        unplaced.retain(|one| !index.leaves_open(one));
        let names = without_a_place(program.index(), &unplaced, built)
            .map_err(|error| unreadable_template(&error))?;
        let kind = inbound.resource_type();
        let names: Vec<String> = (document.keys())
            .filter(|name| names.contains(name.as_str()) && is_required(document, name, kind))
            .filter(|name| !is_modifier(name, kind))
            .cloned()
            .collect();
        if names.is_empty() {
            return Ok(None);
        }
        let stands = self.standing_read(program, revision).await?;
        let mut body = document.clone();
        let mut left_out = Vec::new();
        for name in names {
            let sent = body.remove(&name);
            let stated = stands.as_ref().and_then(|stands| stands.get(&name));
            match stated.filter(|stated| is_stated(stated)) {
                Some(stated) if sent.is_some_and(|sent| within(stated, &sent)) => {}
                Some(_) => {
                    let element = format!("{kind}.{name}");
                    let mapped = program.index().template_id();
                    return Err(of_another_value(&element, held, mapped));
                }
                None => left_out.push(name),
            }
        }
        let told = left_out.iter().map(|name| {
            let template = held.to_owned();
            let at = Location::default().with_fhir(format!("{kind}.{name}"));
            Warning::new(Loss::EarlierTemplate { template }, at)
        });
        let told = told.collect();
        let quoted = inbound.quoted().clone();
        let inbound = inbound.clone().unquoted(Value::Object(body), quoted);
        Ok(Some((inbound, told)))
    }
}

/// Returns the template that `standing` stays under, when it is another version than the one
/// `program` writes. A record over an OPT 1.4 template moves to that one.
fn earlier<'a>(standing: &'a Composition, program: &Loaded) -> Option<&'a str> {
    let details = standing.archetype_details.as_ref()?;
    let held = details.template_id.as_ref()?.value.as_str();
    (held != program.index().template_id() && line(held).is_some()).then_some(held)
}

/// Returns the name of each element of the resource whose every value in `built`, a composition
/// of the template of `index`, stands in one of `unplaced`.
fn without_a_place<'a>(
    index: &WebTemplateIndex,
    unplaced: &[Unplaced],
    (composition, arrived): Built<'a>,
) -> Result<BTreeSet<&'a str>, PathError> {
    let (mut out, mut stands) = (BTreeSet::new(), BTreeSet::new());
    for arrival in arrived.iter().filter(|one| one.reference().is_none()) {
        let path = arrival.location().fhir().unwrap_or_default();
        let Some(name) = path.split(['.', '[']).nth(1) else {
            continue;
        };
        for place in arrival.places() {
            let node = index.node_by_flat_id(place.node())?;
            let pointer = index.entry_pointer(composition, node, place.positions())?;
            let is_out = pointer
                .is_some_and(|pointer| unplaced.iter().any(|one| one.holds(pointer.as_str())));
            if is_out {
                out.insert(name);
            } else {
                stands.insert(name);
            }
        }
    }
    Ok(out.difference(&stands).copied().collect())
}

/// Whether `value`, an element of a resource that a record reads as, says something: more than
/// that the value is absent, which an extension alone says.
fn is_stated(value: &Value) -> bool {
    (value.as_object()).is_none_or(|members| members.keys().any(|name| name != "extension"))
}

/// Whether R4 marks the element `name` of the type `kind` as one that modifies the meaning of the
/// resource (`ElementDefinition.isModifier`).
fn is_modifier(name: &str, kind: &str) -> bool {
    SCHEMAS
        .type_named(kind)
        .and_then(|schema| schema.member(name))
        .is_some_and(|member| member.field.is_modifier)
}

/// Whether R4 requires the element `name`, which the resource `document` of the type `kind` has.
fn is_required(document: &Object, name: &str, kind: &str) -> bool {
    let mut without = document.clone();
    without.remove(name);
    absent_required(&without, kind).len() > absent_required(document, kind).len()
}
