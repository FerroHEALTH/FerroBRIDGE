// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which segments and fields of a message are asked for in the record, and which
//! say nothing that a reader of the record misses. No specification governs this:
//! our own design.

use ferrobridge_hl7v2::parse::Segment;

/// The segments that are of the message and say nothing of the patient's care.
pub(super) const ENVELOPE: [&str; 9] = [
    "MSH", "SFT", "UAC", "EVN", "MSA", "ERR", "DSC", "ADD", "MRG",
];

/// The segments that say who the patient, the relatives and the payers are.
/// The patient index keeps the patient, and of the others only the fields in
/// [`CARE`] are named.
pub(super) const ADMINISTRATIVE: [&str; 10] = [
    "PID", "PD1", "NK1", "GT1", "IN1", "IN2", "IN3", "UB1", "UB2", "BLG",
];

/// The segments of the visit.
pub(super) const VISIT: [&str; 2] = ["PV1", "PV2"];

/// The segments of an order and its specimen, of which the record holds the
/// numbers and the times in more places than one resource.
pub(super) const ORDER: [&str; 2] = ["OBR", "SPM"];

/// The fields that touch the care or the privacy of the patient, by the
/// definitions of HL7 v2.5.1 chapters 3 and 6. They are named wherever they
/// stand, also in a message that only repeats its visit.
pub(super) const CARE: [(&str, &[usize]); 5] = [
    ("PV1", &[15, 16, 36, 38]),
    (
        "PV2",
        &[
            3, 4, 12, 14, 15, 21, 27, 29, 33, 37, 39, 40, 41, 42, 43, 44, 45, 49, 50,
        ],
    ),
    ("PD1", &[1, 2, 6, 7, 8, 11, 13, 15, 18, 22]),
    ("NK1", &[7, 17]),
    ("IN1", &[27]),
];

/// The fields of an order, its result and its specimen that change how a result is
/// read, by HL7 v2.5.1 §7.4.1 to §7.4.3. They are asked for one by one, since the
/// rest of the segment can stand without them.
///
/// - `OBR`: the volume, the danger code, the clinical information, the reason, the
///   collector's comment, the modifier of the procedure, and what the placer and the
///   filler add to the test, such as its side or the position of the patient.
/// - `OBX`: the probability, whether the normal range is one of an age, a sex or a race
///   (OBX-10), the site that was observed and the mood.
/// - `SPM`: the modifier of the type, the additives, the modifier of the source site,
///   the collection site, the amount, the description, the risk, whether it is there,
///   why it was rejected, its quality, whether it suits the test, its condition, and
///   the type and the condition of its container.
/// - `NTE`: who the comment is from and what kind of comment it is (§2.15.10).
pub(super) const OF_A_RESULT: [(&str, &[usize]); 4] = [
    ("OBR", &[9, 12, 13, 31, 39, 45, 46, 47]),
    ("OBX", &[9, 10, 20, 22]),
    (
        "SPM",
        &[5, 6, 9, 10, 12, 14, 16, 20, 21, 22, 23, 24, 27, 28],
    ),
    ("NTE", &[2, 4]),
];

/// The fields of an allergy that are asked for one by one, by HL7 v2.5.1 §3.4.6 and
/// §3.4.7: all but the place, the allergen and the action.
pub(super) const OF_AN_ALLERGY: [(&str, &[usize]); 2] = [
    ("AL1", &[2, 4, 5, 6]),
    (
        "IAM",
        &[2, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20],
    ),
];

/// The position of the specimen source in an OBR (HL7 v2.5.1 §7.4.1.15), which names
/// the specimen where no SPM does.
pub(in crate::hl7v2) const SOURCE: usize = 15;

/// The components of the specimen source that are asked for one by one, each with the
/// element it is mapped to: the type, the additives, the collection method, the body site,
/// the modifier of that site, which the guide maps nowhere, and that of the method.
pub(super) const OF_A_SOURCE: [(usize, Option<&str>); 6] = [
    (1, Some("Specimen.type")),
    (2, Some("Specimen.container")),
    (3, Some("Specimen.collection.method")),
    (4, Some("Specimen.collection.bodySite")),
    (5, None),
    (6, Some("Specimen.condition")),
];

/// The components of the specimen source that an SPM says too, each with its field there:
/// the type, the collection method and the body site.
pub(super) const IN_AN_SPM: [(usize, usize); 3] = [(1, 4), (3, 7), (4, 8)];

/// The codes that say nothing out of the ordinary, by field, with the HL7 table they
/// are of: no additive, a specimen that is there, of excellent or good quality, that
/// is preferred or appropriate, a generic normal range, an observation that was made,
/// a contact whose role is unknown, and a comment of the laboratory itself that is a
/// remark.
const ORDINARY: [(&str, usize, &str, &[&str]); 9] = [
    ("SPM", 6, "HL70371", &["NONE"]),
    ("SPM", 20, "HL70136", &["Y"]),
    ("SPM", 22, "HL70491", &["E", "G"]),
    ("SPM", 23, "HL70492", &["A", "P"]),
    ("OBX", 10, "HL70080", &["N"]),
    ("OBX", 22, "HL70725", &["EVN"]),
    ("NK1", 7, "HL70131", &["U"]),
    ("NTE", 2, "HL70105", &["L"]),
    ("NTE", 4, "HL70364", &["RE"]),
];

/// The fields of a visit that number a segment or are about beds and bills.
pub(super) const BILLING: [(&str, &[usize]); 2] = [
    (
        "PV1",
        &[
            1, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 40, 41, 46, 47, 48,
            49, 51,
        ],
    ),
    ("PV2", &[1, 16, 18, 19, 30, 32]),
];

/// Whether `list` has `field` of `segment`.
pub(super) fn lists(list: &[(&str, &[usize])], segment: &str, field: usize) -> bool {
    list.iter()
        .any(|(id, fields)| *id == segment && fields.contains(&field))
}

/// Whether each value of `field` of `segment` says nothing out of the ordinary.
///
/// A code of another coding system than the HL7 table is never taken for ordinary.
pub(super) fn is_ordinary(segment: &Segment, field: usize) -> bool {
    let Some(value) = segment.field(field) else {
        return false;
    };
    let listed = ORDINARY
        .iter()
        .find(|(id, position, ..)| *id == segment.id() && *position == field);
    listed.is_some_and(|(_, _, table, codes)| {
        let mut values = value.repetitions().iter().filter(|one| one.is_valued());
        values.all(|one| {
            let part = |position| {
                one.component(position)
                    .and_then(|component| component.subcomponent(1))
            };
            let is_alone = (one.components().iter().skip(1)).all(|part| !part.is_valued());
            part(1).is_some_and(|code| codes.contains(&code))
                && (is_alone || part(3) == Some(*table))
        })
    })
}
