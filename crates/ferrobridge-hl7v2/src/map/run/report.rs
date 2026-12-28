// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The results a report holds, and the specimens they were measured on.
//!
//! The abstract message syntax puts the OBX segments of one order in the
//! group of its OBR (HL7 v2.5.1 §7.3.1), and that place is all that says which
//! report a result belongs to. It puts a specimen below its order (§7.3.1) or
//! an order below its specimen (§7.3.7). The guide writes no
//! `DiagnosticReport.result` and no `DiagnosticReport.specimen`, and leaves
//! the relations between a message's resources to the implementer
//! (`mapping_guidelines.md`), so the references are our own design.

use fhir_types::codec::Value;

use crate::map::RowRef;
use crate::map::run::{Base, Pending, Run, Visit};
use crate::parse::{Field, Location, Segment};

/// The group whose OBX segments describe a specimen and are no result of the
/// report beside it.
const SPECIMEN: &str = "SPECIMEN";

/// Where a segment stands: its group, as the path of group names, and the
/// instance of each group on that path.
#[derive(Debug, Clone)]
struct Place {
    group: String,
    key: Vec<usize>,
}

impl Place {
    /// The names of the groups between this group instance and `other`, empty
    /// for the same instance; `None` when `other` does not stand in it.
    fn below<'o>(&self, other: &'o Self) -> Option<&'o str> {
        let names = other.group.strip_prefix(self.group.as_str())?;
        let names = match names.strip_prefix('.') {
            Some(names) => names,
            None if names.is_empty() => names,
            None => return None,
        };
        other.key.starts_with(&self.key).then_some(names)
    }
}

/// One report, with the place of its OBR.
#[derive(Debug, Clone)]
pub(super) struct Report {
    place: Place,
    resource: usize,
}

/// What a report refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// An Observation an OBX made.
    Result,
    /// A Specimen an SPM made, or an OBR that names its specimen.
    Specimen,
}

impl Kind {
    /// The element of the report that refers to it.
    const fn element(self) -> &'static str {
        match self {
            Self::Result => "result",
            Self::Specimen => "specimen",
        }
    }
}

/// One resource a report may refer to, with where its segment stands.
#[derive(Debug, Clone)]
pub(super) struct Finding {
    kind: Kind,
    place: Place,
    pub(super) resource: usize,
    at: Location,
    row: RowRef,
}

impl Finding {
    /// Whether this is the result of the OBX at `sequence`, from one.
    pub(super) fn is_of_result(&self, sequence: usize) -> bool {
        self.kind == Kind::Result && self.at.sequence == sequence
    }
}

impl Report {
    /// Whether this report refers to `finding`: a result of its own group, at
    /// any depth outside a specimen's, or a specimen whose group is the
    /// report's, stands in it, or holds it.
    fn refers_to(&self, finding: &Finding) -> bool {
        let below = self.place.below(&finding.place);
        match finding.kind {
            Kind::Result => {
                below.is_some_and(|below| below.split('.').all(|group| group != SPECIMEN))
            }
            Kind::Specimen => below.is_some() || finding.place.below(&self.place).is_some(),
        }
    }
}

impl Run<'_> {
    /// Remembers `resource`, which `segment` made at its root in the place of
    /// `visit`, when it is a report, a result or a specimen.
    pub(super) fn placed_in(
        &mut self,
        (visit, segment): (&Visit<'_>, &Segment),
        (resource, resource_type): (usize, &str),
        at: &Location,
        row: &RowRef,
    ) {
        let Some((group, id)) = visit.code.rsplit_once('.') else {
            return;
        };
        let place = Place {
            group: String::from(group),
            key: visit.key.clone(),
        };
        let kind = match (id, resource_type) {
            ("OBR", "DiagnosticReport") => {
                self.reports.push(Report { place, resource });
                return;
            }
            ("OBX", "Observation") => Kind::Result,
            ("SPM", "Specimen") => Kind::Specimen,
            // NOTE: the guide makes a Specimen of every OBR, from its times and its number, and
            // OBR-15 (HL7 v2.5.1 §7.4.1.15) is what names one.
            ("OBR", "Specimen") if segment.field(15).is_some_and(Field::is_valued) => {
                Kind::Specimen
            }
            _ => return,
        };
        self.findings.push(Finding {
            kind,
            place,
            resource,
            at: at.clone(),
            row: row.clone(),
        });
    }

    /// Refers each report to the results and the specimens of its own order,
    /// in message order.
    pub(super) fn relations(&mut self) {
        let reports = core::mem::take(&mut self.reports);
        let findings = core::mem::take(&mut self.findings);
        for report in &reports {
            let root = Base {
                resource: report.resource,
                slots: Vec::new(),
            };
            let mut referred = Vec::new();
            for finding in findings.iter().filter(|finding| report.refers_to(finding)) {
                if referred.contains(&finding.resource) {
                    continue;
                }
                referred.push(finding.resource);
                let Some(target) = self.resources.get(finding.resource) else {
                    continue;
                };
                let value = Pending::Ready(Value::String(target.full_url.clone()));
                let leaf = root
                    .child(finding.kind.element(), &finding.resource.to_string())
                    .child("reference", "");
                self.write(&leaf, value, &finding.at, &finding.row, false);
            }
        }
    }
}
