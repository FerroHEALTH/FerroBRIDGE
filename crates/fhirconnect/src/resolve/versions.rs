// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The versions of one template a mapping reads.
//!
//! A CDR keeps a template for good once a record names it, so a template
//! whose content changes gets a new version and the records under the earlier
//! one stay. openEHR AM Identification §4.4.3 calls a change that adds nodes
//! or widens a constraint non-breaking and gives it a minor version; a change
//! that "prevents data created by the previous release of the artefact
//! validating against the new version" is breaking and gets a major one
//! (§4.4.2). So a mapping over one minor version reads the records of every
//! other with the same major version. What only a later version holds, a
//! mapping over an earlier one reads past without a word, so nothing is written over such a record.

/// The earlier versions of each shipped OPT 1.4 template, after the present one.
///
/// The id of an OPT 1.4 template is a name without a rule for its versions, so nothing
/// follows from the id of a site's own. A pair stands here only when the present version
/// adds to the earlier one, so a mapping over it reads every record under that. No
/// specification governs this: our own design.
const EARLIER: [(&str, &str); 1] = [(
    "ferrobridge_laboratory_report.v1.1.0",
    "ferrobridge_laboratory_report.v1.0.0",
)];

/// Returns the earlier versions of the shipped OPT 1.4 template `present`.
pub fn earlier(present: &str) -> impl Iterator<Item = &'static str> {
    let of = EARLIER.iter().filter(move |(one, _)| *one == present);
    of.map(|(_, earlier)| *earlier)
}

/// Returns the start every version of the template `id` with its major version
/// shares, `openEHR-EHR-COMPOSITION.report.v1.` for its `v1.1.0`.
///
/// It is `None` for an id that states no version in that form, as an OPT 1.4
/// id may.
#[must_use]
pub fn line(id: &str) -> Option<&str> {
    let (stem, version) = id.rsplit_once(".v")?;
    let mut parts = version.split('.');
    let major = parts.next()?;
    let numbers = [major, parts.next()?, parts.next()?];
    let numeric = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !stem.starts_with("openEHR-") || parts.next().is_some() || !numbers.into_iter().all(numeric)
    {
        return None;
    }
    // The stem, `.v`, the major version and the dot after it.
    let end = stem.len().checked_add(major.len())?.checked_add(3)?;
    id.get(..end)
}

/// Whether a mapping over the template `mapped` reads a record of the
/// template `stored`: the same one, another version of it with the same major
/// version, or an earlier version of a shipped OPT 1.4 template.
#[must_use]
pub fn reads(mapped: &str, stored: &str) -> bool {
    mapped == stored
        || line(mapped).is_some_and(|major| line(stored) == Some(major))
        || EARLIER.contains(&(mapped, stored))
}

/// Whether the template `one` has a later minor version than the template `other` with the same
/// major version, so it can hold what `other` has no place for (openEHR AM Identification
/// §4.4.3).
#[must_use]
pub fn is_later(one: &str, other: &str) -> bool {
    let minor = |id: &str| {
        let (minor, _patch) = id.strip_prefix(line(id)?)?.split_once('.')?;
        minor.parse::<u64>().ok()
    };
    line(one).is_some_and(|major| line(other) == Some(major)) && minor(one) > minor(other)
}

#[cfg(test)]
mod tests {
    use super::{is_later, line, reads};

    const SUMMARY: &str = "openEHR-EHR-COMPOSITION.summary.v1.1.0";

    #[test]
    fn a_mapping_reads_every_version_with_its_major_version() {
        assert_eq!(Some("openEHR-EHR-COMPOSITION.summary.v1."), line(SUMMARY));
        assert!(reads(SUMMARY, SUMMARY));
        for held in [
            "openEHR-EHR-COMPOSITION.summary.v1.0.0",
            "openEHR-EHR-COMPOSITION.summary.v1.2.0",
        ] {
            assert!(reads(SUMMARY, held), "{held}");
        }
        for other in [
            "openEHR-EHR-COMPOSITION.summary.v2.0.0",
            "openEHR-EHR-COMPOSITION.summary.v11.0.0",
            "openEHR-EHR-COMPOSITION.summary_long.v1.0.0",
        ] {
            assert!(!reads(SUMMARY, other), "{other}");
        }
    }

    #[test]
    fn a_shipped_opt14_template_reads_the_records_of_its_earlier_version_and_not_the_reverse() {
        let (earlier, present) = (
            "ferrobridge_laboratory_report.v1.0.0",
            "ferrobridge_laboratory_report.v1.1.0",
        );
        assert!(reads(present, earlier));
        assert!(!reads(earlier, present));
        assert!(!reads(present, "ferrobridge_laboratory_report.v2.0.0"));
    }

    #[test]
    fn a_later_minor_version_is_later_by_its_number_and_only_of_its_own_line() {
        let of = |version: &str| format!("openEHR-EHR-COMPOSITION.summary.v{version}");
        for (one, other) in [("1.2.0", "1.1.0"), ("1.10.0", "1.9.0")] {
            assert!(is_later(&of(one), &of(other)), "{one} {other}");
            assert!(!is_later(&of(other), &of(one)), "{other} {one}");
        }
        assert!(!is_later(&of("1.1.1"), SUMMARY), "a patch adds nothing");
        assert!(!is_later(&of("2.0.0"), SUMMARY), "another line");
        assert!(!is_later("ferrobridge_laboratory_report.v1.1.0", SUMMARY));
    }

    #[test]
    fn an_id_with_no_such_version_is_read_as_it_stands() {
        for id in [
            "KDS_Laborbericht",
            "ferrobridge_laborbericht.v1.0.0",
            "openEHR-EHR-COMPOSITION.summary.v1",
            "openEHR-EHR-COMPOSITION.summary.v1.0.0-rc.1",
        ] {
            assert_eq!(None, line(id), "{id}");
            assert!(reads(id, id), "{id}");
        }
        assert!(!reads(
            "ferrobridge_laborbericht.v1.0.0",
            "ferrobridge_laborbericht.v1.1.0"
        ));
    }
}
