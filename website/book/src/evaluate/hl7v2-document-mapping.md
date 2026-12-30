<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Documents over HL7 v2

**Audience:** those who judge how a letter, a report or a scan is stored, and
those who want a mapping of their own.

FerroBRIDGE ships a mapping and a template for a document that arrives as
MDM^T02. Each document becomes one composition with its content unchanged. No
specification governs the set: it is FerroBRIDGE's own design, on two published
archetypes of the openEHR Clinical Knowledge Manager.

- The mapping is the FHIRconnect project `mappings/hl7v2-document/`, which
  `eehrxf::mappings::hl7v2::DOCUMENT` embeds. It reads a FHIR `DocumentReference`
  that claims the profile
  `https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-document`.
- The template is `ferrobridge_document.v1.0.0`, in OPT 1.4 and English, at
  `templates/hl7v2-document/ferrobridge_document.opt`. The CDR needs it before the
  first document, and `[mappings] store_templates = true` puts it there.
- The set runs when [no mapping is named](../operate/hl7v2-face.md#what-a-site-needs-before-a-message-is-stored),
  or when `[mappings] shipped` names `hl7v2-document`.

## Which messages it takes

| Message | What it is | What happens |
|---|---|---|
| `MDM^T02` | A new document with its content | Stored |
| `MDM^T04`, `T06`, `T08`, `T10` | A changed status, an addendum, an edit or a replacement, with content | Refused |
| `MDM^T03`, `T11` | A changed status or a cancellation, without content | Refused |
| `MDM^T01`, `T05`, `T07`, `T09` | An announcement without content | Refused |

A refused message is answered `AR` with the event at MSH-9, nothing of it is stored,
and the failures queue lists it as `document-event-not-taken`. The record still holds
the document as it was sent before, so bring it up to date by hand
([#3087](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3087)). Check the queue
every day when a sender sends replacements or cancellations.

The same document in a new message is stored once. A letter that is sent again as `T02` once
it is signed becomes a new version of the same composition. Another document under a known
number (TXA-12) is refused
([a document that comes again](../operate/hl7v2-face.md#a-document-or-a-vaccination-that-comes-again)).

## What is stored where

| In the message | In the composition |
|---|---|
| The document number (TXA-12) | Report ID |
| The type (TXA-2) | Content name of each part |
| The file name (TXA-16) | Identifier of each part |
| When the activity took place (TXA-4), else when it was written (TXA-6) | The start of the context |
| When it was written (TXA-6) | Created |
| Who wrote it (TXA-9) | Composer. Without one, who performed the activity (TXA-5), who observed a part of it (OBX-16) or who ordered it fills it in, and the `feeder_audit` says that nobody stated the author. A second person in TXA-9 is not stored, and the sender gets a warning at that repetition |
| Its completion, availability and confidentiality (TXA-17, -19 and -18) | Status, one for each, with the code of the message |
| A file (OBX of type `ED`) | A media file with the bytes the sender encoded |
| Text (OBX of type `TX`, `FT` or `ST`) | A media file of plain text |
| A note (NTE) on a part | A text of its own, right after that part |

The lines of a text that share their OBX-3 and OBX-4 are one text. A coded or a
numeric part stands in the text as its name or its number with the unit.

The CKM publishes no entry archetype for a whole document. The content therefore
stands in the context of the composition, as `CLUSTER.media_file.v1`, and a query
over entries does not find it. This one does:

```sql
SELECT c/context/start_time/value,
       f/items[at0002]/value/value,
       f/items[at0001]/value/media_type/code_string
FROM EHR e
  CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.report.v1]
    CONTAINS CLUSTER f[openEHR-EHR-CLUSTER.media_file.v1]
WHERE e/ehr_id/value = $ehr_id
```

## What is refused

A document is stored whole or not at all. The answer is `AE` with the place of the
part when:

- a file names no media type. The type is what the message writes as `type/subtype`,
  such as `application` in ED.2 and `pdf` in ED.3. For a sender that writes a code,
  such as `AP` and `PDF`, name the type in the `media_types` of its
  [source](../operate/hl7v2-face.md#the-senders);
- a file does not decode in the encoding it names (`Base64` or `Hex`);
- a part is a pointer to a file elsewhere (`RP`), which the bridge does not fetch.

## What an application has to read

A document whose availability is `UN`, "unavailable for patient care", is stored with
that status. The application on top decides whether to show it. It is not read as
FHIR, nor is one that is obsolete (`OB`), since FHIR would call it current. One that its
sender cancels (`CA`) [leaves the record](../operate/hl7v2-face.md#a-letter-that-is-cancelled-or-withheld).
The confidentiality of
a document is stored as well, and who may read it is for the CDR's own access control.

## Read as FHIR

The set reads a document back as a `DocumentReference`, with its type, its files, when
they were made and the code of each status. The file name (TXA-16) stays in the record.
A message with neither TXA-4 nor TXA-6 names no time: the Comment of the report says so,
the `feeder_audit` names the start as filled in, the `AA` warns, and the time of receipt is
never given out as the time of the document. One that is authenticated or legally
authenticated (TXA-17 `AU`, `LA`) has the `docStatus` `final`. Any other, such as one that
is dictated or not finished, is `preliminary`, so no letter reads as signed before it is.

## What it does not carry

The person assigned to sign (TXA-10), the one who signed and when (TXA-22), the
transcriptionist and the receivers of a copy are not stored. When the one who signed is not the author
(TXA-9), the sender gets a warning at TXA-22, or at TXA-10 of a signed document that leaves TXA-22 empty.

The number of a parent document (TXA-13) is not stored either. A document that names one
is stored as a document of its own, the parent stays as it is, and the sender gets a
warning at TXA-13.
