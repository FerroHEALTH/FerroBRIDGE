// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How a mapping path matches a node of a Web Template.

use openehr_am::v2_4::aom2::archetype::archetype_hrid::ArchetypeHrid;
use openehr_am::v2_4::aom2::archetype::archetype_hrid_impl::version_marker;
use openehr_rm::v1_2::paths::PathSegment;
use openehr_rm::v1_2::paths::RmPath;

use crate::template::PathError;

/// Parses one `aqlPath` of a Web Template node.
///
/// The root of a template carries the empty path, which the openEHR path
/// grammar does not spell, so it becomes the path with no segments. That is
/// the one place an empty string is a path: `RmPath::from_str("")` refuses
/// it, so a consumer reads a node's path through
/// [`ResolvedNode::rm_path`](super::ResolvedNode::rm_path) rather than parsing
/// the `aqlPath` string itself.
pub(super) fn parse_aql_path(path: &str) -> Result<RmPath, PathError> {
    if path.is_empty() {
        return Ok(RmPath {
            absolute: true,
            segments: Vec::new(),
        });
    }
    core::str::FromStr::from_str(path).map_err(|source| PathError::MalformedAqlPath {
        aql_path: path.to_owned(),
        source,
    })
}

/// Whether `query` names the node at `node_path`.
pub(super) fn matches_node(query: &RmPath, node_path: &RmPath, name: Option<&str>) -> bool {
    query.segments.len() == node_path.segments.len() && matches_prefix(query, node_path, name)
}

/// Whether `query` reaches through the node at `node_path`.
pub(super) fn matches_ancestor(query: &RmPath, node_path: &RmPath, name: Option<&str>) -> bool {
    query.segments.len() >= node_path.segments.len() && matches_prefix(query, node_path, name)
}

/// Whether the leading segments of `query` match the node at `node_path`.
///
/// The node's own segment compares against the name the template fixes for
/// it. An ancestor segment compares against the name predicate the node's
/// `aqlPath` carries there, which is how a Web Template tells apart two
/// siblings of one node id (Simplified Formats, §Web Template, `aqlPath`).
fn matches_prefix(query: &RmPath, node_path: &RmPath, name: Option<&str>) -> bool {
    let last = node_path.segments.len().saturating_sub(1);
    node_path
        .segments
        .iter()
        .enumerate()
        .all(|(position, node_segment)| {
            query.segments.get(position).is_some_and(|query_segment| {
                let carried = if position == last {
                    name.or(node_segment.predicate.name_value.as_deref())
                } else {
                    node_segment.predicate.name_value.as_deref()
                };
                segment_matches(query_segment, node_segment, carried)
            })
        })
}

/// Whether one segment a mapping writes names one segment a template
/// carries, `name` being the name the template fixes there.
///
/// This is the one segment rule every mapping language of the workspace
/// matches a written path against a template with:
///
/// - a descendant step (`//`) names no template segment, and the attributes
///   must be the same;
/// - a node id the mapping writes must be the one the template carries,
///   compared by [`node_id_matches`]; a segment that writes none names every
///   node of its attribute, as a path segment with no predicate does
///   (openEHR BASE Release 1.2.0 §Paths and Locators);
/// - a name or a position is compared only when both sides carry one.
///
/// No specification governs the last rule: our own design, a name or
/// position predicate over a node whose template fixes none selects an
/// instance at runtime.
#[must_use]
pub fn segment_matches(written: &PathSegment, carried: &PathSegment, name: Option<&str>) -> bool {
    if written.descendant || written.attribute != carried.attribute {
        return false;
    }
    if let Some(wanted) = written.predicate.archetype_node_id.as_deref()
        && !carried
            .predicate
            .archetype_node_id
            .as_deref()
            .is_some_and(|held| node_id_matches(wanted, held))
    {
        return false;
    }
    let name = match (written.predicate.name_value.as_deref(), name) {
        (Some(wanted), Some(held)) => wanted == held,
        _ => true,
    };
    let position = match (written.predicate.position, carried.predicate.position) {
        (Some(wanted), Some(held)) => wanted == held,
        _ => true,
    };
    name && position
}

/// Whether a node-id predicate matches a node id the template carries.
///
/// An at-code is compared exactly. An archetype id is compared in its
/// interface form, which is what the Simplified Formats specification carries
/// in an `aqlPath` predicate and what a mapping file writes, namespace
/// included: "a namespace is never a wildcard" (BASE `master07-referencing.adoc`
/// §Referencing). A mapping
/// language that names an archetype outside a path compares it the same way,
/// which is why this is public.
#[must_use]
pub fn node_id_matches(wanted: &str, carried: &str) -> bool {
    wanted == carried || interface_form(wanted) == interface_form(carried)
}

/// Returns the release version an archetype identifier carries below its
/// major, `None` when it carries only the interface form.
///
/// An ADL 2 archetype identifier ends in the archetype's own release version
/// (`openEHR-EHR-EVALUATION.note.v1.4.1`), whose major is the `vN` the
/// interface form keeps (openEHR AM Release-2.x, §Archetype Identification,
/// <https://specifications.openehr.org/releases/AM/latest/Overview.html>). A
/// template served over the ADL 1.4 route carries the interface form alone and
/// so states no release version.
#[must_use]
pub fn archetype_release_version(id: &str) -> Option<&str> {
    // NOTE: a node id that is no archetype HRID (a local `at` code) legitimately carries no release version.
    id.parse::<ArchetypeHrid>().ok()?;
    let version = id.get(version_marker(id)? + 2..)?;
    version.contains('.').then_some(version)
}

