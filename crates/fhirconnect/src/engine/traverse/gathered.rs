// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A text that several resources share.
//!
//! The results of a report stand in one event, and an archetype has one comment for
//! all of them. FHIRconnect maps the last entry of a list that ends in one value
//! (`recurrence/TransformingList.adoc`), so of the notes of ten results those of the
//! last one would be left, and nine values would stand without what was doubted about
//! them. A function that takes a whole list and joins reads what the resources before
//! this one wrote into its node beside its own list. No specification governs this:
//! our own design.

use fhir_types::codec::Value;

use crate::engine::traverse::Binding;
use crate::engine::traverse::Held;
use crate::engine::traverse::Run;
use crate::engine::traverse::Written;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::place::TEXT;
use crate::engine::traverse::programmed::above;
use crate::engine::traverse::programmed::admitted;
use crate::engine::traverse::programmed::refusal;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::port::Port;
use crate::tree::element::Table;

impl<T: Table + ?Sized> Run<'_, T> {
    /// Runs the function `code` names over the whole list `entries`, and says whether
    /// it wrote anything.
    ///
    /// Where it joins, the text its node holds already is taken back, joined with the
    /// list and written again as what all of those resources said.
    pub(super) fn gathered_in(
        &mut self,
        mapping: &Mapping,
        (code, ports): (&str, &[Port]),
        entries: &[Value],
        binding: &Binding,
    ) -> Result<bool, EngineError> {
        if !self.seams.functions().joins(code) {
            let entries = Value::Array(entries.to_vec());
            return self.programmed_in(mapping, code, ports, &entries, binding);
        }
        let node = ports
            .iter()
            .find_map(|port| Some((port, admitted(port, TEXT)?)))
            .map(|(port, node)| {
                let positions = above(&binding.openehr, mapping, port, node);
                (node.node().flat_id().clone(), positions)
            });
        let is_at = |written: &Written| {
            node.as_ref().is_some_and(|(flat_id, positions)| {
                written.flat_id == *flat_id && written.positions == *positions
            })
        };
        let earlier = self
            .written
            .iter()
            .position(|written| is_at(written) && text_of(&written.value).is_some())
            .map(|place| self.written.remove(place));
        let held = earlier.as_ref().and_then(|one| text_of(&one.value));
        let joined = self
            .seams
            .functions()
            .join(code, held.as_ref(), entries)
            .map_err(|source| refusal(mapping, code, source))?;
        let wrote = self.programmed_in(mapping, code, ports, &joined, binding)?;
        if let Some(earlier) = earlier
            && let Some(written) = self.written.iter_mut().find(|written| is_at(written))
        {
            written.from.extend(earlier.from);
        }
        Ok(wrote)
    }
}

/// Returns the words of `held`, the text a function wrote, `None` for any other value.
fn text_of(held: &Held) -> Option<Value> {
    let Held::Canonical(ref canonical) = *held else {
        return None;
    };
    let words = canonical.get("value")?.as_str()?;
    Some(Value::String(words.to_owned()))
}
