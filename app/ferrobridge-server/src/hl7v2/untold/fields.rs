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

/// Fields of the segments that are stored one by one, with why nobody is told that the record
/// does not hold them. Every other field that is filled in and not in the record is told, so a
/// field that is missing here is told and never lost without a word. The book has these rows.
///
/// The positions are those of HL7 v2+, which keeps those of every release before it.
pub(super) const PASSED_OVER: [(&str, &[usize], &str); 29] = [
    (
        "OBX",
        &[2, 3, 5, 6, 11],
        "The test, its value, its unit and its status: a result without one of them is told or refused by a check of its own",
    ),
    (
        "OBX",
        &[4],
        "It ties results together: a message whose groups would be lost is refused",
    ),
    ("OBX", &[7], "The reference range is compared by itself"),
    (
        "OBX",
        &[14, 19],
        "The times of the result: one that cannot be read is told or refused by a check of its own",
    ),
    (
        "OBX",
        &[18, 23],
        "What made the result, and where: one that differs from the one the report names is told by a check of its own",
    ),
    (
        "OBX",
        &[24, 25],
        "The address and the medical director of the laboratory that OBX-23 names",
    ),
    ("OBX", &[21], "A number of the result at its sender"),
    (
        "OBR",
        &[2, 3, 51, 52, 53],
        "The numbers of the order: the `FEEDER_AUDIT` holds the ones that name it",
    ),
    (
        "OBR",
        &[4, 25],
        "The test and the status of the report: checks of their own refuse or tell what is missing",
    ),
    (
        "OBR",
        &[26],
        "It ties the order to a result: a message whose groups would be lost is refused",
    ),
    (
        "OBR",
        &[7, 8],
        "The times of the measurement: one that cannot be read is refused",
    ),
    (
        "OBR",
        &[14],
        "When the laboratory received the specimen: SPM-18 says it too and is asked for, and without an SPM this time is not stored",
    ),
    (
        "OBR",
        &[22],
        "When the report was issued: it is stored with the report, one without an hour is told by a check of its own, and one that is no date is left out",
    ),
    (
        "OBR",
        &[5, 6, 11, 23, 24, 27, 30, 36, 37, 38, 40, 41, 42, 43, 48],
        "How the order was placed, planned, transported and paid",
    ),
    (
        "OBR",
        &[10, 16, 17, 28, 34, 35],
        "Who drew the specimen, ordered, typed and gets a copy: they are stored only where one of them is the author of the report",
    ),
    (
        "SPM",
        &[2, 30, 31, 32],
        "The numbers of the specimen: the `FEEDER_AUDIT` holds the ones that name it",
    ),
    (
        "SPM",
        &[11, 17],
        "The role and the time of the specimen: checks of their own refuse what does not hold",
    ),
    (
        "SPM",
        &[25, 26],
        "How much of the specimen is left, and how many containers there are",
    ),
    (
        "ORC",
        &[
            1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 17, 18, 19, 20, 21, 22, 23, 24, 26, 27,
            28, 29, 30, 31, 32, 33, 34, 36, 37, 38,
        ],
        "The numbers of the order, which are in the `FEEDER_AUDIT`, how it was placed and by whom. Its confidentiality (ORC-28) is told by a check of its own",
    ),
    (
        "NTE",
        &[3],
        "The comment: a note that is not stored is told as a whole",
    ),
    (
        "RXA",
        &[1, 2, 21, 25, 26, 29],
        "They number the dose, or say what is done with an earlier one, which is refused",
    ),
    (
        "RXA",
        &[3, 5, 6, 7, 9, 20],
        "The vaccine, its time, its amount, its source and its status: checks of their own tell or refuse what is missing",
    ),
    (
        "RXA",
        &[10, 11, 17, 22, 27, 28],
        "Who gave, made and typed it, and where: a place that is not stored is told by a check of its own",
    ),
    (
        "TXA",
        &[2, 3, 4, 6, 17, 18, 19],
        "The kind, the times and the statuses of the document: checks of their own tell or refuse what is missing",
    ),
    (
        "TXA",
        &[7, 8, 30],
        "When the document was typed and edited, and its events: they are not stored, and the time it was written (TXA-6) is",
    ),
    (
        "TXA",
        &[10, 22],
        "Who is to sign and who signed: one who signed and is not the author is told by a check of its own",
    ),
    (
        "TXA",
        &[5, 9, 11, 12, 13, 14, 15, 16, 23, 26, 27, 31],
        "Who did, wrote and typed it and gets a copy, and its numbers: a second author and a parent document are told by checks of their own",
    ),
    (
        "AL1",
        &[3],
        "The allergen: an allergy without one is told by a check of its own",
    ),
    (
        "IAM",
        &[3, 6],
        "The allergen and the action: checks of their own tell what is missing",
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
/// a contact whose role is unknown, a comment of the laboratory itself that is a
/// remark, an observation that is a result, a segment that adds something, an order that
/// is on its way or done, and a document that is in use.
const ORDINARY: [(&str, usize, &str, &[&str]); 16] = [
    ("SPM", 6, "HL70371", &["NONE"]),
    ("SPM", 20, "HL70136", &["Y"]),
    ("SPM", 22, "HL70491", &["E", "G"]),
    ("SPM", 23, "HL70492", &["A", "P"]),
    ("OBX", 10, "HL70080", &["N"]),
    ("OBX", 22, "HL70725", &["EVN"]),
    ("OBX", 29, "HL70936", &["RSLT"]),
    ("OBX", 31, "HL70206", &["A"]),
    ("OBR", 55, "HL70206", &["A"]),
    ("SPM", 35, "HL70206", &["A"]),
    ("ORC", 5, "HL70038", &["A", "CM", "IP", "SC"]),
    ("ORC", 35, "HL70206", &["A"]),
    ("TXA", 20, "HL70275", &["AC", "AA"]),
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

/// Whether nobody is told that the record does not hold `field` of `segment`.
pub(super) fn is_passed_over(segment: &str, field: usize) -> bool {
    let mut rows = PASSED_OVER.iter();
    rows.any(|(id, fields, _)| *id == segment && fields.contains(&field))
}

/// Whether `list` has `field` of `segment`.
pub(super) fn lists(list: &[(&str, &[usize])], segment: &str, field: usize) -> bool {
    list.iter()
        .any(|(id, fields)| *id == segment && fields.contains(&field))
}

/// Whether each value of `field` of `segment` says nothing out of the ordinary.
///
/// A code of another coding system than the HL7 table is never taken for ordinary. The end of
/// a vaccination (RXA-4) that repeats its start says nothing more.
pub(super) fn is_ordinary(segment: &Segment, field: usize) -> bool {
    let Some(value) = segment.field(field) else {
        return false;
    };
    if (segment.id(), field) == ("RXA", 4) {
        return segment.text(3) == segment.text(4);
    }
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::super::{About, Arrived, Asked, is_numbered};
    use super::PASSED_OVER;

    /// The page that says what is told and what is not.
    const BOOK: &str = include_str!("../../../../../website/book/src/operate/hl7v2-face.md");

    /// The segments of which a mapping stores something and that are asked for field by field.
    const STORED: [&str; 10] = [
        "OBR", "OBX", "SPM", "NTE", "ORC", "RXA", "RXR", "TXA", "AL1", "IAM",
    ];

    /// Whether the sender is told of `field` of a segment `id` that is stored, when that field
    /// alone is filled in and the record does not hold it.
    fn is_told(id: &str, field: usize) -> bool {
        let value = "SYNTHETIC^ONE^TWO^THREE^FOUR^FIVE";
        let message = format!(
            "MSH|^~\\&|LAB|NORTHLAB|||20260925||ORU^R01|M-1|P|2.5.1\r{id}{}{value}\r",
            "|".repeat(field)
        );
        let lexed = lex(&message, Charset::Ascii).expect("the message lexes");
        let mut segments = lexed.message.segments().iter();
        let asked = Asked {
            segment: segments.find(|one| one.id() == id).expect("the segment"),
            sequence: 1,
            about: &About::default(),
            arrived: &Arrived::default(),
            is_dead: false,
            absence: None,
            specimens: Vec::new(),
        };
        let told = asked.missing();
        told.iter().any(|(_, at)| at.field == Some(field))
    }

    #[test]
    fn every_field_of_a_stored_segment_is_told_or_has_its_reason() {
        for id in STORED {
            let definition = hl7v2_types::segment::find(id).expect("a segment of HL7 v2");
            let fields = definition.fields.iter();
            let fields: BTreeSet<usize> = fields.map(|one| usize::from(one.position)).collect();
            let silent: BTreeSet<usize> = (fields.iter().copied())
                .filter(|field| !is_told(id, *field))
                .collect();
            let rows = PASSED_OVER.iter().filter(|(of, ..)| *of == id);
            let mut reasoned: BTreeSet<usize> =
                rows.flat_map(|(_, fields, _)| *fields).copied().collect();
            assert!(reasoned.is_subset(&fields), "{id} has no such field");
            // The set id numbers the segment.
            reasoned.extend(is_numbered(id).then_some(1));
            assert_eq!(reasoned, silent, "{id}");
        }
    }

    /// Who is responsible for a result that got no node of its own is lost, unless they are the
    /// author of the report.
    #[test]
    fn the_observer_of_a_result_is_told_unless_they_are_its_author() {
        let message = "MSH|^~\\&|LAB|NORTHLAB|||20260925||ORU^R01|M-1|P|2.5.1\rOBX|1|NM|K^Potassium^L||5||||||F|||||OBS-1^Observer^Olga\r";
        let lexed = lex(message, Charset::Ascii).expect("the message lexes");
        let mut segments = lexed.message.segments().iter();
        let segment = segments.find(|one| one.id() == "OBX").expect("the result");
        for (observed, expected) in [(None, vec![Some(16)]), (Some(1), vec![])] {
            let about = About {
                observed: observed.into_iter().collect(),
                ..About::default()
            };
            let asked = Asked {
                segment,
                sequence: 1,
                about: &about,
                arrived: &Arrived::default(),
                is_dead: false,
                absence: None,
                specimens: Vec::new(),
            };
            let told: Vec<Option<usize>> = asked.missing().iter().map(|(_, at)| at.field).collect();
            assert_eq!(expected, told);
        }
    }

    #[test]
    fn no_field_has_two_reasons() {
        let mut met = BTreeSet::new();
        for (id, fields, _) in PASSED_OVER {
            for field in fields {
                assert!(met.insert((id, *field)), "{id}-{field}");
            }
        }
    }

    #[test]
    fn the_book_names_each_field_that_is_not_told() {
        for (id, fields, reason) in PASSED_OVER {
            let named: Vec<String> = fields.iter().map(|field| format!("{id}-{field}")).collect();
            let row = format!("| {} | {reason} |", named.join(", "));
            assert!(BOOK.contains(&row), "the book lacks this row:\n{row}");
        }
    }
}