/// Returns the interface form of an archetype identifier.
///
/// The interface form keeps the namespace and drops every version part below
/// the major (AM `ARCHETYPE_HRID.semantic_id`):
/// `org.example::openEHR-EHR-EVALUATION.note.v1.2.3` reads
/// `org.example::openEHR-EHR-EVALUATION.note.v1`. A local code carries
/// neither, so it is returned unchanged.
fn interface_form(id: &str) -> String {
    // NOTE: a node id that is no archetype HRID (a local `at` code) legitimately is its own form.
    id.parse::<ArchetypeHrid>()
        .map_or_else(|_| id.to_owned(), |hrid| hrid.semantic_id())
}

#[cfg(test)]
mod tests {
    use openehr_rm::v1_2::paths::RmPath;

    use super::archetype_release_version;
    use super::interface_form;
    use super::matches_node;
    use super::node_id_matches;
    use super::parse_aql_path;

    fn path(rendered: &str) -> RmPath {
        parse_aql_path(rendered).expect("a well-formed path")
    }

    #[test]
    fn only_a_full_archetype_id_carries_a_release_version() {
        assert_eq!(
            archetype_release_version("openEHR-EHR-EVALUATION.note.v1.4.1"),
            Some("1.4.1")
        );
        assert_eq!(
            archetype_release_version("org.example::openEHR-EHR-ACTION.consent.v0.0.1-alpha"),
            Some("0.0.1-alpha")
        );
        assert_eq!(
            archetype_release_version("openEHR-EHR-EVALUATION.note.v1"),
            None
        );
        assert_eq!(archetype_release_version("at0001"), None);
    }

    #[test]
    fn an_archetype_id_matches_in_its_interface_form() {
        assert!(node_id_matches(
            "openEHR-EHR-EVALUATION.note.v1.0.0",
            "openEHR-EHR-EVALUATION.note.v1"
        ));
        // BASE master07-referencing.adoc §Referencing: "a namespace is never a
        // wildcard", so a namespaced reference names no legacy id without one.
        assert!(!node_id_matches(
            "org.example::openEHR-EHR-EVALUATION.note.v1.0.0",
            "openEHR-EHR-EVALUATION.note.v1"
        ));
        assert!(node_id_matches(
            "org.example::openEHR-EHR-EVALUATION.note.v1.0.0",
            "org.example::openEHR-EHR-EVALUATION.note.v1"
        ));
        assert!(!node_id_matches(
            "openEHR-EHR-EVALUATION.note.v2",
            "openEHR-EHR-EVALUATION.note.v1"
        ));
        assert_eq!(interface_form("at0001"), "at0001");
    }

    #[test]
    fn a_positional_predicate_selects_an_instance_and_not_a_node() {
        // BASE master11-paths, Using Positional Parameters: the position stands
        // alone or joins the node id as a conjunct; it never changes which node
        // a path names, only which instance of it.
        let node = path("/content[openEHR-EHR-EVALUATION.note.v1]/data[at0001]/items[at0002]");
        let alone = path("/content[openEHR-EHR-EVALUATION.note.v1]/data[at0001]/items[2]");
        let joined =
            path("/content[openEHR-EHR-EVALUATION.note.v1]/data[at0001]/items[at0002 and 2]");
        assert!(matches_node(&alone, &node, None));
        assert!(matches_node(&joined, &node, None));
        assert_eq!(
            joined.segments.last().and_then(|s| s.predicate.position),
            Some(2)
        );
    }

    #[test]
    fn a_name_predicate_refuses_a_node_with_another_fixed_name() {
        let node = path("/data[at0001]/items[at0002]");
        let query = path("/data[at0001]/items[at0002 and name/value='systolic']");
        assert!(matches_node(&query, &node, Some("systolic")));
        assert!(!matches_node(&query, &node, Some("diastolic")));
        assert!(matches_node(&query, &node, None));
    }

    #[test]
    fn a_name_predicate_on_an_ancestor_selects_the_sibling_it_names() {
        let street = path(
            "/data[at0001]/items[openEHR-EHR-CLUSTER.address.v1,'Street']/items[at0010]/value",
        );
        let postal = path(
            "/data[at0001]/items[openEHR-EHR-CLUSTER.address.v1,'Postal']/items[at0010]/value",
        );
        let query = path(
            "/data[at0001]/items[openEHR-EHR-CLUSTER.address.v1 and name/value='Street']/items[at0010]/value",
        );
        assert!(matches_node(&query, &street, None));
        assert!(!matches_node(&query, &postal, None));
        let unnamed =
            path("/data[at0001]/items[openEHR-EHR-CLUSTER.address.v1]/items[at0010]/value");
        assert!(matches_node(&unnamed, &street, None));
        assert!(matches_node(&unnamed, &postal, None));
    }

    #[test]
    fn a_shorter_or_longer_path_is_not_the_node() {
        let node = path("/data[at0001]/items[at0002]");
        assert!(!matches_node(&path("/data[at0001]"), &node, None));
        assert!(!matches_node(
            &path("/data[at0001]/items[at0002]/value"),
            &node,
            None
        ));
    }
}
