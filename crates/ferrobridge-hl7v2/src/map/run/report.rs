// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The results a report holds.
//!
//! The abstract message syntax puts the OBX segments of one order in the
//! group of its OBR (HL7 v2.5.1 §7.3.1), and that place is all that says which
//! report a result belongs to. The guide writes no `DiagnosticReport.result`
//! and leaves the relations between a message's resources to the implementer
//! (`mapping_guidelines.md`), so the references are our own design.

use fhir_types::codec::Value;

use crate::map::RowRef;
use crate::map::run::{Base, Pending, Run, Visit};
use crate::parse::Location;

/// The group whose OBX segments describe a specimen and are no result of the
/// report beside it.
const SPECIMEN: &str = "SPECIMEN";

/// One report, with the group instance its OBR stands in.
#[derive(Debug, Clone)]
pub(super) struct Report {
    group: String,
    key: Vec<usize>,
    resource: usize,
}

/// One Observation an OBX made, with where the OBX stands.
#[derive(Debug, Clone)]
pub(super) struct Finding {
    code: String,
    key: Vec<usize>,
    resource: usize,
    at: Location,
    row: RowRef,
}

impl Report {
    /// Whether `finding` stands in this report's own group, at any depth
    /// outside a specimen's.
    fn holds(&self, finding: &Finding) -> bool {
        finding.key.starts_with(&self.key)
            && finding
                .code
                .strip_prefix(self.group.as_str())
                .and_then(|below| below.strip_prefix('.'))
                .is_some_and(|below| below.split('.').all(|group| group != SPECIMEN))
    }
}

impl Run<'_> {
    /// Remembers `resource`, which the segment of `visit` made at its root,
    /// when it is a report or a result.
    pub(super) fn placed_in(
        &mut self,
        visit: &Visit<'_>,
        (resource, resource_type): (usize, &str),
        at: &Location,
        row: &RowRef,
    ) {
        let Some((group, segment)) = visit.code.rsplit_once('.') else {
            return;
        };
        match (segment, resource_type) {
            ("OBR", "DiagnosticReport") => self.reports.push(Report {
                group: String::from(group),
                key: visit.key.clone(),
                resource,
            }),
            ("OBX", "Observation") => self.findings.push(Finding {
                code: visit.code.clone(),
                key: visit.key.clone(),
                resource,
                at: at.clone(),
                row: row.clone(),
            }),
            _ => {}
        }
    }

    /// Refers each report to the results of its own group, in message order.
    pub(super) fn results(&mut self) {
        let reports = core::mem::take(&mut self.reports);
        let findings = core::mem::take(&mut self.findings);
        for report in &reports {
            let root = Base {
                resource: report.resource,
                slots: Vec::new(),
            };
            let mut referred = Vec::new();
            for finding in findings.iter().filter(|finding| report.holds(finding)) {
                if referred.contains(&finding.resource) {
                    continue;
                }
                referred.push(finding.resource);
                let Some(result) = self.resources.get(finding.resource) else {
                    continue;
                };
                let value = Pending::Ready(Value::String(result.full_url.clone()));
                let leaf = root
                    .child("result", &finding.resource.to_string())
                    .child("reference", "");
                self.write(&leaf, value, &finding.at, &finding.row, false);
            }
        }
    }
}
