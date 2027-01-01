<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The HL7 v2 face

The HL7 v2 face is a second listener in the `ferrobridge serve` process. It
accepts HL7 v2 messages over MLLP, turns each one into an R4 message Bundle
with the ConceptMaps of the HL7 v2-to-FHIR implementation guide, and writes the
Bundle's resources into the CDR through the same ingest service the FHIR
facade's transaction uses. It answers each message once the CDR has committed or
refused it, with an application acknowledgment or, for a sender that asks for
one, a [commit acknowledgment](#a-commit-acknowledgment).

No specification governs the hand-off from a message Bundle to the CDR. It is
FerroBRIDGE's own design, and this page states it.

A message's clinical content reaches the CDR through a FHIRconnect mapping and
its template. FerroBRIDGE ships both for laboratory results, documents,
vaccinations and visits
([what a site needs](#what-a-site-needs-before-a-message-is-stored)); for other
content you write them. Patients reach the patient index without a mapping
([Patient triggers and the inbound intake](#patient-triggers-and-the-inbound-intake)).
[What each message family brings into the record](../evaluate/what-works-today.md#hl7-v2-by-message-family)
says it for every family.

<!-- toc -->

## Turning it on

The face is off until `[hl7v2] enabled` is true, and it needs the FHIR facade:
the programs, the identity map and the ingest service it writes through are the
facade's. `[hl7v2] enabled` with the facade off is a boot error, and so is a
port that cannot be bound. The guide's message, segment and data type maps are
built into the bridge. Every table value is translated on the `[terminology]`
server, so load the guide's package and FerroBRIDGE's value package into it
([Loading the value maps](#loading-the-value-maps)). The bridge holds no code
list of its own, so `[hl7v2] enabled` without a `[terminology]` section is a
boot error too, in `serve` and in `config check`.

The bridge asks the server which of the table maps it holds before it reads the
first message:

| The terminology server | What the bridge does |
|---|---|
| does not answer | answers every message `AR`, so the sender sends it again, and asks anew at the next message. The readiness indicator `hl7v2-table-maps` is `degraded` and says why. The FHIR side does not wait for it |
| holds none of the maps | the same, and the reason names the package to load |
| lacks some of them | reads messages, names the maps in the log and in the same indicator, and asks for them again at each check. A code of such a table is [a code without a translation](#a-code-without-a-translation) |
| lacks the maps of tables 0165, 0276, 0443 or 0488 | reads messages and logs it once. Those maps list SNOMED CT codes, so your site loads them under its own licence |

```toml
[facade]
enabled = true
ehr_policy = "existing"
composition_language = "en"
composition_territory = "GB"

[state]
url_file = "/run/secrets/state_url"

[hl7v2]
enabled = true
listen = "0.0.0.0:2575"

[hl7v2.tls]
certificate_file = "/run/secrets/mllp_chain.pem"
key_file = "/run/secrets/mllp_key.pem"
client_ca_file = "/run/secrets/mllp_clients_ca.pem"
```

The file holds the listeners alone ([configuration](configuration.md#hl7v2)).
Each sender is an MLLP source in the state store, which one operator API call
adds, changes, disables or deletes without a restart and without a new port
([inbound sources](operator-api.md#inbound-sources)); every replica serves a
change once it hears of it.

## The senders

An MLLP source routes one or more senders and says how their messages are
read and committed. Its document:

| Field | Default | Meaning |
|---|---|---|
| `routes` | none, at least one | Each sender: `sending_application` (MSH-3) and `sending_facility` (MSH-4), each a namespace id (HD.1) or `^<universal id>^<type>` (HD.2 and HD.3), bound to the `certificate_subject` its client certificate carries in its subject alternative name, to `source_cidrs` (networks in CIDR notation) for a device on the plain listener, or to both, in which case a connection must prove both. Leave `sending_facility` out for a sender that sends MSH-4 empty, as many analysers do: the route then takes the messages with an empty MSH-4 and no other. A sender is routed by one source at a time; a facility a composition names is one of the routes' facilities |
| `origin` | `clinician` | `device` for an analyser feed with no human, whose results commit as acts of the device |
| `device_identifier_issuer` | none | The namespace of the device identifiers, one of the CDR client's `device_identifier_issuers`. Required with `origin = "device"`. For another sender it names the sending system as the author of [a visit](#a-visit-that-names-no-clinician), [an allergy](#an-allergy-that-names-no-clinician) or [a result](#a-result-that-names-no-clinician) that names no clinician |
| `profiles` | `{}` | Each R4 resource type to the profile a resource of that type claims in `meta.profile` when the guide's maps wrote none. Empty, the resources go to the [shipped HL7 v2 sets](#what-a-site-needs-before-a-message-is-stored) this bridge runs |
| `patient_domains` | none, at least one | The identifier systems the senders' patients are numbered in, each an absolute URI, in the order a patient's identifiers are chosen by. They count for this source alone |
| `unmapped_entries` | `skip_and_count` | What an entry no program maps does: `skip_and_count` commits the others, `refuse` refuses the message |
| `ehr_policy` | the facade's | `existing` or `create_on_first_write`, for the source's messages |
| `default_charset` | `ASCII` | The HL7 table 0211 code a message with an empty MSH-18 is read in: `ASCII`, `UNICODE UTF-8`, `8859/1` to `8859/9` or `8859/15` |
| `line_feed_after_segment` | `false` | Whether the senders write a line feed after the carriage return that ends a segment ([a line feed after each segment](#a-line-feed-after-each-segment)); `false`, such a message is refused |
| `media_types` | `{}` | The media type of a file whose sender writes none, by what it writes in ED.2 and ED.3 joined by `^`: `{"AP^PDF": "application/pdf", "IM^JPEG": "image/jpeg"}`. A file with neither is refused |
| `facility_identifier_issuer` | none | The `DV_IDENTIFIER.issuer` a facility's namespace id (HD.1) is written under, the issuer the CDR client's declared facilities name it by; unset, the identifier names no issuer, and a CDR that checks facilities refuses the commit |
| `patient_number_system` | none | The identifier system of a patient number that names no assigning authority, one more domain of this source alone ([patient numbers without an authority](#patient-numbers-without-an-authority)); unset, a message with one is refused |
| `test_code_system` | none | The coding system of a test (OBX-3, OBR-4) whose code names none or `L`, an absolute URI without a parenthesis ([tests without a coding system](#tests-without-a-coding-system)); unset, the system is one of this sender's own codes |
| `test_concept_map` | none | The URL of the `ConceptMap` on the terminology server that translates the codes of `test_code_system`, and named with it only |
| `time_zone` | none | The time zone of the senders, a name of the IANA database such as `Europe/Amsterdam`, never an offset ([times without a time zone](#times-without-a-time-zone)); unset, a message with a time that names no zone is refused and can be sent again |
| `control_marks` | `[]` | The places this sender marks a quality control in, beside the standard's: each a `segment`, a `field`, a `component` (the first unless named) and the `value` that marks a control ([production messages alone](#production-messages-alone)) |
| `tests_without_unit` | `[]` | The tests that have no unit, such as an INR, each by the `code` and the coding `system` of OBX-3 ([tests without a unit](#tests-without-a-unit)) |
| `log_outcomes` | `false` | Whether an `AE` or `AR` also logs the counted outcomes of the run, by kind, at debug level |

```json
{
  "name": "northlab-lab",
  "kind": "mllp",
  "enabled": true,
  "document": {
    "routes": [
      { "sending_application": "LAB", "sending_facility": "NORTHLAB",
        "certificate_subject": "northlab.example.org" }
    ],
    "profiles": { "Observation": "https://example.org/fhir/StructureDefinition/lab-result" },
    "patient_domains": ["https://example.org/fhir/sid/mrn"],
    "ehr_policy": "create_on_first_write"
  }
}
```

A sender names a patient only in the `patient_domains` of its own source. A
message whose PID-3 names the patient in no such domain is answered `AE`,
also when another source or `[identity_source] source_domains` names the
domain, so one sender cannot write to a patient by the numbers of another.
Nothing is asked of the identity source then, and nothing is written. The
bridge asks about the number as it came: whether the domain and the number
exist is the identity source's to say, and one it does not know is answered
`AE` too.

### More than one number of a patient

PID-3 repeats, so a patient can come with the number of an insurer, a national
register or another hospital beside your own. **The number in the first of the
`patient_domains` that PID-3 has one in says who the patient is**, wherever it
stands in the field. The others never do, and they refuse the message in two cases
alone, [a name without its OID](#a-registered-name-without-its-oid) and
[an OID without its type](#an-oid-without-its-type):

| The other number | What happens to it |
|---|---|
| Of another domain in `patient_domains` | Handed on to the patient index with a registration |
| Of a registered authority outside `patient_domains` | Not handed on. A registration is answered with a warning at its place in PID-3 |
| Of an authority the terminology server does not register, or registers for more than one system by its name or its universal id | Not stored and asked of nobody. A warning at its place in PID-3 |
| Without an authority | The same, when the source names no `patient_number_system` or PID-3 has a number of that system already |
| A second number in the same domain | The first in the field decides, and a registration hands on both |
| The same number twice, such as once as `PI` and once as `MR` | One number: its type (CX.5) decides nothing |

**PID-2 and PID-4 count too.** HL7 v2 keeps these two older fields beside PID-3, and
their numbers are identifiers of the patient like those of PID-3. Of two numbers in
one domain, the one of PID-2 comes first, then PID-3, then PID-4. A merge alone takes
the number that goes on from PID-3.

A warning names the place and never the number. With no number in
`patient_domains`, the message is answered `AE` and names each authority that is
not registered. To take the numbers of an authority, load an identifier
`NamingSystem` for it on the terminology server and add its system to
`patient_domains`, after your own: a domain listed there can say who a patient is.
**Do that only for an authority that gives each number to one person alone.** The number
of an insurance policy can be of a whole family, and such a domain would bring the
results of one of them into the record of another.

#### An OID without its type

An OID says whose number it is only with the type `ISO`
(`123^^^HOSPITAL&2.999.1.1&ISO`). With another type or none the name decides, and the
answer warns at the place. When the terminology server registers that OID for another
system than the name, neither decides, and the number is one of an authority that is
not registered.

When the `patient_domains` of the source list that OID itself, as `urn:oid:2.999.1.1`, and
the name is registered for another system, the message is answered `AE`, whatever other
numbers it has: the name would put the number of one hospital in the record of a patient
of the other. The failures queue lists it as `authority-id-of-wrong-type`. Have the
sender write `ISO` behind the OID. A UUID with another type than `UUID` is answered the same,
and so is a whole `urn:oid:2.999.1.1` or `urn:uuid:` in the place of the id.

A whole domain of `patient_domains` in the place of the id is read as that domain, whatever its
type says, when no name is registered for another one. Capitals in a UUID make no difference.

#### A registered name without its OID

A sender writes `123^^^HOSPITAL&2.999.1.1&ISO`. The terminology server registers
`HOSPITAL` for a system in the `patient_domains` of the source, and nobody registered
`2.999.1.1`, or its only entry holds nothing but the OID, with the `uri` `urn:oid:2.999.1.1`. Then the number is of your hospital, or of another one that uses the same
name, and the bridge cannot tell which. The message is answered `AR`, whatever other
numbers it has, and enters the failures queue as `authority-without-universal-id`. The
sender keeps it, and its messages wait until you do one of two things:

- **Both are of one authority**, as they mostly are: add the OID to the `NamingSystem` of
  the name, as a `uniqueId` of the type `oid` ([an example](upgrades.md#an-authority-with-a-name-and-an-oid-0047)),
  and take it out of an entry that holds it alone.
- **They are of two**: register the OID in a `NamingSystem` of its own, with a `uri` of
  its own that is not `urn:oid:2.999.1.1`. The number is then one of a registered authority outside `patient_domains`.

The messages are taken when they are sent again, at most `authority_max_age` (10 minutes
unless set) after the change. **Do not add `urn:oid:2.999.1.1` to `patient_domains`.**
The messages would be taken, and every patient would be registered a second time, under
the OID.

A terminology server that cannot be reached refuses the message with `AR`, since
the number it was asked about can be the one that decides.

A source that a release before v0.0.44 stored has no `patient_domains`. Each of
its messages is answered `AR` and enters the failures queue as
`patient-domains-missing`, so the sender keeps the message and sends it again.
The log names such a source at the start, `/health/info` lists it under
`sources_without_domains` of the `hl7v2` lane, and the operator API answers it
with `"missing": ["patient_domains"]`. One change of the source adds them, with
no restart. Send its own `document` with the field added, and its `ETag`:

```sh
curl -X PUT https://bridge.example.org/operator/sources/<id> \
  -H "Authorization: Bearer $TOKEN" -H 'If-Match: "1"' \
  -H 'Ferrobridge-Reason: name the patient domains' \
  -H 'Content-Type: application/json' -d @source.json
```

Each message is routed by MSH-3 and MSH-4 (HL7 v2.9 §2.14.9) to its source,
read in the source's character set, and checked against the connection.
Every proof the route names must hold: the client certificate must carry the
route's `certificate_subject`, and the peer address must lie in one of the
route's `source_cidrs`. The TLS listener takes only a route with a
`certificate_subject`, and the plain listener only a route with
`source_cidrs`, so a route bound to both is served on the TLS listener alone.
A message no enabled route takes, or one whose connection fails a proof of
its route, is answered `AR`; on the plain listener the connection also
closes. While the routes
cannot be read the message is answered `AR`, so the sender sends it again.

A source you switch off (`enabled` false) is paused. Each of its messages is
answered `AR` with the words that the source is paused, and the failures queue
lists it as `source-paused`, so the sender keeps the message and sends it again.
A message that is sent again once the source is served resolves its entry. Only a
connection that proves the route reads that the source is paused; any other is
answered as one of a sender no route takes.

```mermaid
sequenceDiagram
    participant D as Sender
    participant F as HL7 v2 face
    participant S as Sources (snapshot or row)
    participant C as CDR
    D->>F: MLLP frame (MSH-3, MSH-4)
    F->>S: route of MSH-3 and MSH-4
    S-->>F: the MLLP source and its route
    F->>F: every proof of the route: certificate subject, peer network
    F->>C: ingest under the source's settings
    F-->>D: AA, AE or AR
```

The TLS listener requires a client certificate that chains to
`tls.client_ca_file`; a peer without one never completes the handshake. The
certificate, the key and the authorities are read again when one of the files
changes, so a renewed certificate is shown to the next connection without a
restart. While the files do not read or do not fit together, as between the
certificate and its key, the ones read last stay in force and the log says so.

The TLS listener speaks TLS 1.3 alone, as the bridge's HTTP listener does.
Many HL7 v2 senders speak only TLS 1.2, and such a sender's handshake fails
until you lower the listener's floor with `min_version`, which RFC 9325
§3.1.1 allows:

```toml
[hl7v2.tls]
certificate_file = "/run/secrets/mllp_chain.pem"
key_file = "/run/secrets/mllp_key.pem"
client_ca_file = "/run/secrets/mllp_clients_ca.pem"
min_version = "1.2"
```

The listener then serves TLS 1.3 to a sender that offers it and TLS 1.2 to
one that does not. TLS 1.2 has no post-quantum key exchange, so keep
`"1.3"` once every sender speaks it
([post-quantum inventory](https://github.com/FerroHEALTH/FerroBRIDGE/blob/main/docs/post-quantum.md)).

## Patient numbers without an authority

HL7 v2 lets a sender leave the assigning authority of PID-3 empty, and an
analyser sends the bare number somebody typed or scanned.
`patient_number_system` names the identifier system such numbers belong to:

```json
{
  "routes": [
    { "sending_application": "ANALYSER", "sending_facility": "WARD-1",
      "source_cidrs": ["10.20.0.21/32"] }
  ],
  "origin": "device",
  "device_identifier_issuer": "urn:example:devices",
  "patient_number_system": "https://example.org/fhir/sid/mrn"
}
```

The number is asked of the identity source in that system, as it came. Only
trailing blanks are left out, since they say nothing in HL7 v2 (`ST`, "trailing
blanks optional", v2.5.1 §2.A.1.74). That holds for every patient number, with an
authority or without. A number that names its authority is read as the
message says, and the setting leaves it alone. Set it only for a source whose bare
numbers are all of that system: beside a number of an authority nobody registered, the
bare one decides. For an engine that sends for two hospitals, leave it empty.

| PID-3 | Answer | In the failures queue |
|---|---|---|
| A number the identity source knows | The result is stored in that patient's record | |
| A number of [another person](#a-number-of-another-person) | `AE` at PID-3 | `number-of-another-person` |
| A number of [two active patients](#a-number-of-another-person) | `AE` at PID-3 | `number-of-two-patients` |
| A number it does not know | `AE` at PID-3 | `patient-unknown` |
| A number it does not know yet, whose registration is on its way through the [inbound intake](#patient-triggers-and-the-inbound-intake) | The message waits for it, `registration_wait` at most (5 seconds unless set), and goes on; after that `AR` at PID-3 | `patient-being-registered` |
| A number whose registration failed for good | `AE` at PID-3, with the reason | `registration-parked` |
| No number, on a message with a result | `AE` at PID-3 | `patient-number-missing` |
| A bare number, and the source names no system | `AE` at PID-3 | `patient-number-without-domain` |

A refused result is stored nowhere, and no patient and no EHR is made for it.
Correct the number at the device or register the patient, and send the message
again from the device.

**A mistyped number can still put a result in the record of somebody else.** The bridge
notices it only when the message has a given name and a birth date and both differ from
the patient index. While [a registration under the number is refused](#while-a-registration-is-refused) it is stricter. A device often sends neither. The check belongs at the device: scan the
bar code of the wristband or the label.

## A number of another person

A hospital can give the number of one patient to another person, and a number can be
mistyped. Before the bridge stores anything of a message, it asks the patient index who has
the number (IHE ITI-78) and compares the given name (PID-5) and the birth date (PID-7).

| The message and the patient index | What happens |
|---|---|
| The given name and the birth date are both different | `AE` at PID-3. Nothing is stored, and the failures queue lists `number-of-another-person` |
| Only the given name is different | `AA`, stored, with a warning at PID-5 |
| Only the birth date is different | `AA`, stored, with a warning at PID-7 |
| The message or the index has no given name or no birth date | `AA`, stored, when the number has one patient. Without both, nobody can say that it is another person |
| The index does not know the number | As in [the table above](#patient-numbers-without-an-authority) |
| The index does not know the domain of the number | `AE` at PID-3, `patient-domain-unknown`. A repeat changes nothing |
| The index does not answer, or refuses the question | `AR`. Nothing is stored, and the sender sends it again |
| The index does not offer the question | `AR` as well, unless you say so with [`offers_patient_search = false`](#a-patient-index-without-iti-78) |

One of the two alone can be a correction: a newborn gets a name, or a birth date was
mistyped. An initial counts as the name it begins, one shared given name is enough, and
case and accents do not count. A family name and the sex decide nothing, because a marriage
changes the one and a relative can have both. A name given for want of one
(FHIR `temp` and `anonymous`) counts as no name.

The bridge asks about each message. With [`[identity_source.cache]`](configuration.md#identity_sourcecache) it remembers that
the index confirmed a patient, once two questions had the same answers, while it keeps the pseudonym of that number: `max_age` at most, and only while the index
announces its changes to the bridge. Only a message with the same number, given name and birth date is then stored without a new question. Anything else is
asked about each time, a warning included. A patient message that the bridge passes on, a merge, a removal, an announcement of the index and another person under the
number end it at once.

The index can give a number to another person itself, and its announcement can be late or lost. The bridge keeps beside each pseudonym whom the index
named for the number. When the index names somebody else for a message, the bridge asks for the pseudonym again before it stores anything, so a message of the new
patient goes to their own record. A message **without a given name or without a birth date**, as many devices send, cannot be compared. The
bridge still asks the index who has the number, and asks for the pseudonym again when that is somebody else than the one it keeps it of.

What is left, when the announcement is late or lost:

- The index gives the number on between its two answers about one message. That message can then be stored in the record of the other patient. The
  next one is asked about again.
- A message with the same given name and birth date as one the index confirmed is not asked about again. It is about the patient before, and goes to their record.
- A FHIR write that names its patient by a number alone, without a `Patient` resource, says nobody's name. It can go to the record of the one before, for at most
  `max_age`: 5 minutes by default. Send the patient with it. A shorter `max_age` makes the time shorter, and each replica then asks the index for the pseudonym of
  a number again (ITI-83) that much more often. Without the table `[identity_source.cache]` nothing is kept, and every write and every read by a number costs that question.
- A read or a search by the number shows the record of the one before, for at most `max_age`.

[A patient index without ITI-78](#a-patient-index-without-iti-78) names nobody, so the bridge asks it for the pseudonym with each message (ITI-83).

**When the index names two active patients for one number, the bridge stores nothing for either.** That can be so around the day on which a number is
handed on, and nothing then says whose record the number leads to. The message is answered `AE` at PID-3, and the failures queue lists it as `number-of-two-patients`. A result
without a name or a birth date is held in the same way. Only when the two are one patient who stands in the index twice, with the same whole birth date and given name and no other sex, a message is stored that differs from them in nothing.
Two patients who share a name or a birth date stay two, also for a message that states no more than what they share. A merged patient is not active and does not count. Have the message sent again when the index names one of them. When it goes on, correct the last day of
the first patient in the index. When the registration of the next patient is parked (`pseudonym-refused`), retry it once the last day is over. Then have the results sent again.

FerroPIX names both for up to 26 hours around the last day when the domain of the number has no time zone. Give the domain its time zone in FerroPIX, and the number passes at midnight there.

**A result from before the number was theirs is held.** A result of the patient before can arrive late, when somebody else has the number already. When the
index states the first day of the number (CX-7, `Identifier.period.start` in ITI-78) and something in the message was taken or given before that day, the message is stored only when nothing in the given
name, the birth date and the sex differs from the patient who has the number now, and the name or the birth date is there to compare. A time that is written in UTC (`Z`) beside a day without a time counts as before when it was that day anywhere. Otherwise it is answered `AE` and listed as `number-of-another-person`. Find
out whose it is. An index that states no first day is compared as in the table above.

Both rules hold for a FHIR write that carries its `Patient`, which is answered `409`. One that names its patient by a number alone is not looked at: send the patient with it.

### While a registration is refused

The patient index can refuse a registration, for example because it cannot tell whose of two patients the number is. The
index may then name the wrong person for it. So while a registration under a number is refused, or is on its way and not
taken yet, one difference is enough, whatever the reason and whichever source sent it:

| The message and the patient index | What happens |
|---|---|
| The given name, the birth date or the sex is different | `AE` at PID-3. Nothing is stored, and the failures queue lists `number-of-another-person` |
| Neither a given name nor a birth date can be compared, or the index does not offer ITI-78 | The same |
| The first given name is missing on one side, or it is an initial | The same. A temporary name (`temp`) counts as none |
| Both state the same first given name, and nothing else that both state differs | `AA`, stored |

Here all given names of the one also have to be among those of the other, in the same order. A later name can be an initial, and a birth
year alone counts as the same year. When the registration is on its way, the message first waits for it, `registration_wait` at most, so
a corrected name with a result right behind it is not held.

This also holds a result of the right patient that has a typing error in it. **Look at the refused registration first:** it
stands in the failures queue under the same number. Once it is applied or dismissed, send the held messages again; they are
compared as in the table above. For one patient, say so
at the entry with `failures/same-patient` and have the message sent again.
What you say of a message that names nobody holds for that message alone.

A FHIR write is answered `409` then, and `503` while the registration is on its way. That holds for one that names its patient by the
number alone too, since it states nothing to compare.

**After an outage of the patient index, retry all parked registrations in one go, and then have the messages that were answered
`AE` sent again.** A registration that failed ten times, which takes about a quarter of an hour, stays parked until you retry it or the
next message about that patient arrives. With an index without ITI-78 every message under its number is `AE` until then, of the
right patient too.

### What a registration brings beside the patient

A registration (ADT A28, A31, A05) can bring allergies (AL1), or whatever else a mapping of yours takes. The bridge hands the
registration on to the patient index first, and stores the rest only when the given name, the birth date and the sex are those the
index then has under the number, wherever both state them. So a corrected birth date is stored with its allergies once the index
took the correction, and nobody has to do anything. An admission or a change (A01, A04, A08) that differs is judged in the same way.

| The patient index | What happens |
|---|---|
| Takes the registration within `registration_wait` | `AA`, stored |
| Has not answered yet | `AR`, and the failures queue lists `patient-being-registered`. The sender sends it again |
| Refuses it, and something differs | `AE` at PID-3. The failures queue lists `number-of-another-person` with how many entries of each kind the message holds. The registration has its own entry |

What to do with an entry `number-of-another-person`:

1. Look whose number it is, at the department that registered the patient.
2. **Two persons: never write the second one over the first in the patient index.** Both then count as
   one person, the bridge sees nothing wrong any more, and everything of the second goes into the record of the first with a
   plain `AA`. Give the second person a number of their own, and have the message sent again under that number. The number can stay only where the
   patient index hands numbers on by period: in FerroPIX a domain of the kind `authoritative`. State the last day of the first patient
   first, and then the first day of the second. In a `local` domain a period does not help.
   Until the last day of the first patient is over, the registration of the second waits in the failures queue: retry it then.
   Once it is over nobody has the number until the second is registered, and results under it are refused until then. A registration of the first patient
   that still states the last day is applied, and holds up nothing.
3. **One patient,** for example when a name and a birth date were both corrected: correct the patient index
   first, and then have the message sent again. No other decision is needed. Only when the index cannot be corrected now, say
   so in the failures queue ([`POST /operator/failures/same-patient`](operator-api.md#post-operatorfailuressame-patient)) and
   have the message sent again. What you say holds for that message until it is stored, and for one other with the same number, name and birth date, since a
   sender can make a message anew with another MSH-10. The bridge cannot tell a message made anew from the next result, so the entry of
   the refused one stays open then, with a note. Look whether it is stored: if not, have it sent again, and otherwise dismiss the entry. Every other
   message is refused until the index is corrected.

**When the index already shows the second person under the number of the first, the bridge cannot see it.** That
happens when a hospital sends its ADT straight to the patient index and a `local` domain takes the new name for
a correction. Look at the numbers that were given to somebody else.

**An unknown patient who is identified** is one patient with two names. The name type `TEMP` (PID-5.7) for the
first registration avoids the question: a temporary name is compared with nobody. With another type, the first message with the
real name is refused. When that is an A01, A04 or A08, say once that both are one patient and have it sent again: the
patient index then gets the real name, and the results are taken.

**One refused patient can stop the whole line of a sender.** Many interface engines stop at an `AE` and send
nothing after it, for any patient. Set yours so that an `AE` puts the message on its error list, tells somebody and sends the next
one, and an `AR` keeps the message and repeats it.

**A registration (A28, A31) of another person is still answered `AA`,** because the bridge
registers a patient after it answers. It does not reach the patient index: it waits in the
failures queue as `number-of-another-person`, in the lane `inbound`, until somebody looks. When you say that
both are one patient, the bridge registers it. A later event about the number asks again, and one without a given name or a birth date answers nothing: the entry stays open.

A registration of which only the given name or only the birth date is different reaches the patient index. Its sender cannot
be told either, so the patient is listed under
[Patients to look at](../integrate/inbound.md#patients-to-look-at).

A message that is stored already and comes again is answered as the first time, whoever has the
number now.

### A patient index without ITI-78

IHE does not oblige a patient index to answer who has a number (ITI-78). Without an answer the bridge stores nothing.
When yours does not offer the question, say so with `offers_patient_search = false` under
[`[identity_source]`](configuration.md). The bridge then stores as 0.0.49 did, and **these patients are as unprotected as before**: a
number that was given to somebody else leads to the record of the first patient. The patient a merge goes into is not
compared either. A merge into a number whose registration was refused or dismissed then waits for a person, also when it names that patient in full.
A merge that waits by itself is still applied when a patient who differs was registered under the number it goes into meanwhile, since nobody
saw that they differ. Only a registration without a given name or a birth date has a person asked about it.

The setting opens nothing but an answer that the question is not offered (`404`, `405` or `501`). A missing right (`401`, `403`), a timeout and a fault
of the index (`5xx`) still store nothing. An index that does answer is still compared. While the setting stands, readiness reports `patient-index` as
`degraded`, the failures queue holds one entry `patient-index-without-patient-search`, the log says it at every start and the counter
`ferrobridge.patient_number.uncompared` counts each message and registration. `ferrobridge check` says when the index does answer, and
then the setting has to go.

### What is not compared

Of a merge (A40, A47) the bridge compares the patient it goes into, as PID-5 and PID-7 state them, with the one who has that number
([the order of a sender's messages](#the-order-of-a-senders-messages)). The message states nobody for the number that ends. Over
FHIR it compares a `Patient` that a create, an update or a transaction carries, and answers `409`. A FHIR write with a
number alone says nothing of the person, so the bridge cannot compare it. It refuses one only [while a registration under the number is
refused](#while-a-registration-is-refused).

## A line feed after each segment

HL7 ends a segment in a carriage return alone, and an implementer may not change that (v2.5.1
§2.5.4). A system that builds its messages as text files can write a carriage return and a line
feed. Such a message is answered `AR`, and the text names the line feed and the setting below. The
same message sent again is refused again, so change one of the two:

- Have the sender leave the line feed out. This is the form HL7 has.
- When the sender cannot, set `"line_feed_after_segment": true` in its source. The bridge then
  leaves out the line feed after each carriage return and reads the message as any other. It does so
  for the messages of this source alone, but for a batch file that
  starts with one of them, and a segment that ends in the carriage return alone is
  read too.

A line feed inside a field is never the end of a segment. It is a part of the text, with the setting
and without it. A line feed with no carriage return before it ends no segment either.

Do not set it for a sender that writes a carriage return and a line feed inside a text, such as a
remark of several lines, without the escape `\.br\`. HL7 cannot tell such an end of a line from the
end of a segment: a line that looks like a segment, such as `DNR`, then leaves the remark.

A batch file is read by the source of its first message, so in a file of several sources that one
decides for all of them. Without the setting a file with line feeds
does not split into its messages, so it gets no answer, and the log says that it does not split and whether it has line feeds (`line_feed_after_segment`).

That a source can say so is FerroBRIDGE's own design.

## Tests without a coding system

Many laboratories name a test by a code of their own and its name, `K^Kalium`, and leave
the coding system (the third component of OBX-3 and OBR-4) empty or write `L`, HL7's name for
a local code (table 0396). HL7 v2.5.1 §2.A.1.6 takes a coding system that is absent "to mean
the locally-defined system", so both say the same. The result is stored with the name as its
text and the code as the sender's own. The code is never taken for LOINC or for the same code
of another sender.

| The source names | The coding system in the record | The sender is told |
|---|---|---|
| nothing | `https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/` followed by MSH-3, and by MSH-4 when the sender fills it, such as `.../hl7v2-local/LAB/NORTHLAB` | A warning (`W`) in the `AA` that names each field without a coding system, and none at `L` |
| `test_code_system` | That system | Nothing |
| `test_code_system` and `test_concept_map` | The code of the map comes first, as LOINC, and the sender's own code stays beside it | A warning that names each test the map has no single answer for, or the server took no question about |

**Before you connect a laboratory:**

- **Set `test_code_system` before the first result comes,** also when you have no map. It ends
  the warning, and the code keeps one system when a map comes later. Without it MSH-3 and MSH-4
  go out with every code: choose one when they hold the name of a person.
- **Give each laboratory with a code list of its own a source of its own.** Laboratories
  behind one MSH-3 and MSH-4 share one system, and so do all routes of a source with
  `test_code_system`: the `K` of the one is then the `K` of the other.
- **When you want LOINC,** load a `ConceptMap` from that system into your terminology server and
  name it. Your laboratory knows which of its codes is which LOINC code, and the maker of an
  analyser can have a list (LIVD). FerroBRIDGE has none and guesses none. A map that gives two
  codes for one test gives none.

**When something changes later:**

- **A sender gets another name (MSH-3, MSH-4), or you add a map to a source that had no
  `test_code_system`:** give the old address, such as `.../hl7v2-local/LAB/NORTHLAB`, as
  `test_code_system`. Otherwise a query by code and system finds the results in two parts.
- **With a map, LOINC is the `defining_code`** and the sender's own code stands in `mappings`.
  An AQL query on the own code finds the results of before the map in `defining_code` and the
  later ones in `mappings`, so ask for both. A search over FHIR looks in both.
- **A wrong map is not repaired backwards.** Results that are stored keep the code they got,
  and only a correction (OBX-11 `C`) writes the new one. The name of the test is always the
  laboratory's.
- **While the terminology server does not answer,** each message of this source is answered
  `AR`, also an urgent one, and the sender sends it again. When the server answers and does not
  take the question, such as for a map it does not hold, the results are stored with the
  sender's code alone, and the failures queue has one entry for the source,
  `test-map-unanswered`.
- **An application follows the report** (`DiagnosticReport.result`) and not the id of a result.
  The id is made of the code, so a corrected result with a new code has a new id, and the old
  one answers `404`.
- A laboratory that gives a code to another test makes one series of the two. Nobody can see
  that but by the name of the day.

A correction or a withdrawal finds the result by the code that was sent, whatever system or map
you added since. `K^Kalium` and `K^Kalium^L` are one test there. A test with a name and no code
(`^Kalium`) is stored by its name as a text, and a query by code does not find it. A code whose
system is another than `L` is stored as sent, also beside one that has none
(`K^Kalium^^2823-3^Potassium^LN`).

### Values and specimens without a coding system

A coded value (OBX-5 of the types `CE`, `CWE`, `CNE` and `CF`) and a specimen type (SPM-4) can
come without a coding system too, such as `SA^S. aureus`. The report is stored: the name is the
text, or the code when there is no name, and the code stands under the address of the sender,
also when the source names a `test_code_system`, which is of tests. A code with the system `L`
stands there as well. `SA^S. aureus` and `SA^S. aureus^L` are one value and one specimen type, so
a laboratory that begins to send `L` changes no result.

**What the sender is told,** one thing at most for each field:

- A code that names no coding system has a warning, until the source names a `test_code_system`.
  Set that once and the warning ends.
- A code without a name (`ND`, `1`) has one after that too, also with `L`, because a doctor sees
  the code alone. The laboratory ends it by sending the name.
- A specimen code that begins or ends with a space or has two in a row (`WANG ^Wangslijmvlies`)
  is not stored, and its name is.

**Nothing is read from such a code.** An `S`, a `POS` or a blood group stays the word that was
sent, no concept map translates it, and no flag is made of it. A doctor reads the name, so let
the laboratory send one.

**A specimen type is a code of HL7 table 0487 only when the laboratory says so:** `HL70487` in the
third component, the address of the table, or an OID your terminology server knows for it.
`LIQ^Liquor` is cerebrospinal fluid to a Dutch laboratory and "Liquid, Unspecified" in that table.
Without a system, or with `L`, the name of the laboratory is shown and the code is its own. With
another system (`LIQ^Liquor^99LAB`) the name, the code and that system are stored as sent. A code of
table 0487 in the second triplet, behind one of the laboratory, is not stored.

- **A second code with a coding system** (`SA^S. aureus^^3092008^Staphylococcus aureus^SCT`) has
  no warning. The laboratory's own code is the `defining_code` and the other stands in
  `mappings`, so an AQL query has to ask both. When the first code has no name, the name of the
  second is the text.
- **A sender that gets another name** (MSH-3, MSH-4) gets another address for its values and its
  specimen types, also when `test_code_system` keeps the one of its tests: ask for both.
- **A code means something only with its field and its test.** `K` can be potassium as a test and
  Klebsiella as a value.

#### The specimen in the order itself (OBR-15)

An order without an `SPM` segment can name its specimen in OBR-15, as older laboratories do:
`BLD&Whole blood^^Venous^ARM&Left arm`. The type (OBR-15.1), the collection method (OBR-15.3) and
the body site (OBR-15.4) are stored, and a type or a site without a coding system is stored as the
one of SPM-4 above: the name of the laboratory is shown, and its code stands under the sender.

- **The parts of the type stand between `&`.** `BLD^Whole blood^HL70070` says that whole blood is
  the additive (OBR-15.2), so a doctor sees `BLD`, and the sender is told that OBR-15.2 and
  OBR-15.3 are not stored. Let the laboratory send `BLD&Whole blood&HL70487`.
- **Another spelling is the same specimen.** `Liquor`, `liquor` and `Liquor ` are one type, here and
  in SPM-4, so an order sent again gives no second report. Another word is another specimen.
- **A type that says more is the same specimen,** here and in SPM-4: a name where the code stood
  alone, or `HL70487` where no system or `L` stood. The report keeps the type it has, and the `AA`
  says that the addition is not stored. Another name for the same code, such as `LIQ&Ascites` after
  `LIQ&Liquor`, is another specimen. With `HL70487` the code alone counts, so
  `LIQ&Ascites&HL70487` after `LIQ&Liquor&HL70487` is the same specimen, and so is `LIQ&Ascites`
  without `HL70487` or with `L`: the report shows the name of the table, and the `AA` says that the
  name of the laboratory is not stored. A code that the terminology server does not know in the
  table keeps the name of the laboratory, and then another name is another specimen here too. A
  laboratory with several specimens in one order sends a specimen number (SPM-2).
- **An `SPM` goes first.** Nothing of OBR-15 is stored beside one. The sender is told when the
  order names another type or body site than the `SPM`, and when it says something the `SPM`
  leaves out.
- **A report that an earlier release stored has no type.** The same report sent again is the one
  that stands: no second report, and nothing in the failures queue. The `AA` says that the type is
  not stored. It comes with a correction (OBX-11 `C`) that holds the whole report.

## Try a message before a sender goes live

`POST /operator/sources/{id}/try` takes one message through every step of a
delivery with the settings of a source and stores nothing. Create the source
with `"enabled": false`, try a message of each kind the sender sends, and enable
the source when the compositions and the losses are as you want them:

```sh
curl https://bridge.example.org/operator/sources/<id>/try \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/octet-stream' \
  --data-binary @message.hl7
```

The [operator API](operator-api.md#post-operatorsourcesidtry) lists what the
answer holds.

## Times without a time zone

HL7 v2 lets a sender leave the time zone out of a time, and a stored time needs
one. The bridge reads each time in the first of these that is there:

1. the offset of the time itself, such as `20260925143000+0200`;
2. the offset of MSH-7, which HL7 makes the default of the whole message (v2.4
   §2.16.9.7);
3. the `time_zone` of the source. Name a zone and not an offset, so that summer
   and winter are both right.

A date without a time needs no zone.

**How precise a time is.** Up to HL7 v2.5.1 a time can carry its degree of precision
in a second component: `Y`, `L` (month), `D`, `H`, `M` or `S`. It "is either the same as
or overrides the precision indicated by the first component" (v2.5.1 §2.A.77.2), so
`19500101^Y` in PID-7 is read as born in 1950, on no day. The same holds for every time
of a message, and for both ends of a range (SPM-17). A degree that is none of these
letters, or one that is finer than the time, which HL7 does not allow, is not read: the
digits of the time say how precise it is, and the `AA` has a warning (`W`) at that
component.

**When the clock changes,** one hour of the night occurs twice or not at all. A
time in the hour that occurs twice is read as the first of the two. A time in the
hour that does not occur takes the offset from before the change. That is the rule
of RFC 5545 §3.3.5, and the stored time shows the offset that was taken. The run
counts each such time as `clock-change`.

| A time of the message | Answer | In the failures queue |
|---|---|---|
| It names no zone, and neither does MSH-7 or the source | `AR` at that field, so the sender keeps the message. Set `time_zone` and let it send again | `time-zone-missing` |
| OBX-14, OBR-7, OBR-8 or SPM-17 of a result, RXA-3 of a vaccination, or TXA-4 or TXA-6 of a document holds something that is no date or time that exists, such as a month 13, or a year that stands for no date, such as `9999` (before 1800 or from 9999 on) | `AE` at that field, and nothing of the message is stored. Correct it at the sender, or leave the field empty. One OBX-14 in a message with other results holds back [its own result alone](#a-message-stored-in-part) | `time-unreadable` |
| OBX-14 or OBX-19 lies after MSH-7 | `AE` at that field. The clock of the device or the `time_zone` is wrong | `result-time-after-message` |
| RXA-3 of a vaccination lies after MSH-7 | `AE` at that field, and nothing of the message is stored: nobody gave it yet | `vaccination-time-after-message` |
| TXA-4 of a document lies after MSH-7 | `AE` at that field, and nothing of the message is stored | `document-time-after-message` |
| RXA-3 lies more than one day before the patient was born (PID-7), such as `19000101` for no date | `AE` at that field, and nothing of the message is stored. One of the two dates is wrong | `vaccination-before-birth` |
| RXA-3 of a vaccination that is told from history (RXA-9 is a code of `NIP001` other than `00`) is any of the three above: no date that exists, after MSH-7, or before the birth | `AA` with a warning (`W`) at each such RXA-3. The vaccination is stored as one whose date nobody states, and the rest of the list is stored as it is. The failures queue lists the message as `vaccination-date-left-out`, so that a person compares the birth date and these dates. Nobody can correct a date that was copied from paper; a vaccination that was given now keeps the `AE` | |
| Every such vaccination with a date lies before the birth | `AE`, and nothing of the message is stored. The birth date (PID-7) is most likely the wrong one, and the good dates would be lost | `vaccination-before-birth` |
| A time names its hour and no minute (`2026092514`, or `^H` beside it), and the record holds it | `AA` with a warning (`W`) at that field. The time is stored as the full hour, since FHIR has no time of the day without its minutes | |
| OBR-22 of a report names a day and no hour | `AA` with a warning (`W`) at that field. The record takes a time of the day there, so the field is not stored. The day a document was written (TXA-6) is stored as that day | |
| OBX-19 holds something that is no date or time that exists | `AA` with a warning (`W`) at each such field. The result is stored without the time of its analysis | |

A message can say who may see its content: a confidentiality (ORC-28 or MSH-26
above `N`, TXA-18 other than `U`), a protection indicator (PD1-12 or PV2-22 other than `N`) or an ARV segment. A
field with a text and no code counts too. The record does not act on it, since openEHR keeps
access outside the content. The content is stored, the `AA` has a warning (`W`) that names each
such field, and the failures queue lists the message as `restriction-not-kept`, with the
fields and the composition. A message of several orders is stored as several compositions and the entry names one: every
composition of the message is meant, and you find the others by the message number in their
`feeder_audit`. **Let somebody at your site read that entry at once and restrict
the access in the record itself**: until then everybody who can open the record sees the
content. The confidentiality of a document (TXA-18) is also
[kept with it](../evaluate/hl7v2-document-mapping.md), which closes no access either.

A time of the day is after its message when it is more than 15 minutes later than MSH-7,
so the clocks of the devices and the systems that send may differ by that much. A date
alone names no zone, so it is after its message only when it is more than one day after
the date of MSH-7: a dose of just after midnight on the 27th passes when MSH-7 is still the
26th in UTC. A year or a month alone is after its message when its first day is, so `2027`
is refused in a message of 4 December 2026 and passes on the 31st. A vaccination is before
the birth when its date is more than one day before PID-7. No specification says how far
two clocks may differ: this is our own design.

**The time of a result** is when the specimen was taken, or when the patient was
measured. The bridge takes the first of these that the message fills:

1. OBX-14, the result's own time.
2. OBR-7, the time of its order, up to OBR-8 when the specimen was collected over a
   period, such as urine of 24 hours.
3. SPM-17, when the order has one specimen.

Two of these times are the same when they agree to the coarser precision of the two, so
`08:15` and `08:15:30` are one moment, and the bridge keeps the finer one. A day alone
never makes the points of a curve one, and never takes the hour of another result. A
correction that names the time less precisely leaves the time as it stands.

An order whose results have several times, such as a glucose curve, is stored as a
report for each time, and each report has the order numbers, the specimen and the
conclusion. HL7 v2.5.1 §7.4.2.14 has OBX-14 hold the time the specimen was collected. A
laboratory that writes the time of its analysis there gets a report for each of those
times, so let it write that time in OBX-19.

**A result without any of these is stored, and the record says so.** The `AA` carries
an `ERR` at OBR-7. The event in the record is named `Time of measurement not stated`,
and the comment of the test result says the same. An event cannot do without a time in
openEHR, so it has the latest the result can be of: the time of its analysis (OBX-19),
or else when the message was made (MSH-7). The `feeder_audit`
names that time as filled, so the patient summary, the description of a document and
the OMOP load never take it for the time of the measurement
([A time nobody stated](../integrate/fhir-facade.md#a-time-nobody-stated)). Over FHIR the report has no time and says
that it is unknown. A search by date finds the report at that latest time. No
specification says what a receiver does without a time: this is our own design.

## Patient triggers and the inbound intake

With `[inbound]` on, the face stores the patient of an ADT patient trigger
in the inbound intake before it answers, and the intake's workers register
the patient with the identity source and ensure its one EHR
([The inbound intake](../integrate/inbound.md)):

- A01, A04, A05 and A08 (IHE ITI-8) and A28 and A31 (IHE ITI-30) store the
  message's `Patient` as an upsert, keeping only its names, birth date,
  gender, deceased status and multiple birth (PID-24 and PID-25), and its
  identifiers in the source's `patient_domains`. The birth order is among them
  because twins who are not named yet can agree on everything else.
- A message about a visit (A02, A03, A11, A12, A13) that says whether the patient
  died (PID-29 or PID-30) stores the `Patient` too, so the death reaches the
  identity source. PID-30 `N` takes an earlier death back. The death stands in the
  visit as well, when the sender's [visits](#visits) are stored. Without them an A03
  itself is still answered `AE`. With `[inbound]` off it is answered `AE` at PID-30
  and listed as `death-not-registered`.
- **A cancelled discharge (A13) takes back the death it stated**, in the identity
  source and in the visit, when it says nothing of the death itself. The bridge
  remembers every statement of a death: one for the discharge of each visit, and one
  for all other messages together. When none is left, the patient is stated neither
  dead nor alive, and the A13 is listed as `death-taken-back`. While another stands,
  such as an A08 that repeats PID-29 and PID-30, the patient stays dead and the A13 is
  listed as `death-still-stated`. Both are answered `AA` with a warning at PID-30. A
  PID-30 in the A13 itself decides. An A13 without a visit number (PV1-19) names no
  discharge, so it takes no death back, and is listed as `death-still-stated`.
- **PID-30 `N` in a message that names no visit** (A28, A31), or another one, ends the
  death in the identity source and leaves the visit that holds it as it is. It is
  answered `AA` with a warning at PID-30 and listed as `death-in-visit`: send the `N`
  in an A08 of that visit too.
- **A death in a message older than one that denied it** is stored neither in the
  identity source nor in the visit. The message is answered with a warning at PID-30
  and listed as `death-denied-since`. If the patient did die, send an A08 with PID-29
  and PID-30 now.
- **A field that is left out takes nothing away in the patient index** (HL7 v2.4
  §2.7), although the index is updated as a whole:
  - Two messages about one patient are read one after the other, also when they arrive at
    the same moment at two instances of FerroBRIDGE. A message that waited longer than ten
    seconds for the other one is answered `AR`, and its `ERR` says that another message
    about the patient is still being stored: send it again. Let your interface engine
    repeat a message on `AR`. A message that failed half way holds the patient until it is
    sent again, for five minutes at most. When it is never sent again, the next update
    that leaves the death out can reach the index without it, and without a warning.
  - A death that stands goes along with a message that does not name it. An A01, A04,
    A05, A08, A28 or A31 that leaves it out is answered with a warning at PID-30 that
    the patient stays recorded as dead. If the patient lives, send `N` or `""` in
    PID-30.
  - The bridge keeps no name, birth date, sex or birth order. When a message leaves
    out one the index was given (PID-5, PID-7, PID-8, PID-24 and PID-25), nothing of
    it is handed on. It is answered `AA` with a warning at the field and listed as
    `patient-not-updated`. Let a sender always fill these fields.
  - A death, or its end, that the index was not given yet is handed on all the same,
    since a wrong death is worse there than a missing detail. The index then no longer
    holds the detail the message leaves out. The message is listed as
    `patient-detail-lost`, with a warning at the field. Send an A08 with
    all of them.
  - `""` does delete the value.
  - The bridge knows what the index holds only from the messages it handed on itself.
- A40 and A47 store the source's merge statement: the prior identifier in
  MRG-1 is replaced by the identifier in PID-3, which reaches the identity
  source as a Resolve Duplicate. The bridge merges the two numbers of one
  assigning authority: the first of the source's `patient_domains` that has a
  number in both fields, whatever other numbers stand beside them. Without such a
  pair the message is answered `AE` at MRG-1, or at PID-3 when that has no number
  in `patient_domains`, and nobody is merged. A warning names each other number in
  MRG-1, which is not merged.
  - Two authorities are one when their ISO or UUID universal ids are the same. Without
    such an id the name, the universal id and its type all have to be the same.
  - A number that PID-2, PID-3 and PID-4 have from two authorities merges nobody.
  - A number is never merged into itself: the next pair is taken, or none.
- An A06 or A07 changes a visit and merges nobody, also when its MRG-1 names another patient
  number. PID says who the patient is, and a warning at MRG-1 tells the sender. Send an A40.
- A24, A30, A37 and A43, which link, merge, unlink or move patients, are answered `AR`
  and change nothing. Do in the patient index by hand what they ask.
- A [repeated message](#a-repeated-message) stores nothing again. Another
  message under the same MSH-10 is an event of its own. An event stamped
  (EVN-2, or MSH-7 when EVN-2 has no time) before the one its patient already applied or waits on is
  kept as superseded and changes nothing, but for a [merge](#the-order-of-a-senders-messages). When it states or takes back a death, it is
  answered with a warning at PID-30 and listed as `death-not-in-index`, and the next
  message about the patient brings the death along.
- The record is sealed under `[state.seal]` and cleared once applied, once
  an operator discards its parked item, or after
  `[inbound] parked_body_retention` in a park.
- `AA` follows the store's commit. A store that cannot take the event
  answers `AE`, so the sender sends the message again; the message's
  clinical entries are not committed then.
- A registration that carries nothing a mapping takes is still answered `AA`: its
  patient is stored, and the entries nothing took are counted. With a result
  (OBX) that no mapping takes it is answered `AE`, since an `AA` would lose the
  result. The patient is registered in both cases.
- With `[inbound]` off, a registration that carries nothing a mapping takes is
  answered `AE` and listed as `patient-not-registered`, since it did nothing.

A registration is answered once the intake holds it, and applied a moment later.
A result or a visit that arrives in between finds a patient nobody knows yet. The
face then looks for a registration of the same identifier in the intake,
whichever source sent it, and waits for it. The wait holds up the later messages
of that one connection and no other connection, so they stay in order. Set
`[hl7v2] registration_wait` under the time your senders wait for an answer.

### Results while a registration is stuck

A result of a patient whom the identity source does not know yet, and whose registration was refused, is stored nowhere. A patient whom the
identity source knows is not touched by this: an update or a merge that is refused holds no result back.

- While the registration is still tried, the result is answered `AR`, so the sender sends it again. With the shipped `[inbound]` values that lasts
  about 17 minutes at most. A refusal ends it at once.
- From then on each result is answered `AE`, `registration-parked`. **This has no end of its own**: it lasts until a correction arrives or somebody
  settles the registration. An `AR` here would have the sender repeat this one result and hold up those of everybody else.
- Do not expect a sender to repeat an `AE` by itself, since it says that the message cannot be taken as it is. Once the patient is registered, have the laboratory send the refused results again. Each is
  in the failures queue with its MSH-10 until it was taken.
- You are told by the failures queue, at once: one entry for the registration and one for each refused result. A
  [notice](configuration.md#notifications) goes out for the parked registration when a destination is set. Set one, and look at the queue every day.

### The order of a sender's messages

The order in which a sender's messages arrive is the order in which they are applied to a patient, also when they arrive
faster than the bridge applies them, as when an interface engine sends what it kept during an outage:

- Of updates in a row that name the patient in the same way, the newest alone is applied when it states no less: each one is the whole patient. A corrected
  given name or birth date is applied by itself.
- A merge (A40, A47) is never replaced by a later message. It is applied after what came before it about either of its two
  numbers: their registrations, and an earlier merge into the number that ends. It holds up no other patient.
- A merge that waits is tried again after each wait of [`[inbound]`](configuration.md#inbound) `backoff`, up to `max_attempts` tries.
  Then it is parked with the reason `merge-awaits-registration`, and the [failures queue](operator-api.md#get-operatorfailures) lists it.
  Settle the registration it waits for, and retry the merge.
- A merge waits while an operator is asked whose one of its two numbers is (`number-of-another-person`), from whichever source that
  message came. It has no entry of its own then: the entry of the number counts it among what waits behind it. The correction, or
  "One patient", starts it by itself. It waits too while a worker applies a registration under the number it goes into. When you discard the message in question, a merge that came before that and does not name the patient
  it goes into, by a given name and a birth date, is parked as `merge-behind-discarded`, also when a later message about the number was applied. When the bridge cleared that message meanwhile (`parked_body_retention`), the merge is parked as
  `merge-number-in-question`, and a later message about the number that is applied starts it still. When none comes, discard the entry of the
  number first, and retry the merge after that. A retry before that only has it wait again.
- A merge that waits and does not name the patient it goes into, by a given name and a birth date, is not applied by itself when a patient with
  another given name or birth date was sent to the patient index under that number after the merge came, nor when a message without one of
  the two was. It is parked as `merge-number-changed-since`, since the number can be somebody else's by then. A merge that does name its
  patient is applied then only when the patient index has the same given name and birth date, so a twin is asked about too. Look in the source system whether both numbers are of one patient, and retry the merge or discard it.
- A merge into a number whose registration was refused for another reason is sent to the identity source when it names the patient it goes
  into, and waits when it does not. When the identity source refuses it, it is parked as `feed-refused`. The correction of the
  registration starts it by itself in both cases.
- A merge states the patient it goes into (PID-5 and PID-7). When the patient index has another person under that number, by the rule of
  [another person](#a-number-of-another-person), both the given name and the birth date differ, and nobody is merged: it is parked as `merge-into-another-person`, and a retry compares
  again. When the message names only one of the two, a given name or a birth date, that one has to agree. A merge that names neither is
  not compared. The number can be given to somebody else while a merge waits for you. The entry says when something about the number it
  goes into was applied after the merge was sent: look whose that number is now, before you retry.
- A merge recorded before the last message about its old number is not applied by itself, since the number can be
  somebody else's by now. The answer is `AA` with a warning at MRG-1, and the merge is parked with the reason
  `merge-older-than-applied`. Look in the source system whether both numbers are of one patient. Retry the entry to have the
  merge applied, or discard it.
- A merge into a number that nobody sent a registration of is refused by the identity source. It is parked at once, as `feed-refused`.
  Send the registration, and retry the merge.
- A message about a patient that is refused holds the later ones about the same patient number, a merge too, since the refusal can
  mean that the number is somebody else's. The entry says how many messages wait behind it, how many of them are merges, and how many say
  that the patient died.
- While a person is asked whose a number is, an update that is beyond doubt of the patient who has it does not wait, a death too. Its given
  names in their order, family names, whole birth date and sex are those of the one active patient whom the patient index has under the number, and the
  index states all of them. It waits when one of these is left out, when the birth date is 1 January, when it or the index says that the patient
  was born with others and the birth order is not the same, when it can be of the person of the refused message as well (nothing that both state of the given names, the birth date and the sex differs), when an update
  recorded later passed already, and when it came after a merge that waits.
  - A death that waits needs you at once. The entry says it, and a [notice](configuration.md#notifications) goes out for it when a
    destination is set, also when one went out for the entry before.
  - After "one patient", the patient index shows what the source recorded last (EVN-2, else MSH-7). When that is a message that did not
    wait, its name and birth date are put back after the refused ones, one after the other, so a typing error that is put right since does
    not stay. Your patient index shows the older name for a moment. When one of the two messages does not say when it was recorded, the name,
    the birth date and the sex of the refused one stay: have the source send the right message once more. A death stays in each case. After
    "another patient" nothing of it changes.
  - A message that can be of the patient who has the number never closes the question about the other person. Two children born on one day,
    who share a name or not, and a father and a son of one name are asked about until you answer. Only a refused message that leaves out
    the given name or the birth date is put right by one that states both and differs from it in nothing.
- When you discard a message, the next one goes on and is judged by itself. A merge behind the discarded message is never applied
  without you: it is parked as `merge-behind-discarded` once it is next.
- A correction frees them. Send an A28, A08 or A31 of the same patient number with what was wrong put right, and with a given name and a birth date
  where the refused message had them. EVN-2 may be the time it had at first. The bridge applies it
  in the place of the refused message, then what waited in its order, and closes the entry. A correction that is refused too, or that names
  another person, changes nothing. While a person is asked whose the number is, neither does a message with the name and the birth date of the
  patient who has it, such as a son of the same name. A message that leaves out the given name or the birth date changes nothing either, and waits: it does not
  say whose number it is.
- When a merge that ends the number waits behind the refused message, the number can be somebody else's after it, such as a twin's. So a
  later message with another given name or another birth date than the refused one is no correction then, and the entry stays open for
  an operator. The same holds when the refused message left out one of the two. A later message is a correction when both it and the merge
  state a time in EVN-2 and its own is earlier: give it the time the refused message had. MSH-7 does not count here. When the source cannot
  do that and it is the same patient, answer `number-of-another-person` with **One patient**, or discard the refused message, and then
  decide about the merge.
- **FerroPIX v0.0.79 and later decides whose a number is, and one person answers there, once.** The bridge reads in the
  `CapabilityStatement` of the patient index that it never writes one person over another, at the moment it finds another person
  under a number. It then sends the whole registration once and asks nobody here. FerroPIX keeps it, and the entry reads
  `waits-for-the-patient-index`, or `death-waits-for-the-patient-index` when the message says that the patient died. Answer it in
  FerroPIX, under **Same patient?**. "One patient" is not offered for it here. The bridge sends the registration again when FerroPIX
  announces a change of the patient (ITI-93), and by itself after 15 minutes, then ever later up to once a day, for 30 days. Its record
  is kept as long, also past `parked_body_retention`. After that, a retry sends it.
  - One patient: FerroPIX takes the registration, and the entry closes.
  - Two persons: the entry becomes `needs-a-number-of-their-own`, and the bridge keeps their registration until you dismiss it or
    `parked_body_retention` is over. The entry then stays open as `number-still-in-question`. It stores nothing of it by itself. Give the second person a number of their own at the source, have what
    came for them sent again under it, their results too, since the bridge has no copy of a result it answered `AE`. Then dismiss the entry.
    Dismiss it last, and then [say why the number has one patient](#after-a-question-is-dismissed).
  - Until the entry is closed, a message that differs in the given name, the birth date **or** the sex from the patient who has the
    number is not stored, and neither is one that does not state the same first given name, written out: a device that sends no name, a
    temporary name, a later given name alone, an initial, or the same names in another order, as a twin can have. It is answered `AE` and listed as
    `number-decided-in-the-patient-index`. A merge of that number waits, and so does a death that is not beyond doubt of the patient who
    has it.
  - A refused message that registers or updates another person whole (such as A01, A08, or an A31 that states a death) still has FerroPIX
    asked. What else it says is stored when the source sends it again after the answer. A result, or a message that leaves out a detail
    the patient index holds, asks nobody: have the source register the person whole first, as with an A31.
  - Another patient under a number of an `authoritative` domain reads `refused-as-another-patient`: FerroPIX keeps nothing and asks
    nobody. The entry says what the source has to send.
  - A message that states a death is not stored either when only the given name or only the birth date differs.
  - While a death waits for a data steward, a correction is not taken: an A31 waits behind the death, and an A01 or A08 with one
    difference is answered `AE` and has to be sent again after the answer. When the death cannot wait, have the data steward answer at
    once.
  - After "one patient" for a refused message that states a death, the bridge knows the death as one of the patient who has the number. A
    later A08 without PID-30 leaves it in the patient index, and PID-30 `N` or `""` takes it out. Have the refused message sent again all
    the same: what else it says is stored then.
  - A death that FerroPIX does not keep, under a number of an `authoritative` domain, reads `death-before-its-correction`: send the
    correction first, then the death in a new message.
  - The correction for these last two can be an A01, A08 or A31. An A01 or A08 is answered `AE`, since one thing still differs, and
    FerroPIX is sent the registration in it. Send it again after that, and it is stored whole.
  - A merge of a patient who is another person stays a question for an operator here, since FerroPIX does not ask about it.
- A message that is older than what the bridge has of the patient, by EVN-2 or else MSH-7, is left out. The answer has a warning at that field.
- A message whose time there lies more than 15 minutes after its arrival is taken as one without a time: it is applied in the order it came
  in, and holds back nothing that comes later. The answer has a warning at that field. Correct the clock of the sender, or the `time_zone` of
  its source.
- An entry about a merge shows both numbers. A retry of it, or of the message before it, puts the two patients together, and so does "One patient".
  When the merge does not say in full whom it goes into, or your patient index offers no search, the console repeats both numbers and asks you to
  confirm that you compared them. When something came about the number it goes into since you looked, nothing is applied and you look again.
  When you retry several entries at once, one with an HL7 v2 merge in it stays (`merge-stays`): decide about it by itself. A merge from a
  [webhook source](../integrate/inbound.md#resolve-and-apply) is retried with the others, and its entry shows no numbers.
- A discard drops the refused message alone. When a merge waits behind it, the entry stays open with the reason
  `merge-behind-discarded`: retry it to have the merge applied, or discard it too. Updates without a merge among them go on by themselves,
  with one exception. When you discard a message that asked whose the number is, a message that leaves out the given name
  or the birth date is not applied, whether it waited already or comes later: the entry opens again and asks the same about that message,
  until one that states both is applied. A retry
  of a merge behind such a message asks this first.
- After `[inbound] parked_body_retention` (7 days unless set) the bridge clears the records that wait there. When a merge was among them, the
  history of the entry says so: do the merge in the patient index by hand, or let the sender send it again. When a death was among them, the
  history and the entry say so until the entry is closed: that death is in no record, so have the source send the message again. A
  [notice](configuration.md#notifications) goes out a day before, or at half the time when you keep them for less than two days. An entry
  that the bridge sends again by itself (`waits-for-the-patient-index`) keeps its records until that ends.
- An entry that asks whose a number is stays open when its message is cleared, as `number-still-in-question`. No later message closes
  it: the bridge cannot tell any more whom it was about. A message that is beyond doubt of the patient who has the number is applied,
  every other one under the number waits, and a result that does not state the same first given name as that patient, or differs in the birth date or the sex, is not stored. Look whose number it is:
  - Two persons: give the second one a number of their own at the source, have their registration sent again under it, and their held
    results too. Then dismiss the entry.
  - One patient: dismiss the entry, then have the registration sent again.
  - Dismissing drops the registrations that wait there, so have those sent again as well. A merge that waits there keeps its entry. When
    one of them says that the patient died, the history says that this death is in no record.
- <a id="after-a-question-is-dismissed"></a>After you dismiss an entry that asked whose a number is, results under that number are compared
  as strictly as before: the other person can still be sent under it. Results without a name stay held, also those of the patient who has the
  number, and so is a FHIR write that names its patient by the number alone. The dismissed entry says so, and ends it when you choose one of two:
  - **Other has own number**, once the other person is registered under a number of their own and their results come in under it.
  - **They were one patient**, when you found that the two were one all the time.

  If the answer is wrong, results of the other person go into this patient's record, and you cannot take it back there.

  A question that you dismissed before v0.0.52 holds nothing.

The sender has read `AA` in each case: the message is stored, and a merge that is parked is not lost. Until
it is applied, the identity source knows two patients.

## Visits

A visit is one composition in the record, however many messages tell of it. The
bridge finds it again by the visit number (PV1-19), and each later message writes
a new version of it. The shipped set
[`hl7v2-visit`](../evaluate/hl7v2-visit-mapping.md) does this, and it runs when
`[mappings]` names nothing ([what a site needs](#what-a-site-needs-before-a-message-is-stored)).
A sender that names `profiles` of its own names this one as well to keep its visits:

```json
"profiles": { "Encounter": "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-visit" }
```

Without the set or that line the visit is left out. A message that also registers the
patient, such as A01, is still answered `AA`, and an `ERR` segment with the severity
`W` says that the visit is not stored. A message that then has nothing to store, such
as A02, is answered `AE`, and its first `ERR` names the set to add. The same holds for
a visit without a number and for a planned one, where the `ERR` says which it is.

| Message | What it does to the visit |
|---|---|
| A01, A04 | Opens it |
| A02 | Changes the place |
| A12 | Takes back the transfer that happened at its EVN-6, or without EVN-6 the last one: the patient is at the place it names (PV1-3) |
| A03 | Ends it |
| A13 | Takes the end back, and a death the discharge stated |
| A06, A07 | An outpatient is admitted, or an inpatient becomes an outpatient: changes the class, the place and what else the message names. The visit goes on and [keeps its start](#an-admission-during-a-visit). An A06 whose MRG-5 is not PV1-19 opens [a visit of its own](#an-admission-under-a-new-visit-number), and such an A07 goes back to a visit that is open. When the bridge knows no visit under PV1-19, an MRG-3 that is neither PV1-19 nor PID-18 opens one with an A06, and is refused with an A07 |
| A08 | Changes what the message names |
| A11 | Withdraws it: a deletion, and the earlier versions stay readable. A visit another application wrote into stays, and the message is refused. So does one whose patient an A06 admitted since: send an A07 for an admission that did not take place |

No other ADT message changes a visit. One about a visit, such as a planned admission (A05), a
leave (A21, A22) or a change of a doctor (A54), stores nothing of it. When the message brings
something else that is stored, the `AA` has a warning at PV1-19 that says so, and without that
the message is answered `AE` with the same words.

A visit that no A03 ends stays open: over FHIR it reads as `in-progress`, also after years, and also
when the patient has died. That holds for a clinic visit opened by an A04 too. Send an A03 for each
visit, with the time it ended in PV1-45.

- **A message changes only what it names.** What it leaves out stays, and `""`
  takes a value away (HL7 v2.4 §2.7).
- **The order of arrival does not matter.** The bridge remembers when the message
  that last set each part was recorded (EVN-2, or MSH-7 without it). An older
  message changes nothing a newer one set, and is answered `AA`. Of two messages with
  the same EVN-2 the one that was made last (MSH-7) counts as the newer one. When those
  are the same too, the order of arrival decides.
- **The class and the place** are those of the last event to happen, which can be entered long
  after it. An event happened at its EVN-6. Without one an A01, A04 or A06 happened at its PV1-44
  and an A03 at its PV1-45, and else the time of entry stands in (EVN-2). A PV1-44 later than the
  EVN-2 of its message is a planned or rounded hour and orders nothing. Nor does one of an A01 or A06
  that is the time of the arrival or lies before it. An A08 that names another class corrects it
  whenever its event was. When a late message shows that an earlier one had the right class, the class
  waits for the next message that names it.
- **To correct the class of a visit, send an A08.** An A01 or A04 sent again with its old PV1-44 does
  not correct it.
- **An A01 or A06 whose PV1-44 is midnight,** because only the day was typed, counts from midnight when
  no message states the arrival. After a transfer in the emergency department the record can then keep
  that place. The message gets a warning at PV1-3 and is listed as `visit-place-differs`: send an A02.
  Better: let the sender leave PV1-44 empty when it does not know the hour.
- **The place** goes by when each event happened, so
  a transfer entered late moves nobody back to a ward they left. Only an arrival, an admission,
  a transfer and a change of class have a time here: an A08 that names the ward again does not hide a
  transfer that is entered after it. A bed an A08 named goes with the transfer that is
  cancelled. The record holds one
  place, and its `FEEDER_AUDIT` says since when the patient is there
  (`visit-place-since`) and which field said so. An A06 or A07 that names a place counts as
  an event at its own hour too, so a transfer of before it moves nobody. The places before it are in the
  earlier versions of the composition. An A01 or A04 that arrives after a transfer,
  or after an A08 or another message that named a new place, moves the patient when it is
  another admission: it says in EVN-6, or in a PV1-44 the
  visit does not have, that it took place after that, or it is the first A01 of a
  patient who only arrived (A04). Any other one is the admission sent again or its time
  corrected, so the patient stays where the later message put them. The same holds for a
  visit the bridge first learnt of from another message, such as an A08 of a stay that was
  running when the site connected. When it names another
  place, the `AA` has a warning at PV1-3 and the message is listed as
  `visit-place-differs`: if the patient is there, send an A02. A day without an hour, in
  EVN-6 or PV1-44, does not say that it was after a move of that day. When a message shows that
  the record has the wrong place and does not name the right one, the record keeps what it shows,
  and that message is warned of and listed under the same code. So is a transfer that happened
  before the admission was entered and is entered after it, when the admission does not say when it
  took place: nobody can tell which was first, and the place of the admission stays.
- **The start** is PV1-44. Without it the event's own time stands in: EVN-6, or else
  EVN-2. The composition says in its `FEEDER_AUDIT` which one it was, so nobody
  takes the time of entry for a stated admission. The end (PV1-45) works the same.
- **A message sent again moves neither.** Of the times nobody stated, the earliest
  one is the start: an arrival at 10:00 and an admission at 14:00 are one visit that
  began at 10:00. A second A03 without a time of its own leaves the end where it is,
  and one with another EVN-6 or PV1-45 corrects it. An A13 takes back the discharges
  up to it, not those after it.
- **An A01 or A04 after the end** that says when the patient came is refused, so the
  record never says that a visit is over while the patient is in bed. One without that
  time can be the first admission sent again. It is answered `AA`, the end stays, and
  an `ERR` with severity `W` asks to look.
- **A death** (PID-29, PID-30) stands in the visit with its time. When the message
  gives no time, the record says that it is unknown.
- **The patient class and the admission type** are stored as the terminology server
  translates them. A code of the site's own is stored as sent, until the terminology
  server has a new version of the table's `ConceptMap` with that code in it
  ([how FerroTERM takes one](https://ferroterm.eu/docs/integrate/persisted-resources.html)).
  A reason without a code system is stored as a text.
- A visit is numbered by who issued the number. The same number from another
  hospital is another visit.
- A message with no PV1-19, or for a planned admission (PV1-2 `P`), stores no
  visit.

A message that does not fit its visit is refused, and is listed under **Failures**:

| Reason | What it means |
|---|---|
| `visit-unknown` | A change to a visit the bridge does not know, without PV1-44 to say when it began. An A06 needs none: the visit began at the admission then |
| `visit-time-missing` | The message has no readable time for the start, the end or the event |
| `visit-cancelled` | A change to a visit that was cancelled before |
| `visit-changed-since` | A cancel of a visit that a later message changed |
| `visit-ends-before-start` | The visit would end before it began |
| `visit-ended` | An admission or arrival after the end of the visit |
| `visit-shared` | A cancel of a visit into which another application wrote |
| `visit-place-unnamed` | A cancelled transfer that does not say where the patient is |
| `visit-renumbered` | An A07 that gives the visit another number (MRG-5), while no visit is open under PV1-19, or that gives an unknown visit another account (MRG-3). Nothing says when that visit began: send an A04 for it with its start in PV1-44, or an A13 when it was ended too early, and then the A07 again |
| `visit-to-be-ended` | An A06 or A07 brought the patient under another visit number, and the visit before stands open beside it. The message is taken. Send an A03 for the visit before, which closes the entry. For an admission that did not take place, send an A07 under its number without MRG, and then an A11 |
| `visit-admitted-since` | A cancel (A11) of a visit in which the patient was admitted (A06), or such an A06 that arrives after the cancel. An A11 withdraws the arrival too. Send an A07 for an admission that did not take place, and an A11 after it only when the patient never came |
| `visit-place-differs` | A cancelled transfer, or an admission sent again after the patient was moved, whose PV1-3 is another place than the one the patient stays at. Or a message that shows that the patient is at another place than the record says, and does not name it. Or a transfer that happened before the admission was entered, when nobody can tell which was first. Or a new admission (A01, A06) that by its times lies before the last transfer. The message itself is taken |
| `visit-begins-at-its-end` | A discharge (A03) before the first time the bridge has of the visit, which only says when it was entered. The message is taken, and the visit begins when it ended. Check PV1-45 with its year, and send the A03 again when it is wrong. When it is right, send the A04 with its time in PV1-44 |
| `death-still-stated` | A cancelled discharge or admission of a patient who stays recorded as dead. |
| `death-taken-back` | A cancelled discharge that alone stated the death, which is gone with it. |
| `death-in-visit` | A patient who is not dead, while another visit holds the death. |
| `death-denied-since` | A death in a message older than one that says the patient is not dead. It is not stored. |
| `death-not-in-index` | A death, or its end, in a message older than one the patient index took. |
| `patient-not-updated` | A message that leaves out a detail the patient index holds. Nothing of it was handed on. |
| `patient-detail-lost` | A death, or its end, that went to the patient index without a detail the message leaves out. The index no longer holds that detail. |
| `visit-not-in-record` | The composition was removed from the record |
| `visit-of-another-patient` | A cancel of a visit that belongs to another patient, or an A07 back to one |

What the rows of a death and of the patient index say of the patient holds when the rest of the message is refused too, and the warnings at the PID stand in that answer as well.

When two messages about one visit arrive at the same moment, one is answered `AR`
and the sender sends it again.

### An admission under a new visit number

Some systems give a patient a new visit number at the admission, and name the one before in
MRG-5 of the A06. The bridge does not join two visits:

- The visit of PV1-19 is opened. It begins at the time of admission: PV1-44, or without it the
  time of the A06 itself.
- The visit of MRG-5 is not changed. While it is open, the sender gets a warning at MRG-5 and the
  failures queue lists it as `visit-to-be-ended`. Its A03 ends it and closes the entry. Until then the
  patient reads as present in both, and that visit counts on, also after the patient went home: a list
  of who is present and a length of stay are wrong. Of two open visits, the one that began last says
  where the patient is, unless an A07 brought the patient back: then the visit in the queue is the one
  that is over.
- The bridge cannot end the visit itself. Who reads the queue asks the sender for the A03. A dismissed
  entry leaves the visit open, and nothing tells of it any more.
- When the bridge holds no visit of this patient under MRG-5, the warning says that. When an open
  visit of another patient has that number, the failures queue lists it as
  `visit-before-of-another-patient`: a merge (A40) of the two patient numbers is missing, or PID-3
  or MRG-5 is wrong. Dismiss the entry once the sender has corrected it.
- When MRG-5
  names no authority, that of PV1-19 is taken. The same number of two authorities is two visits.
- HL7 v2.5.1 §3.3.6 names the prior account for this message (MRG-3), and not the prior visit. An A06
  with MRG-3 alone, whose PV1-19 is unknown here, opens the visit too. A visit is not found by its
  account, so the sender gets a warning at MRG-3 and nothing is listed: a visit the patient had under
  another number needs its own A03.

**An admission that did not take place** is taken back with an A07 that has the old visit in PV1-19
and the new one in MRG-5. When the old visit is open, the patient is in it again, its entry in the
queue closes, and the visit of the admission is listed instead. Send an A07 under the number of the
admission, without MRG, and then an A11: that withdraws it and closes the entry. An A07 to a visit
that is unknown, or that had ended by then, is refused with `AE` at MRG-5, `visit-renumbered`, and
changes nothing. One to a visit of another patient is refused as `visit-of-another-patient`.

**An A07 back that names the account alone (MRG-3), or has no MRG, does not end the visit of the
admission.** The bridge does not find a visit by its account, so the message is taken, that visit stays
open and nobody is told. Have the sender name it in MRG-5, or withdraw it as above.

### An admission during a visit

A patient who comes to the emergency department at 9:00 (A04) and is admitted at 10:00 (A06)
has one visit, and it began at 9:00. Many systems repeat one PV1-44 in every message. What it
means depends on the messages the bridge has of the visit, and never on their order of arrival:

- **Without an A06 or A07** PV1-44 is the start of the visit, whichever message has it.
- **With one** only an arrival states the start: the PV1-44 of an A04 that lies before the change of
  class, whenever it was entered, or that of an A01 when the visit has no A04. The newest one counts.
  Without one the start is the time of the A04 or A01 itself (EVN-6, or else EVN-2).
- **The PV1-44 of every other message** is then the time of admission, also in a message of before
  the A06, and a corrected one replaces it. One that repeats the arrival says nothing of the
  admission. Without PV1-44 the A06 itself says when it was. An A07 ends the admission: a later
  PV1-44 is none.
- **The arrival comes before the admission.** An A04 with an EVN-2 later than the admission and no
  EVN-6 or PV1-44 was entered after the fact, so the visit begins at the admission: whoever was
  admitted at 10:00 was there at 10:00. Such an A04 changes neither the class nor the place.
- **A discharge** is refused when it lies before an arrival or an admission whose time a message
  states. An A03 can end a visit before a time of entry (EVN-2). The record then begins the visit when
  it ended and says so (`visit-start-read-from` `PV1-45`), the sender gets a warning at PV1-45, and the
  message is listed. Any other message with such a PV1-45, as one of an earlier visit, is refused.

The sender gets a warning at a PV1-44 that is not the start, and nothing is listed.

- The time of admission stands in the `FEEDER_AUDIT` of the visit (`visit-admitted-since`), with
  the field it was read from. PV1 is kept there as it was sent too. The archetypes of the visit
  have no element for it, so it is no data value and a FHIR read does not show it.
- A length of stay counted from the start of the visit has the hours in the emergency department
  in it.
- To correct the start, send the A04 again with the right time in PV1-44.
- An A07 changes the class back. The time of admission stays.

### A visit that names no clinician

HL7 makes the operator (EVN-5) and the doctors of a visit (PV1-7, PV1-8, PV1-9) optional.
The composer of a visit that names no operator is then the system that sent it (MSH-3), and
the record says that nobody stated it. A read over FHIR shows no author then. PV1-7 names who
treats the patient and not who wrote the message, so that doctor stands in the visit as the
attending one and never as its author.

Set `device_identifier_issuer` in the source also when your CDR asks for no professional.
Without it the composer is a name alone, such as `ADT`, and somebody who reads the CDR directly
cannot see that it is a system and no person. With it the composer has an identifier of the
type `device`.

A CDR can ask for a professional: FerroEHR stores what a system relays only when it names one
by a number, or when the system itself is the author under a grant of its own. Choose before
you connect the sender:

- The sender fills in EVN-5 or PV1-7, each with the number (XCN.1) and the authority that gave
  it (XCN.9).
- You set `device_identifier_issuer` in the source, and give FerroBRIDGE's client in FerroEHR a
  `commit_composition` grant with the origin `device` and that same issuer. The system then
  stands as the composer with MSH-3 as its identifier, and the visit is stored.

Make the grant first and set `device_identifier_issuer` after it. With the setting alone, FerroEHR
takes the system for a health professional when the client has a grant with the origin `relay`.
When the client has only a grant with the origin `device`, it refuses the visit until the issuer
is that of the grant.

When the CDR refuses a visit all the same, for its content or since the grant is missing (`403`),
the message is answered `AE` with code `101` at
EVN-5 and PV1-7, followed by what the CDR said, and the failures queue lists it as
`clinician-not-named`. Send it again once the grant and the setting are there. A death the message tells still reaches the
patient index.

### A result that names no clinician

HL7 makes the interpreter of a report (OBR-32), the responsible observer (OBX-16) and the ordering
provider (ORC-12, OBR-16) of a
result optional. When the order of a result names none of them and the message names no operator
(EVN-5), the result is stored with the system that sent it (MSH-3) in the place of its composer.
No clinician is made up: the record says that nobody stated the author, and a read over FHIR
shows none. The performing organisation (OBX-23) is stored when the message names it.

The message is answered `AA`, with one warning (`W`) that names the OBR-16 of each such order, or
the OBX-16 of a result that stands in no order. Somebody named in a PRT segment is not read, so
such a message counts as one that names nobody.

Set `device_identifier_issuer` in the source also when your CDR asks for no professional. Without it
somebody who reads the CDR directly sees a name alone, such as `LAB`, and nothing that says it is a
system and no person.

- A correction, a repeat and a result in dispute find such a report by its order numbers, as they
  find any other.
- Nobody stands as the author of a value they did not report. When a later
  message changes or adds a result and names nobody, the new version of the report has the system in
  the place of its composer and shows no author. When it names only who ordered the test, that person
  fills the place of a stated author, FHIR shows no author either, and the sender gets a warning at
  OBR-16. The version before keeps its own composer, so the history of the composition says who
  reported the earlier value.
- That holds for the whole report, since a version has one composer: a result that did not change stands
  under the system from then on too. A message that only takes a result back, or only changes a
  status, leaves the composer as it is.
- An ordering provider in a later message does not take the place of the system. An interpreter
  (OBR-32) or a responsible observer (OBX-16) does when the message holds every result of the report,
  since it then states who is responsible.
- When a correction of a part of the results names another observer, the report keeps its author, and
  each result names its own observer, as the section below says.
- HL7 does not say whether a person wrote the text of a result. A conclusion of pathology or
  imaging sent as `ORU` without a name is stored under the system too, so let the sender fill OBR-32.

A vaccination (`VXU`) whose message names nobody (RXA-10, ORC-12 and EVN-5 are empty) is stored the
same way, and the warning is at its RXA-10.

#### Who reported one result

A version of a report has one composer, and each of its results can have another observer. So the
node of each result holds its first responsible observer (OBX-16), with the number, in
`feeder_audit/originating_system_audit/provider`. A read over FHIR gives that person as
`Observation.performer`. That the observer stands there is our own design.

A viewer that knows openEHR alone need not show the audit of a result. The reference model says what it
may take from an entry that names no provider: "Otherwise, Composition composer and other participants
are assumed" (openEHR RM EHR IM, `ENTRY.provider`). So the entry of the results names its `provider`
wherever the composer did not report all of them:

- When every result names the same observer, and that is somebody else than the composer, that observer is
  the provider.
- When the results name several observers, or one of them names nobody, the provider is the laboratory
  that performed the report (OBX-23), or else the system that sent it (MSH-3), by its name. After an
  update over FHIR it is the system that the results with an observer came from, when that is one
  system, or else the system of the update. Each observer stands in `other_participations` with the
  function `observer`. The audit of each result says whose it is.
- When an update over FHIR changes the last result that named an observer, and names nobody for it, the
  provider is the system of the update. The composer can be the observer of the value before, who did not
  see the new one.
- When every result is the composer's, or no result ever named an observer, the entry names no provider.

A provider that a mapping or another application wrote stays as it is. An entry that holds no result, such as
a diagnosis or a medicine, gets none. The composer does not change by this.

A template of your own that forbids `provider` or `other_participations` makes the CDR refuse such
a report: the message is answered `AE` with what the CDR says, stands in the failures queue, and nothing
of it is stored. So leave both open. Who is the provider of several observers is our own design.

- A corrected result has the observer of the correction. The other results keep theirs.
- A result that comes again without OBX-16 keeps the observer it has when it says the same: the value,
  the unit, the range, the flag and the comment. Another status alone changes nothing. One that says
  anything else, and has no OBX-16, names nobody.
- Two results can say the same, such as two isolates of one organism. Each keeps its own observer, in the
  order of the message. The bridge cannot see that a message has them in another order, and their
  observers then change places. When there are more or fewer of them than before and they had different observers,
  nobody can tell whose is whose, so those without an OBX-16 name nobody.
- A result that was stored before release 0.0.49 has no observer of its own, until it is sent again.
- When a client updates a report over FHIR, each result whose value it does not change keeps its
  observer when the resource names nobody for it. A changed result then has none, and the answer says so
  once.
- A performer that a client states for a result, with a `display` or an `identifier`, is its observer,
  also when the client sends back the one it read. When it does so beside a changed result, the answer
  asks to check who reported the result as it is now. The performer has to stand in a result that the
  report contains or that the bridge can read by its reference. The record has room for one: the first is stored,
  and the answer names each other one, and one that is only a `reference`. The sets `laboratory` and
  `annex-x` store no performer of a result, and say so.

Which settings a CDR that asks for a professional needs is the same as for
[a visit](#a-visit-that-names-no-clinician): `device_identifier_issuer` in the source, and in
FerroEHR a `commit_composition` grant with the origin `device` and that issuer, the grant first.
Without the grant or without the setting such a CDR refuses the result. The message is then
answered `AE` with code `101` at the same fields, followed by what the CDR said, and listed as
`clinician-not-named`. With the setting and a `relay` grant alone, FerroEHR stores the system as if
it were the health professional.

This holds for a result alone. A letter (`MDM`), and an order with an `OBX`, that name nobody are
answered `AE`: a person writes the one and asks for the other. That the system stands in is
FerroBRIDGE's own design.

### Which discharge disposition is a death

The discharge disposition (PV1-36) is of HL7 table 0112, which each site fills with codes of
its own, so the bridge asks the terminology server what a code means. HL7 publishes no map
for it. Load a `ConceptMap` of your own into the terminology server:

- its source is the table, `http://terminology.hl7.org/CodeSystem/v2-0112`,
- its target is `http://terminology.hl7.org/CodeSystem/discharge-disposition`,
- each code you use maps to one of the target with the equivalence `equivalent`: to `exp`
  when the patient died, and to another one, such as `home`, when not. Do not map a code
  to `oth` (Other): it does not say that the patient lives, so the code counts as unknown.

A discharge with a code that is no death then has the plain warning of a field without a
place. For a code that is a death the warning says that the patient died and that the
record does not show it. A code without a translation keeps the warning that a death may
be stated there, which names the map to load, and so does every code while the terminology
server does not answer.
## Allergies

An allergy of an HL7 v2 message (`AL1` or `IAM`) becomes a composition of its own, on the
patient summary template `ferrobridge_patient_summary.v1.1.0`, as
`EVALUATION.adverse_reaction_risk.v2`. A FHIR read or search gives it as an
`AllergyIntolerance`. The set `hl7v2-allergy` does this when no mapping is named, and
`annex-x` does it too.

The patient summary lists an allergy of an `AL1` as an entry, with the clinical status
active that HL7's own map gives it. FHIR R4 asks for a coded clinical status of every
entry, and no published map takes the codes of IAM-17. So an allergy of an `IAM` stands in
the text of the section instead, with its reactions and its Comment, which hold the
severity and the clinical status as sent.

| In the message | In the composition |
|---|---|
| The allergen (AL1-3, IAM-3) | Substance, with the code and the coding system as sent |
| The type (AL1-2, IAM-2) | Category, by HL7's own map on the terminology server |
| The reaction (AL1-5, IAM-5) | Manifestation, in the words of the message |
| The date (AL1-6, IAM-11, or the words of IAM-12) | Onset, as HL7's own map has it |
| The severity (AL1-4, IAM-4) and the clinical status (IAM-17) | The Comment, as sent. HL7's map leaves open whether a severity is that of the reaction or of the risk, and has none for the status, so neither is stored as a code. A code that comes without a text gets HL7's own display from the terminology server, or the number of its table (0128, 0438) |
| Who reported it and when (IAM-13 to IAM-15), and every other field | `feeder_audit/original_content`, with the whole segment as it was sent. No query finds it, and the `AA` names the fields |

**An allergy is stored once.** It is told from another by its sender, its number (IAM-7) or,
without one, its allergen. HL7 v2.5.1 makes `AL1` a list that repeats every allergy each
time, and `IAM` a change of one (§2.10.4, §3.4.7):

| What arrives | What happens |
|---|---|
| A new allergy, as `AL1` or with IAM-6 `A` or `X` | It is stored |
| The same one again | There is no new version. The later time counts, so an older message that arrives after it changes nothing |
| An `AL1` for an allergy that an `IAM` stated | Nothing, since an `AL1` has no field for a clinical status, a number or a reporter. Where it differs in the type, the severity, the reaction or the date, the sender is told |
| The same one with another reaction, severity or date, as `AL1` or with IAM-6 `A` or `U` | A new version of that one |
| IAM-6 `D` | That one is deleted. Its earlier versions stay in the CDR |
| IAM-6 `D` and another segment that states the same allergy, in one message | Nothing is stored or deleted, and the sender is told of both |
| IAM-6 `X` with other content than the one that stands | Nothing, and the sender is told |
| IAM-6 `U` or `D` for an allergy this sender never sent | Nothing is stored or deleted, and the sender is told |
| A list that leaves an allergy out, or that asks to delete all (`""`) | **The allergy stays in the record.** The sender is told, and the failures queue lists it for a person |
| One older than the last message about the same allergy | Nothing, and the sender is told |
| One that was changed or removed in the CDR since | The record stays as it is. The sender is told, and the failures queue lists it until the record says the same |
| A change or an IAM-6 `D` of one that stands in the other record of a merged patient, in a message that also brings something for the current one, such as the visit | That allergy stays as it is, and the rest is stored. The sender is told, and the failures queue lists it as `allergy-in-other-record`: correct it by hand. A message of allergies alone makes the change where the allergy stands |
| One that stands in a composition a person still has to decide about after an [undone merge](undone-merge.md) | Nothing is stored, changed or deleted, and the rest is stored. The sender is told, and the failures queue lists it as `allergy-awaits-decision` |
| A new one whose allergen, or number, an earlier message without an answer brought too, and nobody knows whether that message is stored | It is stored. The sender is told, and the failures queue lists it as `may-stand-twice` for a person to compare |
| The same, and the CDR holds that earlier message | It is not stored, since the record may hold it already, and the rest is stored. The message is answered `AE`, and the failures queue lists it as `allergy-awaits-earlier-message` until the record says what this message says: have that message sent again first, then this one |
| A change or an IAM-6 `D` that is refused, for example since somebody else wrote the allergy meanwhile | That allergy stays as it is and may be out of date, and the rest is stored. The message is answered `AE`, and the failures queue lists it as `allergy-not-changed`. When it comes back after the same message was sent again, correct the record by hand. After that, do not send the message again: take it off the error list of the sender, and close the entry |

These are not stored, and the sender is told which segment and why:

- A code that says that there is no allergy, or that nothing is known of one, such as SNOMED
  CT 716186003, also with a severity or a reaction beside it.
- An allergen in words, or in a code the terminology server does not know, that has neither a
  severity nor a reaction. It can be "NKDA", which some senders write as a code under the
  name of a published system, and the bridge holds no list of such words. A known code is one
  whose coding system the server registers under the name that was sent, and which the
  server finds in it (`$lookup`). Send such a code, or the severity or the reaction.
  **The price:** without RxNorm or SNOMED CT on the terminology server, a bare
  `7980^Penicillin^RXNORM` is not stored and goes to a person, also when it is right. With a
  severity or a reaction it is stored, whatever the server holds. A server that does not
  answer, refuses the bridge (401, 403, 407) or has no time for it (408, 429) says nothing of the
  code: the message is answered `AR`, and the sender sends it again. One that refuses the
  question does not say that it knows the code, so the allergy goes to a person and the rest is
  stored.
- An allergy the sender calls erroneous (IAM-17 `E`), also where another segment of the same
  message states it, and an `IAM` without a known action code.

An allergy never refuses the visit it came with: the rest of the message is stored and
answered `AA`, and the failures queue lists the allergy with its sender (MSH-3 and MSH-4),
its fields and its MSH-10, which together find the message at the sender. The sender has to state it again in
a new message, since the first one counts as received. An [allergy the CDR does not
take](#an-allergy-the-cdr-does-not-take) is another matter: its message is answered `AE`.
An entry for an allergy that waited for a decision or was not
changed when the record says what the sender says. The entry of another allergy that is not stored waits for a
person. A CDR that does not answer is another matter: the message is answered `AR` and sent again whole.

**Over FHIR it is different.** An `AllergyIntolerance` that is written to the
[FHIR facade](../integrate/fhir-facade.md#what-a-write-must-keep) is stored as sent, also in
words or in a code nobody knows, since that resource states an allergy by itself. An `AL1` is
also where senders write that there is none. A code that says "no known allergy" is refused in
both. This difference is FerroBRIDGE's own design.

"No known allergies" with a severity or a reaction beside it contradicts itself. In words, or in a
code the terminology server does not know, nothing tells it from an allergy such as
`PEN^Penicillin^L`. So every such allergy with a severity or a reaction is stored, since a missing one
does more harm. The sender is told each time one is stored, and the failures queue lists it as
`allergy-stored-in-words`. The queue has one entry for each sender and allergen as it was sent,
whatever the number of patients. Without a terminology server no code is known, so then each allergen
of each sender comes up once.

Open the entry in the console. It lists the patients who have these words now, each by composition and
EHR, and never the words. Read the words in the application that shows the record, where your right to
see them is checked and logged, and answer in the console for that one composition. There are two
answers, and an entry on words is closed by them and never by a dismissal:

| | It names an allergen | It says there is no allergy |
|---|---|---|
| What you do in the record | Nothing: the allergy stays, also when the same one stands there under a code | First delete that one composition by hand, and no other. While it stands, the answer is refused |
| The same patient, the same words again | Stored as before, no question and no warning | Not stored again, no question. With another severity or reaction it is not stored either, and the queue lists it as `allergy-changed-in-record` |
| The other patients on the list | Their allergies stay. The entry closes, and you can still answer for each | Still asked about. The entry closes with the last answer |
| The next patient with the same words of that sender | Stored, and the sender is warned. The entry stays closed | Stored, the sender is warned and the entry asks about that patient |
| The same words without a severity or a reaction, for any patient | Not stored, and the sender is told | Not stored, and the sender is told |

An answer is about one allergy of one patient. When a sender writes that there is no allergy, have it
leave the severity and the reaction out. A patient whose allergy the sender changed or deleted meanwhile
leaves the list, and an entry with nobody left closes by itself. One that stays open and lists nobody says
so, and you dismiss it once none of the compositions in its history still has the allergy. When a sender
uses the number (IAM-7) of such words for a real allergen later, that allergy is stored, or it is the one
the patient has already from that sender. One that a person deleted by hand does not come back: the queue
lists it as `allergy-changed-in-record`.

If you answered wrongly, open the closed entry and give the other answer for that composition:

- After a wrong "It names an allergen", delete the composition first. The entry then asks about the other
  patients again, also those who came while it was closed.
- After a wrong "It says there is no allergy", the console says that the allergy is no longer in the
  record. Enter it there by hand: no message brings it back.

Beside another allergy of the same patient such words can contradict it, so then the queue asks about
that allergy by itself, as `allergy-in-words-beside-another`, whatever became of the entry on the words.
It asks whichever of the two came first. **Each such allergy has an entry of its own**, which names its
composition, so a patient with three has three. Delete only what says that there is no allergy, and leave
the other allergies of the patient. What you answered is asked no second time for that patient, also when
another allergen in words comes. An entry also closes once the terminology server knows the allergen and
the sender states the allergy again, and it follows the allergy when a composition is moved to the record
of the right patient. The queue compares the allergies that HL7 v2 messages brought, and not one
that an application wrote to the record itself. Load the codes your senders use for allergens on the
terminology server: an allergen in a code it knows is never asked about.

A message without any `AL1` says nothing of the allergies sent before, so nothing is told
of them. Two senders that state one allergy give two
statements, each with its source. HL7 leaves it to the two parties whether a list replaces
the one before it. That a left-out allergy stays is FerroBRIDGE's own design, since a missing
allergy is the more dangerous mistake.

### An allergy the CDR does not take

When the CDR refuses the content of an allergy (400 or 422), or does not serve its template, the
allergy, or the change of one, is in no record until a person acts. So the message is answered `AE`,
although the rest of it is stored:

- **Stored:** the visit, and every other allergy of the message that the CDR takes.
- **The answer** is `AE`. The first `ERR` has the severity `E` and names the allergy by its place
  (`AL1^2^3`) and its set id (AL1-1), then why, and never what it says.
- **A change that is refused** leaves the earlier entry in the record, and that one is out of date: a
  doctor reads its old severity, reaction or status. The `ERR` and the queue say so.
- **The failures queue** lists it as `allergy-refused` or `allergy-without-template`, with the
  sender, the fields and the MSH-10. The bridge keeps no copy of the allergy. For a CDR that names what
  it refuses, the log has the path in the composition, never the value.
- **Ask the sender first** whether the allergy still holds: a list sent since may leave it out, and the
  old message would bring it back. When several messages about it were refused, send them all, the
  oldest first. Only a deletion (IAM-6 `D`) sent since keeps the old message from storing it, when
  both messages have a time (EVN-2 or MSH-7) and name the same number or allergen.
- **What to do then:** put the cause right, and have the sender's engine send **the same message**
  again, with its MSH-10 as it was. The bridge stores what is missing and nothing twice, and answers
  `AA`. While the cause stands, it is `AE` again. An allergy that is wrong itself has to come
  corrected, in a new message.
- **The entry closes** by itself once that allergy is stored, from this message or a later one. It closes
  only for the record of the same patient, also when that was merged since: the same allergy of somebody else who has the number now closes
  nothing. An entry that a release before 0.0.52 listed names no record, so no message closes it: dismiss it by hand once the allergy is
  in the record ([after the upgrade](upgrades.md#allergies-that-are-missing-in-a-record-0052)). A
  later list without the allergy does not close it, since nothing says that it was a mistake: ask
  the sender, and close the entry by hand.

**The record does not show that an allergy is missing.** A doctor who opens it sees the other
allergies, or none, and nothing says that one more arrived
([#3860](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3860)). Until the entry is closed, tell
the doctor.

A commit is taken or refused as a whole, so the bridge commits again without the allergy the CDR
names. FerroEHR names it by its place in the request (`versions[1]`). For a CDR that names none, the
bridge leaves out one allergy at a time, for a message of two to eight. It commits a message ten
times at most. When it names more than eight allergies one after the other, or names none and
several are at fault or the message has more than eight, every new or changed allergy
of the message is left out and named, also those it might have taken. The `ERR` of such an allergy says
that the CDR did not say of it whether it refuses it. The visit is stored.

No specification says which code a message gets of which one part cannot be stored: this is
FerroBRIDGE's own design.

### An allergy that names no clinician

An `AL1` and the `IAM` fields that FerroBRIDGE reads name nobody who recorded the allergy. When the
message names an operator (EVN-5), that person is the author. When it names none, the system that
sent it (MSH-3) stands in the place of the author, as it does for
[the visit](#a-visit-that-names-no-clinician) of the same message. No clinician is made up: the record
says that nobody stated the author, and a read over FHIR shows none. The attending doctor (PV1-7)
is not taken for the author.

The message is answered `AA`, with one warning (`W`) at EVN-5 when it stores a new allergy or changes
one. A list that only repeats the allergies the record holds gets none. When a later message changes an
allergy, the new version has the operator of that message, or its sending system, in the place of the
author. The version before keeps the author it has, since that person did not say what it says now.

A CDR that asks for a professional needs the same two settings as for a visit: the
`commit_composition` grant with the origin `device` in FerroEHR first, and then
`device_identifier_issuer` in the source with the issuer of that grant. When such a CDR refuses the
allergy for its content (400 or 422), the visit is stored, the message is answered `AE` and the queue
lists the allergy as `allergy-refused` ([what to do](#an-allergy-the-cdr-does-not-take)). When the grant is missing (403), the message is answered `AE` and listed as
`clinician-not-named`. That holds for a changed allergy too: the old one then still stands.

## Devices without TLS

Some lab analysers have no TLS stack, no certificate store and no client
certificate, so they cannot reach the TLS listener. HL7 MLLP Release 2 defines
no security layer of its own, and IHE ITI ATNA (ITI TF-2, ITI-19) adds TLS
for a node that supports it. For such a device the face runs a second
listener with no TLS, `[hl7v2.plain] bind`, and a device's route names the
networks it connects from. The exception is FerroBRIDGE's own design.

- A device's route names its `source_cidrs`, each a network in CIDR
  notation; a single analyser is a `/32` (or a `/128` for IPv6).
- A message on the plain listener is taken only when its route holds a
  network the peer address lies in. Otherwise it is answered `AR`, and the
  connection closes. A route bound only to a certificate subject is refused
  on the plain listener the same way, and a device's route without a
  certificate subject is refused on the TLS listener.
- The device identifier in OBX-18 is written under the source's
  `device_identifier_issuer`, as for a device on TLS.
- The plain listener runs under the same `idle_timeout`, `frame_timeout`,
  `frame_limit` and drain as the TLS listener, and shares its
  `max_connections`.
- A lab whose senders are all plain devices sets no `[hl7v2.tls]` and gets
  no TLS listener; `listen` then binds nothing.

### The residual risk

Plain MLLP gives no confidentiality and no integrity on the wire: anyone on
the path reads the results and can change them. The sender's identity is its
network address alone, which any host on that network can claim. Put the
analyser and the bridge's plain address on an isolated VLAN that carries
nothing else, and let only the analyser reach the plain port. The bridge logs
a warning at boot when the plain listener runs, so the route is never silent.

### The alternative: a TLS sidecar

A TLS-terminating proxy next to each device keeps the TLS listener the only
way in. The device speaks plain MLLP to the proxy on its own host or cable,
and the proxy connects to the TLS listener with a client certificate of its
own, named as the route's `certificate_subject`. The certificate
carries that whole name, since a wildcard names nobody. It needs a host per
analyser, a certificate per proxy and someone to run both. Choose it when you
can run it, and the plain listener when you cannot.

## What happens to one message

A connection accepted while `max_connections` are open is closed before any
byte is read from it. A failed accept, such as the process reaching its
file-descriptor limit, is logged, and the listener pauses for one second and
accepts again; it never stops the bridge.

1. The listener reads one MLLP Release 1 frame. A frame that is malformed,
   larger than `frame_limit`, or not complete within `frame_timeout`
   is answered `AR` when a header can be read from it, and the connection
   closes.
2. The message is routed by MSH-3 and MSH-4 to its source, decoded in the
   character set its MSH-18 names (the source's `default_charset` when
   empty), split by position and grouped by its message structure. A message
   no enabled route takes, or whose route disagrees with its connection, is
   answered `AR` here and is never mapped.
3. The guide's message, segment and data type maps, with FerroBRIDGE's
   corrections over them, write an R4 message Bundle, and each table value is
   translated by `ConceptMap/$translate` on the terminology server. A PID-3
   assigning authority with an ISO or UUID universal id has the system of that id
   (`urn:oid:` or `urn:uuid:`), also when a name stands beside it (`HD`, HL7 v2.5
   §2.A.33). When the server holds the name for another system, the universal id
   still counts and the answer warns. The one exception is a name of the source's own
   domains beside an id nobody registered, which is answered `AR`
   ([a registered name without its OID](#a-registered-name-without-its-oid)). When one `NamingSystem` holds the name and
   the id, its `uri` is the system. An authority with a name alone takes its identifier
   system from the terminology server's identifier registry,
   `NamingSystem?kind=identifier&value=<authority>`. The answer (one system,
   none, or more than one) is held for `authority_max_age`, 10 minutes by
   default, so a steady feed searches once per authority in that period, and
   a registration changed on the server is in force within it. A refused or
   unreachable search is never held. Every row the run cannot carry is a
   counted outcome, and every correction the run used is counted once as
   `supplemented`. A result is held apart from the rest: when a valued OBX-5
   reaches no value in the Bundle, the whole message is refused and the
   failures queue lists it as `value-lost`, or as `result-status-missing` when
   it has no status, so no `AA` hides a lost result.
4. Every entry whose resource type the source lists under `profiles` and that claims
   no profile gets that profile in `meta.profile`. For a source that lists none, the
   profiles are those of the shipped HL7 v2 sets this bridge runs. Then every entry with a
   `subject` or `patient` reference and none set references the message's one
   `Patient`. The guide leaves the relationships between the resources of one
   message to the implementer, and the facade selects a program by
   `meta.profile`, so these two steps are what let a message reach a mapping.
5. Every reference of the message is read from the message itself. One that names an entry
   which is not there refuses the message.
6. Before anything is stored, each result (an `Observation`), each vaccination (an
   `Immunization`) and each document (a `DocumentReference`) is held against what the
   compositions hold. When one left nothing in them, or a value of it is missing that
   the mapping stores, the whole message is answered `AE`, and the `ERR` names it by its
   number in the message. The values are those of a result, the vaccine, time, dose and
   lot of a vaccination, and the content of each part of a document. This holds whatever
   the cause, and no setting turns it off. A value that no line of the mapping names is
   left out by its author's choice, and FerroBRIDGE does not refuse for it. For a file
   among the results the `AA` [says so](#what-the-record-does-not-hold).
7. The Bundle's entries go through the ingest service as one transaction. The
   programs are selected as the facade selects them, and the subject is read
   from the `Patient` entry's first identifier. Each composition's
   `FEEDER_AUDIT` names where it came from: the sending application (MSH-3)
   as `originating_system_audit.system_id` and the bridge as
   `feeder_system_audit.system_id`; the placer and filler numbers (ORC-2,
   ORC-3, OBR-2, OBR-3, typed `PLAC` and `FILL` from HL7 table 0203 and
   issued by their namespace) as `originating_system_item_ids`; and MSH-10,
   typed by the message type (`ORU^R01`), as the first
   `feeder_system_item_ids` entry. A message without order numbers records
   none.
   The health care facility (`EVENT_CONTEXT.health_care_facility`) is read
   from the first field that names one: the assigned location's facility
   (PV1-3.4), the servicing facility (PV1-39), the ordering facility
   (ORC-21) of its own order, and the sending facility (MSH-4) last. MSH-4 only fills in a place: a later message that
   names no other keeps the place the record states. A composition with no
   `EVENT_CONTEXT` names it as `originating_system_audit.location` instead.
   A facility none of the source's routes names is answered `AE`
   with an `ERR` at its field naming it, and nothing is committed. One ordering facility
   (ORC-21) that no route names refuses the whole message, the other orders in it too, so
   add a route for each facility your sender orders for.
   Each facility identifier names its issuer: a namespace id (HD.1)
   `facility_identifier_issuer`, a universal id (HD.2) its type (HD.3), and
   an organisation identifier (XON.10) its assigning authority (XON.6), or
   `facility_identifier_issuer` when it names none.
   The performing organisation (OBX-23) is `originating_system_audit.provider`,
   never the facility or the composer. A report has the first one its own results name.
   For each other one those results name, the `AA` carries one `ERR` of severity `W` with
   every place that names it, without the name, and the record does not hold it. Let the
   laboratory send the results of each in an order (OBR) of its own.
   The composer is the person the message names, from the first of TXA-9,
   RXA-10, OBR-32, OBX-16, TXA-5, ORC-12, OBR-16 and EVN-5 (`XCN`: the given and family name, XCN.1 as
   the identifier in the namespace XCN.9: its namespace id, or its universal id such as
   `urn:oid:2.999.8` when it names none), never the committer. With an
   assigning authority (XCN.9) the composer also carries XCN.1 as an
   identifier issued by it, typed by XCN.13 or `XCN`, so a CDR that checks
   for the professional finds one. An answer over FHIR names them as the
   author only when the message says that they are responsible for its content:
   who wrote a document (TXA-9), who gave a vaccination (RXA-10), the
   principal interpreter of a report (OBR-32) or else the responsible observer of a result
   (OBX-16), or in an order (`ORM`, `OML`, `RDE`
   and the other orders of chapter 4) the ordering provider (ORC-12, OBR-16).
   OBR-32 names a person in the subcomponents of its first component
   (`INT-1&Interpreter&Ines&&&&&&NORTHLAB`), and it is read in a report alone: HL7 calls who stands
   there responsible for the report content (v2.5.1 §7.4.1.32), and an observer responsible for one
   observation (§7.4.2.16). When the interpreter is not the author, as for a device, the answer names OBR-32
   as a field the record does not hold.
   A letter (`MDM`) reads TXA-5 before OBX-16, and neither states its author: who observed
   a part of a letter did not write it.
   The ordering provider of a result, a letter or a vaccination asked for it,
   who performed what a document describes (TXA-5) did not write it,
   and the operator (EVN-5) keyed in the event, so each only fills in
   the composer, and the `feeder_audit` says so. Which field states an author is
   FerroBRIDGE's own design.
   **Each order names its own doctor.** A message can hold several orders or reports,
   and each is a group of its own ORC, OBR and OBX segments. So is each vaccination, with
   its ORC and RXA. A composition takes its
   composer from the group its resource came from, and never the name of another
   group. When its group names nobody, the composer is the operator (EVN-5), or else
   the sending system (MSH-3) for a visit or a result and FerroBRIDGE itself for the rest, and nobody is its author.
   The ordering facility (ORC-21), the performing organisation (OBX-23) and the device
   (OBX-18) come from the same group, so a report never stands under the laboratory of
   another one. A group that names no performing organisation has none.
   An ORC belongs to the first OBR after it, so each further OBR names its own ordering
   provider in OBR-16. It has no ordering
   facility (ORC-21) either, so without one in the PV1 its facility is the sending one (MSH-4),
   never that of the order before it. In a report by specimen (`OUL^R22` to `OUL^R24`) the ORC stands
   after its OBR and belongs to that one. A letter (`MDM`) names its own author in the TXA.
   When TXA-9 repeats, the first person is the author, and the `AA` has a warning at each
   further one, without the name.
   Without one, a letter or a visit takes the names of the one order in its message, and with
   several orders of none. None of those is the author of the letter.
   A report has one author: its interpreter (OBR-32), or else the first responsible observer
   (OBX-16) among its results. The first observer of each result stands
   [with that result](#who-reported-one-result). For each further person a repetition of the field names, the `AA`
   carries one `ERR` of severity `W`, whose ERR-2 repeats for every place that names them
   (HL7 v2.5.1 §2.15.5.2), and the record does not hold that name. Results of
   another time become a report of their own, with the observer of those results.
   A letter or an order with an `OBX` that names nobody in these fields in any group is answered
   `AE`. [A result that names no clinician](#a-result-that-names-no-clinician) is stored.
   An `OBX` beside an RXA says something about a vaccination and is no result, so
   its observer (OBX-16) is not the composer of the vaccination. Who gave a vaccination
   that is told from history (RXA-9) fills in the composer and is not its author.
   A device sender's result is an act of the device: the composer is the
   equipment instance (OBX-18) its own results name, or MSH-3 when none, in the sender's
   `device_identifier_issuer`, and the device is the originating system. The
   device's identifier is a composer identifier issued by
   `device_identifier_issuer`. No answer names the device as an author
   ([An author nobody stated](../integrate/fhir-facade.md#an-author-nobody-stated)).
8. The acknowledgment is sent once the ingest settled, so `AA` means the CDR
   holds the message's compositions.

## Corrections to the guide

The guide invites an implementation to add a mapping it needs locally
(`mapping_guidelines.md`, General Format/Approach). FerroBRIDGE does that with
ConceptMaps in the guide's own shape that override a map of the guide or add
one it lacks. No specification governs how they load or how they are marked;
that is FerroBRIDGE's own design, and it works as follows.

- The guide's maps split by what they are. A message, segment or data type map
  says which field goes where, so it is mapping logic: the bridge is built
  with every one of them, generated from the pinned `hl7.fhir.uv.v2mappings`
  1.0.0 package, and reads none from a directory or a server. A table map says
  which code stands for which, so it is terminology: the bridge translates
  every table value by `ConceptMap/$translate` on the terminology server, and
  carries no copy of a table.
- FerroBRIDGE's structure corrections are generated into the bridge beside
  the guide's maps. The terminology server holds its
  value corrections, which FerroTERM carries in its image.
- A structure correction with the id or the canonical url of a guide map
  replaces that map whole. A value correction never takes a guide map's id,
  since the terminology server holds one resource per id: a corrected table
  map is added under an id of its own, and the structure correction that uses
  it names that id. Any other correction is added.
- Each correction names FerroBRIDGE in its `title`. Its `description` names
  the guide map it overrides, or the structure it adds, the rows it changes
  and why, and the tracker issue that records the defect. A structure override
  keeps the guide map's id and url, since the guide's rows name it. Every
  added map takes a url under
  `https://ferrobridge.eu/fhir/v2mappings/`, so the terminology server holds
  the guide's table map and FerroBRIDGE's side by side, and the bridge asks
  for FerroBRIDGE's by its url.
- The run counts each correction it uses once per message, as `supplemented`
  naming the map, so an outcome list shows which values a correction wrote.

### A code without a translation

The terminology server translates the codes of a message, and the bridge holds no list
of its own. When the server has no translation for a code, the bridge keeps what the
sender wrote:

| Where the code goes | What is kept |
|---|---|
| A coded element, such as a route, a body site or an abnormal flag | The code and its text as sent, and its system by the URI the terminology server registers for the name the sender gives. A name it does not register stays as sent. A code whose system the message does not name is kept as text alone, since a code means nothing without one |
| An element with codes of FHIR's own, such as a patient's sex or a priority | The sender's code beside the element, in HL7's extension [`alternate-codes`](http://hl7.org/fhir/StructureDefinition/alternate-codes) |
| The status of a report or a vaccination, and the yes or no of PID-24 and PID-30 | Nothing: the message is answered `AE` at that field, since the content means something else without it. A result (OBX) without its status is answered `AE` at its value |
| The status of an order (ORC-1, ORC-5) or an appointment (SCH-25), where a mapping of your own stores orders or appointments | Nothing, since FHIR has neither without a status. In an order message or an appointment message it is answered `AE` with `103` at that field, and nothing is stored. Beside something else, such as the result of the order, the rest is stored, the `AA` has a warning at the field, and the failures queue lists it as `status-not-translated`. The guide names no map for ORC-5, so an order whose status stands there alone follows the same rule |
| The class of a visit (PV1-2) | The code as sent. The visit is always stored |

The run counts each as `untranslated`. A server that does not answer is another matter:
the message is answered `AR`, and the sender sends it again. No specification governs a
code without a translation: this is FerroBRIDGE's own design.

### Loading the value maps

The terminology server needs HL7's version 2 tables, the guide's table maps and
the corrections of both. FerroTERM 0.8.5 and later carries them in its image, so
one line of FerroTERM's own configuration loads everything the face reads
through:

```toml
# FerroTERM's configuration, not the bridge's.
[terminology]
code_systems = ["/usr/share/ferroterm/hl7v2"]
```

In a container that is the variable
`FERROTERM__TERMINOLOGY__CODE_SYSTEMS=/usr/share/ferroterm/hl7v2`. Then point the
bridge's `[terminology]` section at the server's R4 base.

Four maps of the guide give SNOMED CT codes (tables 0165, 0276, 0443 and 0488).
FerroTERM leaves them out, since it distributes no SNOMED CT content. If you may
use SNOMED CT, take those files from the guide's package and load them as well.
Without them a value of these tables is left out of the Bundle and counted as
`untranslated`.

With another terminology server, load the `package` directories of HL7
Terminology 7.5.0 (`hl7.terminology`) and `hl7.fhir.uv.v2mappings` 1.0.0 from the
FHIR package registry, and the files of `share/hl7v2/corrections/` in FerroTERM's
repository. The corrections are:

| Resource | What it corrects, and why |
|---|---|
| `table-hl70202-equipment-to-contact-point-system` | The guide's `table-hl70202-to-contact-point-system`: its system group with CP as `phone`. The guide's second group maps CP to the contact-point-use code `mobile`, which the required binding of `ContactPoint.system` does not hold; the XTN override names this map in place of the guide's (#1762) |
| `table-hl70085-result-to-observation-status` | The guide's `table-hl70085-to-observation-status`, which gives eight result statuses no FHIR status. FerroTERM adds five: `R` and `S` as `preliminary`, `I` as `registered`, `V` as `final` and `B` as `amended`. The five are FerroTERM's reading and not HL7's. With a server that does not hold this map, the face reads the other statuses, `F` among them, through the guide's (#3074) |
| `table-hl70202-to-contact-point-use` | CP to `mobile`, the use the guide's second group meant, which the XTN override writes into `ContactPoint.use` (#1762) |
| `NamingSystem` of LOINC, UCUM and SNOMED CT | HL7's own entries with the short name of table 0396 (`LN`, `UCUM`, `SCT`) added (#3083) |

#### Writing HL7 v2 from FHIR

A system that writes an HL7 v2 segment from a FHIR resource, as FerroPIX writes a
PID, translates the other way. Five maps under `terminology/hl7v2-values/` serve
that, for administrative gender, name use, address use, address type and contact
point system, where the guide's maps read in reverse give several codes (#1716).
The face does not need them. Pack them for the server that does:

```sh
scripts/terminology/pack-values.sh hl7v2-values /tmp/hl7v2-values
# /tmp/hl7v2-values/package/ and /tmp/hl7v2-values/eu.ferrobridge.hl7v2.values-0.3.0.tgz
```

Name `package/` in the server's `terminology.code_systems` beside the path above.
The packed manifest is `fhir-package.json` in the source tree, since a file named
`package.json` is read as an npm manifest.

The structure corrections built into the bridge:

| Map | Kind | What it changes, and why |
|---|---|---|
| `datatype-cwe-to-codeableconcept` | override | Runs the CWE.1 row into `coding[1].code` with no condition. The guide gates it on a Narrative-Condition no machine evaluates, so no Coding it writes carries a code (#332) |
| `datatype-ce-to-codeableconcept` | override | The same row for CE, the type HL7 v2.3 and earlier give most coded fields (#332) |
| `datatype-cf-to-codeableconcept` | override | Names the sources CF.1 to CF.13, where the guide names them CWE.1 to CWE.13 so no CF row runs, and runs CF.1 with no condition (#332) |
| `datatype-cwe-to-quantity` | override | Names the targets `code`, `unit` and `system`, where the guide writes `Quantity.code` and so on, which the element table cannot find under the Quantity the row fills; OBX-6 units are kept (#332) |
| `datatype-hd-name-to-messageheader-source` | override | Drops the row that writes HD.2, a universal ID, into `MessageHeader.source.software`, which R4 defines as the software's name (#324) |
| `datatype-hd-name-to-messageheader-destination` | override | Writes HD.1 into `destination.name`, as the endpoint map does, where the guide writes HD.2 and the two maps disagree (#332) |
| `datatype-xpn-to-humanname` | override | Writes `use` `old` for a name of the type `NOUSE` (XPN.7, table 0200), "No Longer To Be Used", for which the guide's table has no target, so the name read as a current one. `A`, `B`, `C`, `F`, `I`, `K`, `NB`, `P`, `REL`, `S`, `T` and `U` have no target either: such a name has no `use`, and the code stands beside it in the extension `alternate-codes` (#3297) |
| `datatype-xtn-to-contactpoint` | override | Writes XTN.3 into `use` through `table-hl70202-to-contact-point-use` when XTN.2 is empty, so a cell phone is a phone in mobile use, and writes a `system` with no XTN.3 and no XTN.4 as the R4 data-absent-reason extension in the two-row form the MSH-24 rows use, so the ContactPoint keeps `cpt-2` (#1762, #1763) |
| `datatype-pl-to-location` | override | Links the six Locations of a PL (bed, room, point of care, floor, building, facility) into one `partOf` chain in the order the guide's PL.10 rows give the finest level, where the guide's `partOf` rows disagree with it and the building's names itself; writes the point of care's `mode` and `physicalType` (`wa`, the code the guide repository's MDM^T02 sample gives PL.1) at elements Location has; names the point of care and the building in the PL.10 rows as their second set does; and writes PL.9 into the finest valued level (#342, #332) |
| `segment-msh-to-messageheader` | override | With both MSH-3 and MSH-24 valued, MSH-3 names the source and MSH-24 gives its endpoint; with one of them empty, the other runs as the guide writes it (#311) |
| `segment-orc-to-diagnosticreport` | override | Writes ORC-2 into `basedOn.identifier` (R4 `Reference.identifier`), where the guide writes `basedOn(ServiceRequest)` with no map to fill it (#336) |
| `segment-obr-to-diagnosticreport` | override | Runs the rows of OBR-2 and OBR-3 when the ORC of the same order does not value the number (HL7 v2.5.1 §4.5.3.3). The guide gates them on a narrative condition, which no machine evaluates, so a report without an ORC had no order number (#3052) |
| `segment-obx-to-observation`, `segment-obx-component-to-observation` | override | Run the row of an OBX-5 of type `ST`, `FT` or `TX` into `valueString`. The guide puts a remark on markup beside its condition as a narrative condition, which no machine evaluates, so a result sent as text had no value (#3050). Write OBX-19 into `effectiveDateTime` when neither OBX-14 nor OBR-7 is valued, so that a result of an analyser has a time (#3054). Write the url of the extension that holds OBX-19, which the guide gives as a remark, so that the time of the analysis is stored (#3073) |
| `segment-rxa-to-immunization` | override | Writes `not-done` whenever RXA-18 holds a refusal reason, where the guide writes `completed` when RXA-20 is empty; marks a dose administered in part with `isSubpotent`, where the guide makes it a whole dose; and maps RXA-9, for which the guide has no row ([vaccinations](#vaccinations), #3088) |
| `segment-sch-to-appointment` | override | Writes SCH-26 and SCH-27 into `basedOn[1].identifier` and `basedOn[2].identifier` for the same reason (#336) |
| `segment-pid-to-appointment` | override | Writes PID-2, PID-3 and PID-4 into the identifier of the Appointment's patient references, so the message keeps one Patient where the guide's `(Patient)` rows would create one per row (#336) |
| `message-adt-a05-to-bundle`, `message-adt-a09-to-bundle` | override | Names the PD1 row `ADT_A05.PD1` and `ADT_A09.PD1`, where the guide names it `ADT_A01.PD1`, which leaves ADT_A05 and ADT_A09 with no message map (#332) |
| `message-adt-a03-to-bundle` | added | ADT_A03 (A03 discharge), from the rows of the guide's ADT_A01 map at the same paths (#256) |
| `message-adt-a12-to-bundle` | added | ADT_A12 (A12 cancel transfer from v2.5 on, where v2.4 sends ADT_A09), from the rows of the ADT_A09 map, whose segments and paths it shares (#3643) |
| `message-bar-p01-to-bundle` | added | BAR_P01 (P01 add patient accounts), from the ADT_A01 rows for the segments the two share, the visit segments under `VISIT`; GT1, UB1, UB2, ACC and DRG have no segment map in the guide and are counted unmapped (#256) |
| `message-orl-o22-to-bundle` | added | ORL_O22 (the laboratory order response), from the guide's OML_O21 rows under `RESPONSE`, with the MSA row into `MessageHeader.response` (#256) |
| `message-oul-r22-to-bundle` | added | OUL_R22 (the specimen-oriented observation), from the guide's ORU_R01 rows at the OUL_R22 paths; the OBR row into a Specimen is left out, since SPM carries the specimen (#256) |

A code system arrives as a short name (CWE.3, `LN` for LOINC) or an OID, and
FHIR names it by a URI. The guide says that "the vocabulary table will give the
actual uri" and ships none. The face asks the terminology server, as
`NamingSystem?kind=codesystem&value=LN`, and holds the answer like that of an
assigning authority. HL7 Terminology registers the URI and the OID of a system,
and the short name for ICD-10 alone, so FerroTERM carries
HL7's entries of LOINC (`LN`), UCUM (`UCUM`) and SNOMED CT (`SCT`) with it added
(#3083). A
name the server does not know, such as a laboratory's own `99LAB`, is written as
the sender sent it and counted as `code-system-unresolved`. To give your
laboratory's system a URI, load a `NamingSystem` with its short name.

The operator console's HL7 v2 page lists every map the face runs on its
ConceptMaps tab, the guide's and the corrections alike, from
[`GET /operator/hl7v2/concept-maps`](operator-api.md#get-operatorhl7v2concept-maps).

What the corrections leave to the guide, and what stays open:

- The charges of a DFT_P03 message are not read. Its defining segment, FT1, has no
  segment map in the guide, so the map FerroBRIDGE adds counts it unmapped.
- The `PL` to `Location` map's PL.11 rows write `[1-6].identifier[n].assigner`,
  one value spread over six Locations, which the interpreter refuses as it
  refuses every spreading label, so a location's assigning authority is
  counted and not written.

## Sibling resources of one value

The `PL` to `Location` map writes one Location per level of a patient
location through rows prefixed `[1].` to `[6].`, and links them with
`partOf.reference(Location[k])` rows. The guide's notation says the prefix
applies where the data type is used (`mapping_guidelines.md`, \[n\] Notation),
which for a map into a resource is the resource, and leaves the rest to the
implementer. FerroBRIDGE's own design, for any data type map whose rows
reference a labelled instance of the resource type they fill:

- A `[k].` row writes into the `k`-th sibling of the resource the `(Type)` row
  created, and the sibling exists once a value reaches it. `[1].` is that
  resource itself. A sibling no value reaches never enters the Bundle.
- A `(Location[k])` reference between siblings points at sibling `k` when it
  holds a value. When it holds none, the reference climbs to the sibling that
  `k`'s own row names, and so on up the chain, so a PL without a floor has its
  point of care in its building, or in its facility. A reference that climbs
  past the last valued level, loops, or names its own sibling is counted as
  `sibling-unresolved` and not written.
- Every reference to the family (`Encounter.location.location`, and any other
  reference to the Location the row created) takes the finest valued level:
  the sibling no other valued sibling is part of. For a PL that is the bed,
  else the room, else the point of care. It is counted once as
  `finest-sibling` naming the level. When the chain leaves more than one such
  sibling, the references stay at the Location the guide's `(Type)` row
  names, or are dropped when that Location holds no value, counted as
  `sibling-ambiguous`.

## The acknowledgment

The codes are those of HL7 table 0008 in original mode (HL7 v2.5.1 chapter 2
§2.9.2.2). MSA-2 echoes MSH-10, and each `ERR` carries its places in ERR-2, which
repeats when one thing is said of several, its table 0357 code in ERR-3 and the text in
ERR-8.

| Outcome | Code | `ERR` |
|---|---|---|
| The ingest committed the message | `AA` | none |
| The same message was committed before ([a repeated message](#a-repeated-message)) | `AA` | none, and nothing is committed again |
| One result needs a person, and the message has others ([a message stored in part](#a-message-stored-in-part)) | `AA` | `207` as a warning (`W`) at that OBX, first of all: "only a part of this message is stored, and this result is not in it", with the reason. The failures queue lists the result. Each row below that says "nothing is committed" for one result (OBX) holds when the message has no other |
| The sender used the MSH-10 of a committed message for another one | `AE` | `205` at MSH^1^10, and nothing is committed |
| A result that takes an earlier one back (OBX-11 `D` or `W`) and cannot be carried out ([Corrected and withdrawn results](#corrected-and-withdrawn-results)) | `AE` | `207` at that OBX-11, or `101` when the order has no number, and nothing is committed |
| An allergy the CDR refuses for its content (`400`, `422`) or has no template for, or one that is not changed or waits for an earlier message ([what to do](#an-allergy-the-cdr-does-not-take)) | `AE` | `207` at that AL1-3 or IAM-3, first of all. **The rest of the message is stored** |
| The same message again, with an allergy that was not stored the first time and is now | `AA` | none, and nothing else is stored again |
| The same message again, with an allergy that is missing, after its patient number went to another record | `AE` | `204` at PID-3, and nothing is committed. The queue lists the message as `number-names-another-record`, and the entry of the missing allergy stays open, also when the other record holds the same allergy |
| The same message again, of which another part was not stored the first time and could be now | `AE` | `205` at MSH^1^10, and nothing more is committed. What is missing has to come in a new message |
| A correction that cannot be made, or a final result sent again with another value and without `C` | `AE` | `207` at OBX-11, or `101` at OBR-3 when the order has no number, and nothing is committed |
| A document or a vaccination that [came before](#a-document-or-a-vaccination-that-comes-again) in another message, unchanged | `AA` | none, and it is not stored again |
| The number of a document (TXA-12) again, with other content and [no status that makes it a new version](#a-letter-that-is-signed-later) | `AE` | `205` at TXA-12, and nothing is committed |
| A letter that its sender [cancels or withholds](#a-letter-that-is-cancelled-or-withheld) (TXA-19) and that cannot be, or one that comes back under the number of a cancelled or obsolete one | `AE` | `204` at TXA-12 for a number the record does not hold, `207` there for the others, and nothing is committed |
| A list with a [corrected vaccination](#a-vaccination-that-was-corrected) beside others | `AA` | `207` as a warning (`W`) at its ORC-3 or RXA-5. The others are stored |
| A new version of a letter that leaves out the time the one that stands states | `AE` | `101` at TXA-4, and nothing is committed |
| Nothing but vaccinations that differ from one that [awaits its move](undone-merge.md#a-list-of-vaccinations) to this patient | `AR` | `207` at ORC-3, or at RXA-5 without a number, listed as `vaccination-awaits-move`. Beside others it is a warning (`W`) and the answer `AA` |
| Nothing but corrected vaccinations | `AE` | `205` at ORC-3, or `207` at RXA-5 without a number, and nothing is committed |
| A document that names a parent (TXA-13), has no number or has the number of another patient's, names several writers (TXA-9), or a vaccination that may correct one that stands or cannot be told from it | `AA` | `207` as a warning (`W`) at the field, and it is stored |
| A document message (MDM) of another event than T02, a new document with its content ([documents](../evaluate/hl7v2-document-mapping.md#which-messages-it-takes)) | `AR` | `201` at MSH^1^9, and nothing is committed |
| [Results of two organisms](#results-that-belong-together) that do not say which is of which | `AA` | `207` as a warning (`W`) at the OBR, and they are stored with that beside each. An antibiogram that names its parent result has the warning at OBR-26 |
| An order that is no antibiogram and names one result of several as its parent (OBR-26) | `AE` | `207` at that OBR-26, and nothing is committed |
| A result whose value the maps carry nowhere: a type or a form they do not map, or a status (OBX-11) that states no result, such as `N` | `AE` | `207` at each OBX-5, and nothing is committed |
| A result with a value and no status (OBX-11 empty) | `AE` | `101` at that OBX-11, and nothing is committed |
| A result that is still to come (OBX-11 `I`) and holds a number, a code or a text with a digit in it | `AE` | `207` at that OBX-11, and nothing is committed |
| A test that gives no result (OBX-11 `X`) and has a number in OBX-5, whatever its type (OBX-2) says: digits with or without `<` or `>`, and behind them a unit and a flag at most, such as "5.4", "<5" or "5.4 mmol/L HH". A time or a file is answered the same | `AE` | `207` at that OBX-11, and nothing is committed, whatever the record holds of the test. Words beside a line of the same result that has a value are answered the same. The failures queue lists it as `result-absent-with-value` |
| A test that gives no result (OBX-11 `X`) and has words in OBX-5, such as "HAEMOLYSED" or "3+ haemolysis", also with `NM` in OBX-2 | `AA` | `207` as a warning (`W`) at that OBX-5. The test is stored as Cancelled without a value, and the words as its comment. Of a code (`CE`, `CWE`) the name is stored and not the code |
| A result without a value (OBX-11 `X`, or `""` in OBX-5) that has a reference range (OBX-7) or a flag (OBX-8) | `AA` | `207` as a warning (`W`) at these fields: they judge nothing and are not stored |
| A result that is still to come (OBX-11 `I`) and holds a text without a digit, such as "pending" | `AA` | `207` as a warning (`W`) at that OBX-5. The test is stored as Registered, without a value. The failures queue lists the text of each such result as `pending-text-not-stored`, since a text such as "positive" can be the result all the same. The entry closes when a later message brings a value for that result, or OBX-11 `X`, under the same filler order number (OBR-3). Another pending message of it, without a text or with another one, leaves the entry open |
| A report message (ORU, OUL) with an order without its status (OBR-25), when a mapping stores its reports | `AE` | `101` at each such OBR-25, and nothing is committed |
| A result that is not final (OBX-11 `P`, `R`, `S`, `I`), and a mapping of your own that stores no status | `AE` | `207`, and nothing is committed: the value would read as final. Map `Observation.status` |
| A report that calls itself final (OBR-25 `F`) with a result that is not | `AA` | `207` as a warning (`W`) at OBR-25 and each such OBX-11. The report is stored as partial |
| A result that is not final (`P`, `R`, `S`, `I`) and meets a final one of the record | `AA` | `207` as a warning (`W`) at that OBX-11: the final result still stands. With another value it is `AE`. It is `AE` with `result-still-final` as well, and nothing of the message is stored, when the message also has a new result and the report has to be replaced as a whole: when the message states a time, specimen or conclusion the stored report lacks, and with a mapping of your own that gives results no place of their own |
| MSH-11 names another processing id than `P` | `AR` | `202` at MSH^1^11 |
| MSH-11 empty | `AR` | `101` at MSH^1^11 |
| A specimen has a role other than `P`, or a place of `control_marks` says it is a control | `AE` | `207` at the field that says so |
| The identity source knows no patient by the number | `AE` | `204` at PID-3 |
| The identity source has [another person](#a-number-of-another-person) under the number | `AE` | at PID-3, and nothing is committed |
| The patient was merged, has no record under the current number yet, and `ehr_policy` is `existing` | `AR` | `207`, and nothing is committed |
| The message changes a visit or a report whose patient number is another patient's now | `AE` | `207`, listed as `number-of-another-patient-now`, and nothing is committed |
| The message changes a visit or a report that stands in the record of another patient [since a merge was undone](undone-merge.md) | `AR` | `207`, listed as `awaits-a-decision`, and nothing is committed |
| The registration of the patient is on its way and did not arrive within `registration_wait` | `AR` | `204` at PID-3 |
| The registration of the patient failed and is parked in the inbound intake | `AE` | `204` at PID-3 |
| A vaccination sent before is changed or deleted (RXA-21 `U` or `D`) | `AE` | `207` at the RXA-21 that says so |
| No header can be read at all | none | the connection closes unanswered |
| Delimiters that do not declare themselves, a byte outside the declared character set | `AR` | `207` |
| A line feed after the carriage return of a segment, from a source without [`line_feed_after_segment`](#a-line-feed-after-each-segment) | `AR` | `207` |
| MSH-12 is empty or names a version of HL7 the face has no tables of, such as 2.1 or 2.2, where a field can mean something else. The face reads 2.3, 2.3.1, 2.4, 2.5, 2.5.1, 2.6, 2.7, 2.7.1, 2.8, 2.8.1, 2.8.2, 2.9, 2.9.1 and later ones, the later ones with the tables of 2.9.1 | `AR` | `203` at MSH^1^12 |
| A message structure the definitions or the guide do not carry | `AR` | `200` |
| A required field or segment missing, an RXA without a place of its own ([vaccinations](#vaccinations)), an undecoded escape | `AE` | `101`, `100` or `102`, located |
| MSH-3 and MSH-4 name a sender no enabled route takes | `AR` | `207` at MSH^1^4 |
| The source of the sender is paused, and the connection proves its route | `AR` | `207` |
| The connection's client certificate does not carry the `certificate_subject` of the message's route | `AR` | `207` at MSH^1^4 |
| The message's route holds no network the peer address lies in, or, on the plain listener, names no network; on the plain listener the connection then closes | `AR` | `207` at MSH^1^4 |
| The routes cannot be read | `AR` | `207` |
| A patient trigger's event cannot be stored in the inbound intake, or the state store does not say what was stored before | `AR` | `207` |
| Another delivery of the same message is still being stored | `AR` | `207`, naming the entries |
| Somebody has a draft of the composition open that the message would change, or marked it `inactive` | `AE` | `207`. Nothing is wrong with the message, but that can last for days, and a sender that repeats would hold up its other messages |
| A patient trigger names no identifier its event can be keyed by, or MRG-1 names another assigning authority than PID-3 | `AE` | `101` at PID-3 or MRG-1 |
| The name of the assigning authority is registered for a system in `patient_domains`, and its OID or UUID is registered nowhere ([a name without its OID](#a-registered-name-without-its-oid)) | `AR` | `207` at the number |
| The OID of the assigning authority is in `patient_domains` and has no type `ISO`, and its name is registered for another system ([an OID without its type](#an-oid-without-its-type)) | `AE` | `207` at the number |
| MSH-10 empty | `AE` | `101` at MSH-10 |
| A letter (`MDM`) or an order with an `OBX` whose message names no clinician, from a sender that is no device | `AE` | `101` at OBX^1^16 |
| A [result that names no clinician](#a-result-that-names-no-clinician), which the CDR refuses for its content or for a missing grant (`400`, `403`, `422`) | `AE` | `101` at the OBR-16 of its order, with the setting and the grant to make. A [visit](#a-visit-that-names-no-clinician) is answered the same at EVN-5 and PV1-7 |
| The time of a result, its order or its specimen (OBX-14, OBR-7, OBR-8, SPM-17) is there and is no time | `AE` | `102` at that field. One OBX-14 beside other results holds back [its own result alone](#a-message-stored-in-part) |
| A result, a vaccination or a document is dated after its message, or a vaccination before the birth of the patient ([times](#times-without-a-time-zone)) | `AE` | `207` at that field, and nothing is committed |
| A health care facility no listed sender names | `AE` | `207` at its field |
| A condition of the guide that stops the mapper, a Bundle with no `MessageHeader` | `AE` | `101` or `207` |
| No program maps any entry, an entry that does not map, a second subject, a conflict with the identity map | `AE` | `207`, one per refused entry, naming its `fullUrl` |
| The status of a report or a vaccination, or the yes or no of PID-24 or PID-30, that the terminology server has no translation for | `AE` | `103` at its field |
| The terminology server refused or did not answer a translation | `AR` | `207` |
| The terminology server holds none of HL7's table maps, or has not said so yet | `AR` | `207` |
| The CDR failed, was unreachable, timed out, or refused the bridge's credentials (`5xx`, `401`, `403`, `407`, `408`, `429`), but for a `403` to a message that names no clinician | `AR` | `207` |

An `AR` asks the sender to resend later; an `AE` says the message itself cannot
be taken as it is. The ERR-8 text is printable ASCII,
so it encodes in every character set a message can declare.

### Who acts on which answer

HL7 v2.5.1 §2.9.2.2 has `AE` for an error in the message, and `AR` for "reasons unrelated to its content or
format (system down, internal error, etc.)", most of which are over later. It leaves to the implementers
whether a message is sent again by itself. FerroBRIDGE uses them so (our own design):

| What happened | Answer | What the sender does | Who acts |
|---|---|---|---|
| It passes: the receiver is paused or off, another message about the same patient, order or document is being stored, a registration is on its way, the CDR, the patient index or the terminology server gives no answer | `AR` | Keeps the message and sends it again | Nobody, unless it lasts |
| An earlier message about the same document or vaccinations was not acknowledged | `AR` | Sends that one first, then this one | The sender |
| A setting is missing: no `patient_domains`, no time zone, an authority without its universal id | `AR` | Keeps the message and sends it again | Who runs FerroBRIDGE |
| The receiver never takes it: the structure, the version, the processing id, the document event, a line feed after each segment, or a sender, certificate or address it does not know | `AR` | Has to be stopped by hand: it gets the same `AR` as above and may send for ever, and sending it again changes nothing | Who set up the connection |
| Two patients were separated again, and the message changes what stands with the other one, or a merged patient has no record | `AR` | Keeps the message, since FerroBRIDGE keeps no copy of it | A person decides or makes the record, soon: the sender can hold up what comes behind it |
| A message changes a visit or a report whose number names another patient now | `AE` | Puts it on its error list and goes on | A person looks whose it is. FerroBRIDGE keeps no copy, so the sender sends it again when it is to be stored |
| The same for a letter, and for a message with nothing but such vaccinations | `AR` | Keeps the message | A person decides, soon: a sender that keeps its order holds every later message behind it |
| Anything else in the message that cannot be stored | `AE` | Puts it on its error list and goes on | Who the failures queue names |

### A commit acknowledgment

A sender that fills MSH-15 or MSH-16 asks for the enhanced mode of HL7 v2.4
§2.13.1, and each of the two fields says when it wants its acknowledgment (table
0155): always (`AL`), never (`NE`), on an error alone (`ER`) or on success alone
(`SU`).

| MSH-15 | MSH-16 | The answer |
|---|---|---|
| empty | empty | `AA`, `AE` or `AR`, as in the table above |
| wants one | anything | One commit acknowledgment: `CA`, `CR` or `CE` |
| wants none, or empty | wants one | One application acknowledgment: `AA`, `AE` or `AR` |
| wants none, or empty | wants none, or empty | None. The connection stays open, and a refused message is in the failures queue |

**A sender that is not told of a refusal needs the failures queue.** With nothing
but `NE` and `SU` in the two fields, a refused message gets no answer. The queue lists it, and only a bridge with a [`[state]`](configuration.md) database has one: without
it a result that is not stored is told to nobody and stands in the log alone. Set `[state]`
and let somebody read the queue, or have the sender ask for `AL` or `ER` in MSH-15.

`CA` stands where the table above has `AA`, so the CDR holds the message. `CR`
says that the message type, the version (MSH-12) or the processing id (MSH-11) is
not taken, and `CE` stands for every other `AE` and `AR`. The `ERR` segments are the
same. **A message gets one answer.** Where both fields want one, it is the commit
acknowledgment: FerroBRIDGE stores or refuses the message before it answers, so a
second message would say the same, and it does not send one.

### What the record does not hold

An `AA` can come with warnings (`ERR` with severity `W`) that name what of the message is
not in the record. FerroBRIDGE asks the compositions what they hold, so this covers every
message type. One warning stands for one reason, its ERR-2 names every place, and it
never shows a value. No specification governs the choice: it is FerroBRIDGE's own design.

| What is named | When |
|---|---|
| A whole segment, such as a diagnosis (`DG1`), a note (`NTE`) or a `Z` segment | No mapping stores anything of it |
| Each field that is filled in of a segment that is stored (`OBR`, `OBX`, `SPM`, `NTE`, `ORC`, `RXA`, `RXR`, `TXA`), such as the reason of a change (ORC-16), the method of a result (OBX-17), who interpreted it (OBR-32) or a field a site gives its own meaning (OBR-18 to OBR-21) | The record does not hold it, and the table below does not list it with a reason |
| The type, the severity, a date, who reported it and the other fields of an allergy (AL1-2, AL1-4 to AL1-6, IAM-2, IAM-4, IAM-5, IAM-7 to IAM-20) | The allergy is stored, and the record has no place for the field or no code for its value. [The segment is kept as it was sent](#allergies) |
| A result line (`OBX`) | It is not stored, as for a line that states no result: OBX-11 `N` (not asked) or `O` (order detail), with an empty OBX-5 |
| The value of a result that says it is final (OBX-11 `F`, `C`, `A`, `B` or `V`), at its OBX-5 | OBX-5 is empty, or `""`, which deletes the value. The result is stored without a value, with the status it has, and a unit alone (OBX-6) is not stored. The warning says which of the two it is. An empty line of a text whose other lines hold something is not named, also when one of the two lines has only the name of the test (OBX-3) and the other has it beside the code. A line of another device (OBX-18) is no such other line: the warning then says that the value of that device stands, and that the one of this device has to name it. A result that is passed over is not named either: a newer message set it, or the record says that the test gives none (OBX-11 `X`), and the `AA` then says that |
| A reference range (OBX-7) | Its result is stored without it |
| A file (OBX-2 `ED`), at its OBX-5 | Its result is stored and the mapping of your site reads no file. Get the file from the sender, and let the mapping read the extension `http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value` of the `Observation`, as `hl7v2-laboratory` does |
| Fields of an order that change how its result is read: the volume (OBR-9), the danger code (OBR-12), the clinical information (OBR-13), the reason (OBR-31), the comment of the collector (OBR-39), the modifier of the procedure (OBR-45), and what the placer and the filler add to the test, such as its side or the position of the patient (OBR-46, OBR-47) | The record does not hold the field, also when the rest of the segment is stored |
| Who a comment is from (NTE-2) in a code that is none of HL7 table 0105 (`L`, `P`, `O`), and the kind of comment (NTE-4) other than a remark (`RE`) | As above. The text of the comment is stored |
| The additives, the modifier of the body site, such as the side, and the modifier of the collection method in the specimen source of an order (OBR-15.2, OBR-15.5, OBR-15.6), and its type, method and body site (OBR-15.1, OBR-15.3, OBR-15.4) when they are not stored | As above. The warning names the component. [Beside an `SPM`](#the-specimen-in-the-order-itself-obr-15) it says when the order names another type or body site |
| Fields of a result that change how it is read: its probability (OBX-9), the kind of normal range it is held against, such as one of an age or a sex (OBX-10), the site that was observed (OBX-20) and its mood, such as a goal (OBX-22) | As above |
| Fields of a specimen that change how its results are read: the modifier of its type (SPM-5), the additives (SPM-6), the modifier of the source site, such as the side (SPM-9), the collection site (SPM-10), the amount (SPM-12), the description (SPM-14), the risk (SPM-16), the availability (SPM-20), the reject reason (SPM-21), the quality (SPM-22), the appropriateness (SPM-23), the condition (SPM-24), and the type and the condition of the container (SPM-27, SPM-28) | As above |
| Each other field of PV1 and PV2 | The message writes the visit, and the visit has no place for the field. The composition keeps both segments as they were sent, in `FEEDER_AUDIT.original_content` |
| A second and further doctor, place or facility in one field of PV1, such as PV1-9 | As above. The visit holds the first one, and the warning names the place of each other one |
| The discharge disposition (PV1-36) | As above. Without PID-29 and PID-30 the warning adds that a death may be stated there alone, so have a person look, unless the terminology server says that the code is no death ([how](#which-discharge-disposition-is-a-death)) |
| The fields of PV1, PV2, PD1, NK1 and IN1 about care or privacy, such as a living will, an advance directive, precautions or the diet | In any message |
| The role of a contact, such as the emergency contact (NK1-7) | In any message, unless it is `U`, unknown (table 0131) |
| What says who may see the content: ORC-28, TXA-18, MSH-26, PD1-12, PV2-22 and `ARV` | In any message, unless the value asks for no more than the usual care (TXA-18 `U`, ORC-28 and MSH-26 `U`, `L`, `M` or `N`, PD1-12 and PV2-22 `N`) |
| A death (PID-29, PID-30) | In a message that is no ADT message |
| A death indicator (PID-30) other than `Y`, `N` and the explicit null | Beside a PID-29, which is read. Without a PID-29 the message is refused with `AE`, since the terminology server has no translation for the code |
| A death in an accident (ACC-6 `Y`) | PID-29 and PID-30 do not tell the death |
| What the record held and the message took out with something else, such as the comment of another application on a death that is taken back. The warning names the element by its name in the template, at the segment of the message | FerroBRIDGE does not show the element, so the sender cannot know of it. The version before still holds it. A message that is sent again does not get this warning. The day the entry was last updated is left out, since every change takes it out |

These are not named, so that a sender does not get a warning for each message:

| What is not named | Why |
|---|---|
| The segments of the message itself: `MSH`, `SFT`, `EVN`, `MRG` and the like | They say nothing of the patient's care |
| The other fields of `PID`, `PD1`, `NK1`, `GT1`, `IN1` to `IN3`, and `UB1`, `UB2` and `BLG` | They say who the patient, the relatives and the payers are |
| The other fields of PV1 and PV2 in a message that only repeats the visit, such as a result | The ADT messages bring the visit |
| Beds, accounts and bills in a visit: PV1-20 to PV1-35, PV1-40, PV1-41, PV1-46 to PV1-49, PV1-51, PV2-1, PV2-16, PV2-18, PV2-19, PV2-30 and PV2-32 | They say nothing of the patient's care |
| PD1-12 and PV2-22 with the value `N` | HL7 table 0136 reads it there as normal access |
| SPM-20 with the value `Y` | The specimen is there |
| SPM-6 `NONE`, SPM-22 `E` or `G`, SPM-23 `A` or `P`, OBX-10 `N`, and OBX-22 `EVN`, alone or as a code of their HL7 table | There is no additive, the specimen is of excellent or good quality and is appropriate or preferred, the normal range is the generic one, and the observation was made. The same code of another coding system is named |
| ORC-5 `A`, `CM`, `IP` or `SC`, ORC-35 `A`, and TXA-20 `AC` or `AA`, alone or as a code of their HL7 table | The order is on its way or done, the segment adds something, and the document is in use. Any other status is named, such as `CA`, a cancelled order |
| The set id of a segment, its first field, such as OBX-1 | It numbers the segment. A first field that is no set id, such as PD1-1, is compared as any other |
| An `OBR` with result lines, as a whole | Its numbers are in the `FEEDER_AUDIT`, and each line is named by itself |
| OBX-2, OBX-3, OBX-5, OBX-6, OBX-11 | The test, its value, its unit and its status: a result without one of them is told or refused by a check of its own |
| OBX-4 | It ties results together: a message whose groups would be lost is refused |
| OBX-7 | The reference range is compared by itself |
| OBX-14, OBX-19 | The times of the result: one that cannot be read is told or refused by a check of its own |
| OBX-18, OBX-23 | What made the result, and where: one that differs from the one the report names is told by a check of its own |
| OBX-24, OBX-25 | The address and the medical director of the laboratory that OBX-23 names |
| OBX-21 | A number of the result at its sender |
| OBR-2, OBR-3, OBR-51, OBR-52, OBR-53 | The numbers of the order: the `FEEDER_AUDIT` holds the ones that name it |
| OBR-4, OBR-25 | The test and the status of the report: checks of their own refuse or tell what is missing |
| OBR-26 | It ties the order to a result: a message whose groups would be lost is refused |
| OBR-7, OBR-8 | The times of the measurement: one that cannot be read is refused |
| OBR-14 | When the laboratory received the specimen: SPM-18 says it too and is asked for, and without an SPM this time is not stored |
| OBR-22 | When the report was issued: it is stored with the report, one without an hour is told by a check of its own, and one that is no date is left out |
| OBR-5, OBR-6, OBR-11, OBR-23, OBR-24, OBR-27, OBR-30, OBR-36, OBR-37, OBR-38, OBR-40, OBR-41, OBR-42, OBR-43, OBR-48 | How the order was placed, planned, transported and paid |
| OBR-10, OBR-16, OBR-17, OBR-28, OBR-34, OBR-35 | Who drew the specimen, ordered, typed and gets a copy: they are stored only where one of them is the author of the report |
| SPM-2, SPM-30, SPM-31, SPM-32 | The numbers of the specimen: the `FEEDER_AUDIT` holds the ones that name it |
| SPM-11, SPM-17 | The role and the time of the specimen: checks of their own refuse what does not hold |
| SPM-25, SPM-26 | How much of the specimen is left, and how many containers there are |
| ORC-1, ORC-2, ORC-3, ORC-4, ORC-6, ORC-7, ORC-8, ORC-9, ORC-10, ORC-11, ORC-12, ORC-13, ORC-14, ORC-15, ORC-17, ORC-18, ORC-19, ORC-20, ORC-21, ORC-22, ORC-23, ORC-24, ORC-26, ORC-27, ORC-28, ORC-29, ORC-30, ORC-31, ORC-32, ORC-33, ORC-34, ORC-36, ORC-37, ORC-38 | The numbers of the order, which are in the `FEEDER_AUDIT`, how it was placed and by whom. Its confidentiality (ORC-28) is told by a check of its own |
| NTE-3 | The comment: a note that is not stored is told as a whole |
| RXA-1, RXA-2, RXA-21, RXA-25, RXA-26, RXA-29 | They number the dose, or say what is done with an earlier one, which is refused |
| RXA-3, RXA-5, RXA-6, RXA-7, RXA-9, RXA-20 | The vaccine, its time, its amount, its source and its status: checks of their own tell or refuse what is missing |
| RXA-10, RXA-11, RXA-17, RXA-22, RXA-27, RXA-28 | Who gave, made and typed it, and where: a place that is not stored is told by a check of its own |
| TXA-2, TXA-3, TXA-4, TXA-6, TXA-17, TXA-18, TXA-19 | The kind, the times and the statuses of the document: checks of their own tell or refuse what is missing |
| TXA-7, TXA-8, TXA-30 | When the document was typed and edited, and its events: they are not stored, and the time it was written (TXA-6) is |
| TXA-10, TXA-22 | Who is to sign and who signed: one who signed and is not the author is told by a check of its own |
| TXA-5, TXA-9, TXA-11, TXA-12, TXA-13, TXA-14, TXA-15, TXA-16, TXA-23, TXA-26, TXA-27, TXA-31 | Who did, wrote and typed it and gets a copy, and its numbers: a second author and a parent document are told by checks of their own |
| AL1-3 | The allergen: an allergy without one is told by a check of its own |
| IAM-3, IAM-6 | The allergen and the action: checks of their own tell what is missing |

A message that is sent again gets the same warnings of this section each time, since the
first answer can be an `AR` that named nothing, as when the import record failed after the
commit. The same holds for a message whose results are all in the record already and that
brings something new beside them, such as an allergy.

The failures queue lists what is named too, so that a person at your site sees it. There is
one entry for each sender, segment and reason code, and one for each field under
`field-not-in-record`, with the number of messages that brought
it and the control id of the newest. An entry names the fields and never a value. The codes
are `segment-not-in-record`, `result-not-in-record`, `result-without-value`,
`result-value-deleted`, `range-not-in-record`, `file-not-in-record`,
`field-not-in-record`, `disposition-not-in-record`, `death-not-in-record` and
`restriction-not-kept`. The fields
that a visit keeps as they were sent are not listed. **An entry you dismiss stays
dismissed**, and later messages only count in it, for every later patient of that sender, so
dismiss one only when your site gets
the data another way. Four codes are the exception: under `death-not-in-record`,
`restriction-not-kept`, `result-without-value` and `result-value-deleted` each message has an
entry of its own. For the last two, ask the laboratory for the value and let it send a
correction (OBX-11 `C`), or OBX-11 `X` when the test gave none. The results without a value
that have a comment (`NTE`) are one entry for each sender and test (OBX-3) under
`result-without-value`, since the record holds the comment and some laboratories send the
headings of a report as final results. Such an entry names no composition. **Dismissing it covers
that one test of that sender**, for every later patient: each later final result of the test that
comes empty with a comment. Dismiss the entry of a heading, which leaves those of the
other tests open, and leave the entry of a test such as potassium open. Look in the message by its control id which test
it is. Without a `[state]` database there is no queue, and only the sender
is told.

### Production messages alone

The face takes a message whose processing id (MSH-11, HL7 table 0103) is `P`,
production. HL7 v2.4 §2.16.9.11 has the field decide whether a message is
processed, and §2.13.1.2.1 rejects one whose processing id does not suit the
receiver. A training (`T`) or debugging (`D`) message, and a code outside the
table such as the `Q` of an Afinion 2 analyser's quality control, is answered
`AR`: nothing of it is mapped, no patient event enters the intake and nothing
is committed. The failures queue lists it as `not-production`, or as
`processing-id-missing` when the field is empty. Set an analyser to send
patient results only, so its quality controls never arrive.

Other senders mark a control by its specimen, in a production message. HL7
v2.5.1 §13.5.3 names three places for the role of a specimen: SPM-11, OBR-15.7
and SAC-6.7. A message in which one of them holds a role other than `P`, a
patient's, is answered `AE` at that field and listed as
`not-a-patient-specimen`: a control (`Q`), a calibrator (`C`) or a pool (`L`) is
no result of one patient. A blank role is a patient's (§4.5.3.15), so its result
is taken.

A sender that marks its controls anywhere else is not recognised by itself. Name
the place in the source's `control_marks`, such as
`{ "segment": "OBR", "field": 15, "value": "Q" }`, or have it send patient results
only.

### Vaccinations

A vaccination message (`VXU^V04`) says for each vaccination what became of it.
The mapping keeps these apart:

| In the message | `Immunization` |
|---|---|
| RXA-20 `CP`, or empty | `completed` |
| RXA-20 `RE` (refused) or `NA` (not administered) | `not-done` |
| Any reason in RXA-18, whatever RXA-20 says | `not-done`, with the reason. HL7 v2.5.1 §4.14.7.18: "Any entry in the field indicates that the patient did not take the substance" |
| RXA-20 `PA` (partially administered) | `completed`, with `isSubpotent` and the reason `partial` |
| RXA-9 `00` of the table `NIP001`, a new record | `primarySource` true |
| RXA-9 with any other code of `NIP001`, a vaccination told from history | `primarySource` false, with the code in `reportOrigin` |
| Any other note in RXA-9 | its text in `note` |

HL7 v2 leaves the codes of RXA-9 to the sender. `NIP001` is the CDC's table and
the one FerroBRIDGE reads. A code of another table is kept as a note, by its
text, and says nothing about where the vaccination was given.

Each vaccination is an RXA with its own ORC before it, and its RXR and OBX segments after
it. From HL7 v2.5 on the ORC is required, so a second RXA behind one ORC has no place of its
own: the message is answered `AE` at that RXA and nothing of it is stored, since its route
and its site would be read as those of the vaccination before. In v2.3, v2.3.1 and v2.4 the
ORC is optional, and each RXA is a vaccination of its own.

A message that changes (`U`) or deletes (`D`) a vaccination sent before is
answered `AE` at its RXA-21, and nothing of it is stored. The failures queue
lists it as `vaccination-changed` or `vaccination-deleted`: correct the record by
hand.

### A document or a vaccination that comes again

A sender can send a document or a vaccination again in a message of its own, with a new
MSH-10. A registry sends the whole list of a patient again with every new vaccination.
The bridge remembers what it stored, for each patient:

| What comes again | What happens |
|---|---|
| The same number and the same content | `AA`. Nothing is stored again. Of a list, only what is new is stored |
| The same vaccination, and somebody marked the one that stands as no longer valid for use (`inactive`) | `AA` with a warning at its RXA: it is not stored again, and nothing gives it out. Look in the record whether it holds, and store that composition as `complete` when it does |
| The same document number, and a completion status (TXA-17) that is a step towards the signature, or another one before it from a newer message | `AA`. The composition gets a new version with the text of the new message ([below](#a-letter-that-is-signed-later)) |
| Such a next version of a letter that somebody else changed in the record since | `AA`. What the letter says takes the place of what the other one wrote, and the version before still holds that. What somebody added beside the letter, such as a link to another record, stays in the new version, also when that one is signed. The sender gets a warning at TXA-12, and the failures queue lists it as `changed-document-replaced` with the version that held the change. Where nobody can tell who wrote what stood, the entry is `changed-document-unclear`. When the answer to the message was lost and it comes again, the `AA` to the second one says so |
| The same document number and another availability (TXA-19): cancelled (`CA`), obsolete (`OB`), unavailable (`UN`) or available again (`AV`) | `AA`. A cancelled letter leaves the record, and one of the others gets a new version ([below](#a-letter-that-is-cancelled-or-withheld)) |
| The same document number and other content otherwise | `AE` at TXA-12. Nothing of the message is stored and the record stays as it is. The failures queue lists it as `document-number-reused` |
| The same order number of a vaccination and other content | The vaccination stays as it stands, and the other ones of the message are stored ([below](#a-vaccination-that-was-corrected)) |
| The same number from another assigning authority | A document or a vaccination of its own |
| The same document number for another patient | A document of its own. The sender gets a warning at TXA-12, and the failures queue lists it as `document-number-of-another-patient`, without naming the other patient |
| The same order number for another patient | A vaccination of its own |

The number of a document is TXA-12 and the number of a vaccination ORC-3, each with
the assigning authority it names. Without one, it is the sender's own.

A vaccination without an order number is told by its vaccine (RXA-5), lot (RXA-15) and
time (RXA-3):

- The same three and the same content are one vaccination.
- The same three with other content are a vaccination that was corrected, listed as
  `vaccination-differs`.
- Another vaccine or another day is another vaccination.
- Two of one message that say the same, day included, are stored once, and the sender gets
  a warning at the one without a number. Send the order number of each when they are two.
  The first number that comes for the one that stands becomes its number, and the second
  number is a second vaccination, whether they come in one message or in two. `9999` is not
  such a number.

A vaccination that stands is never the one corrected when the message says it again, so a
second dose of the same lot beside it is stored.

A vaccination without a whole day in RXA-3, so with none, a year or a month, is never taken
for another one unless both have the same order number. `9999` is no order number here:

- Two of one message that say the same are both stored.
- A list that comes again is recognised by how many of them say the same. The sender gets one
  warning for all of them, which names the RXA-3 of each, since a further vaccination that
  says no more than a known one cannot be told from it. Send its date or its number.
- One that may be on the day of another of the same vaccine is stored, and the sender gets a
  warning at RXA-3 to look whether the two are one.

Some senders give one order number to several vaccinations of one message. Those are
told apart by the vaccine, the day and the lot. The number of a vaccination that was not
given names no single one, since senders use `9999` for all of them. A vaccination that
was refused and one that is given later under the same number are both stored.

Under one number a vaccination that is told from history (RXA-9) and was seen given
before, or the other way round, is a corrected one.

A vaccination that is stored may still correct one that stands. The sender gets a warning
to look when the message does not repeat the one that stands, and the new one has:

| What the two share | The warning |
|---|---|
| The vaccine and the day, with another lot, another time, another number or no telling | RXA-15 |
| The vaccine and the day, and one of the two is told from history | RXA-9 |
| The vaccine, and one of the two names no day that tells them apart, whether the message repeats the one that stands or not | RXA-3 |
| An order number the sender gives to several vaccinations | ORC-3 |

#### A vaccination that was corrected

A registry sends the whole list each time, so one corrected vaccination does not hold up
the others:

- The new vaccinations of the message are stored, and the corrected one stays as it stands.
- The answer is `AA` with a warning at its ORC-3, or at its RXA-5 when it has no number.
- The failures queue lists it once as `vaccination-number-reused` or
  `vaccination-differs`, whatever number of lists bring it again.

A message that brings nothing but such vaccinations is answered `AE` at the same field.

Ask the sender which of the two holds. Then correct the composition in the CDR, or leave it
when it is right and dismiss the entry in the queue. The next list passes without the
warning when the composition says what the list says, who wrote it aside, or when the
entry is dismissed. The observations beside the vaccination count too, which the
composition keeps as text in its `feeder_audit`. Another correction of the same vaccination is a new entry. Without a
`[state]` database there is no queue, so only a corrected composition ends the warning.

#### A letter that is signed later

A sender can send a letter as `T02` when it is dictated and again as `T02` when it is
signed. The bridge follows the completion status (TXA-17). HL7 gives its codes no order,
so these levels are our own: `DI`, `DO`, `IP` and `IN` are one, then come `PA`, `AU` and
`LA`.

| The new message, against the letter that stands | What happens |
|---|---|
| A higher level, whatever the time of the message | A new version of the same composition, with the text of the new message |
| Another status of the same level, from a newer message (MSH-7) | A new version as well |
| Another status of the same level from an older message, a lower level from one that is not newer, or what an earlier version said | `AA`, and nothing changes |
| Another status of the same level, from a message of the same time | `AE`, `document-number-reused` |
| A lower level with other content, from a newer message | `AE`, `document-number-reused` |
| The same status, or none, and other content | `AE`, `document-number-reused` |
| A new version that leaves out the time (TXA-4, TXA-6) the letter that stands states | `AE` at TXA-4, `document-time-left-out`, and the letter that stands is unchanged |

After a merge that was undone, a letter that stands under the same number and belongs to the
other person is never changed: [the message waits](undone-merge.md#a-letter) with `AR`.

A letter without any text or file is refused with `AE` at OBX-5, so an empty signed one
never takes the place of the text that stands.

A signed letter (`AU` or `LA`) is never replaced by an unsigned one. The versions before
stay readable in the CDR. Read as FHIR, the letter is there once, as its last version.

A document without a number cannot be compared. It is stored each time it is sent, and
the sender gets a warning at TXA-12. A cancel without a number is refused.

#### A letter that is cancelled or withheld

A sender that sends `T02` alone takes a letter back by sending it again with the same
TXA-12 and another availability (TXA-19), whatever its TXA-17 says. HL7 calls a cancelled
document one that "has been removed from a patient's record with no replacement", and has
an obsolete one kept "for historical reference" (v2.5.1 §9.2.1).

| TXA-19 of the new message | What happens to the letter that stands |
|---|---|
| `CA`, cancelled | `AA`. The composition is deleted. The message needs no text: OBX-5 can be empty. The OBX itself has to be there, since HL7 requires one in a `T02` (v2.5.1 §9.5.2): without it the answer is `AE`, `100`, and the letter stays. The CDR keeps its versions, and a read as FHIR is answered `410 Gone` |
| `OB`, obsolete, or `UN`, unavailable for patient care | `AA`. The composition gets a new version with that status. A read as FHIR is answered `404`, since FHIR would call it current |
| `AV`, available, or none, after `UN` | `AA`. A new version, which is read as FHIR again. Not when its TXA-17 is a step back: `AE`, `document-number-reused` |

An older message, or a copy of what an earlier version said, changes nothing and is answered
`AA`. These are refused with `AE` at TXA-12, and the failures queue lists them:

| The message | The entry |
|---|---|
| A letter under the number of a cancelled one, from a newer message. Send it under a new number | `document-cancelled-before` |
| `AV` or `UN` for an obsolete letter, from a newer message. Send it under a new number | `document-obsolete-before` |
| `CA` or `OB` that is older (MSH-7) than the letter that stands. Ask the sender which holds | `document-changed-after-cancel` |
| `CA` for a number under which the record of this patient holds no letter. Nothing is stored. When the letter waits in the failures queue, store it first and send the cancel again | `cancelled-document-unknown` |
| The same, when the record of another patient holds a letter under the number. Ask the sender which patient is right | `cancelled-document-of-another-patient` |
| `CA`, or a new version, when the record of this patient holds more than one letter under the number, as it can after a merge, also when one of them is cancelled already. None of them is changed or deleted, and the entry names each composition. Look which one the sender means, and correct or delete it by hand. Once only one of them is left and its sender cancelled none, a new version is stored as the next version of that one: the `AA` warns at TXA-12, and the failures queue lists `document-number-stands-once` with both compositions. A cancel stays refused then, since it can be about the deleted one, and its entry names the letter that still stands: delete that one by hand when the sender means it. When one of them was cancelled by its sender, have the sender use a new number for what follows | `document-number-stands-twice` |

**A letter that comes after its cancel is stored and visible** until the cancel is sent again. The entry of the cancel
stays open in the failures queue, so send the cancel again before you close it.

A letter that somebody else changed in the record since is cancelled all the same. The sender gets a warning at
TXA-12, and the failures queue lists it as `changed-document-cancelled` with the version that held the change, or as
`unclear-document-cancelled` where nobody can tell who wrote what stood. The history of the composition in the CDR says
that its sender cancelled it, and an outbound feed takes back what it sent of the letter. The cancel notification
`T11` is not taken ([documents](../evaluate/hl7v2-document-mapping.md#which-messages-it-takes)).

Two messages about one document, or about the vaccinations of one patient, that arrive
at the same moment are taken one after the other, also when two replicas take them. The
second waits ten seconds at most, for all it waits for together. After that it is answered
`AR` and listed as `sent-at-the-same-time`, and its sender sends it again.

The patient is known by the number (PID-3) as it is written and, once there is one, by the
record in the CDR. So two senders that write the number of one new patient in two ways do not
store one vaccination twice.

A new [allergy](#allergies) is stored once too when two replicas take it at the same moment. It
is held by its sender and its allergen or number alone, so other allergies wait for nothing in
another replica. When the earlier message is still not finished after ten seconds, the visit is
stored, and what becomes of the allergy depends on what is known of that message:

- **Nobody knows whether it is stored:** the allergy is stored, since one that is missing does
  more harm than one that stands twice. The sender gets a warning at it, and the failures queue
  lists its composition as `may-stand-twice`: compare the two in the record of the patient, and
  delete one by hand if they are the same.
- **The CDR holds it:** the allergy is not stored, since the record holds what that message
  said of it. The message is answered `AE`, and the queue lists it as `allergy-awaits-earlier-message`
  until the record says what this message says. Have that message sent again first, then this one.

One replica takes the messages with allergies of one patient one after the other, whatever the
allergen is. One that still waits after ten seconds is answered `AR` with its visit, as
`sent-at-the-same-time`, and nothing of it is lost: its sender sends it again.

**When the answer of the CDR is lost,** or a replica stops between the commit and its own
rows, the message is not acknowledged. Its sender sends it again:

- The same message is recognised. Each message names the CONTRIBUTION it is stored in, so
  the CDR refuses it a second time, and the bridge finishes what it began. This needs a
  CDR that keeps the uid it is given, as ITS-REST describes it.
- When another message stored a part of it meanwhile, also its visit alone, the same message is
  answered `AA`. The bridge reads the CONTRIBUTION of the first delivery and stores nothing. A
  part no other message stored is known by its own composition from then on.
- The same holds when the bridge knew that the message was stored and stopped before every row
  of it was written, and when two connections opened one visit at the same moment: the visit is
  known by the composition of one message, and the other message names its own when it comes
  again.
- A composition of it that stands beside what the other message stored gets a warning at
  MSH-10, and the failures queue lists it as `may-stand-twice` with its kind (visit, allergy,
  vaccination or letter): look in the record of the patient whether it stands twice, or still
  says what a later message changed or took away, and delete it by hand then. For a visit the
  entry names the composition the bridge follows. Keep that one, since a later transfer or
  discharge changes it alone: take over in it first what only the listed one says, such as the
  ward, and then delete the listed one. When that visit was cancelled meanwhile, delete the listed
  one too.
- What the first delivery did not store so is told at its field, and nothing more is done for
  it. The queue lists it as `left-out-at-first-delivery` for a part the message was stored
  without, such as an allergy the CDR refused, as `differs-from-first-delivery` for a part that
  is stored with other content, for example by an earlier mapping, and as
  `visit-not-withdrawn` for a visit that still stands: correct the record by hand, or have the
  sender state it in a new message. The entry of an allergy closes when a later message stores
  it. Dismiss any other one by hand.
- The bridge asks for the CONTRIBUTION when the CDR refuses its uid, and when the record leaves
  nothing of a message to store. While the CDR has no answer to that question, the message is
  answered `AR`. A CDR that refuses it for good, such as with a `403`, holds up no message whose
  content the record holds already: that is taken, the log says that the bridge could not look,
  and nobody is told of a second composition. Give the bridge the right to read a CONTRIBUTION.
- Another message about the same document or patient is answered `AR`. For five minutes it
  is `sent-at-the-same-time`, since the commit may still arrive. After that the bridge asks
  the CDR in the record the first message was written to, whatever patient the new one is
  about. When the first message is there, the answer is
  `an-earlier-message-is-not-finished`, which names the first one by its sender and its
  MSH-10: send the first one again, and then this one. When
  it is not there, the new message is stored. When the CDR does not answer, it is `AR` again.
  The five minutes are counted by the clock of the state store, so replicas whose clocks differ
  agree on them.
  One call to the CDR may take two minutes at most
  ([`[cdr.endpoint] timeout`](configuration.md)), so the first commit is over by then.

**When the first message is sent again and again** and the CDR never says that it is stored, the
five minutes begin anew each time. The failures queue lists it once, as
`an-earlier-message-gets-no-answer`, as soon as another message waits for one that has had no
answer for five minutes in all: look why the CDR does not take it, or dismiss the entry as below.

**When the first message never comes again,** the ones that wait for it are answered `AR` each
time. The failures queue lists the first one once, as `an-earlier-message-is-not-finished`, with
its sender and MSH-10. The entry closes by itself when that message comes again. Dismiss it to let
the message go: the next ones are stored then when they are sent again, and the history says who
dismissed it and why. The first message can be in the CDR and the bridge does not know what it
stored. So each document, vaccination or allergy that is stored after that and may be the same
gets a warning beside its `AA`, and the queue lists its composition as `may-stand-twice` with the
MSH-10 of the first message: compare the two in the record of the patient, and delete one by hand
if they are the same. For the vaccinations this holds until the first message comes after all,
but not for one that was given after it came.

**After an upgrade** from a version before 0.0.44 the bridge does not know the documents
and vaccinations a mapping of your own stored before. One that is sent again after the
upgrade is stored once more, and is known from then on. If your registry sends whole
lists, compare the record of a patient with the first list that arrives, and delete what
stands twice.

The bridge keeps digests under the `[state.seal] lookup_key`, never a number, a vaccine,
a lot or a text. It does not look in the CDR: a document or a vaccination that was
deleted there stays deleted when the same one is sent again. After two patients are
merged, a list for the patient that remains is stored in that patient's record once. No
specification governs how a receiver finds something again: our own design.

### A repeated message

A message is a repeat of a committed one when all of these are the same: the
sender (MSH-3 and MSH-4, which name one route of one source), the device
(OBX-18, the first that names one), the message type, MSH-10 and the content.
The content leaves out the date and time of the message (MSH-7) and its
sequence number (MSH-13), which a sender may write anew. A repeat is answered
`AA` and stores nothing again. No specification governs how a receiver
recognises a repeat: our own design.

- Two senders, or two devices behind one sender, can use one MSH-10. Each
  message is stored.
- A sender that uses the MSH-10 of a committed message for another one is
  answered `AE` at MSH-10, and the failures queue lists the message as
  `message-number-reused`. A sender whose counter starts again meets this
  too, so give it the longest counter it has.
- A message stored without an [allergy the CDR did not take](#an-allergy-the-cdr-does-not-take)
  stores that allergy when it comes again. One of which another part was not stored and could be
  now is answered `AE` at MSH-10 and listed as `message-stored-in-part`: the part has to come in
  a new message.
- The identity map keeps a digest of the content under the
  `[state.seal] lookup_key`, never the content.

Bridge versions before 0.0.44 recognised a repeat by the message type and MSH-10
alone. When two senders used one number, they stored the first message and
answered the second `AA` without storing it, and no page of the bridge shows
it. To look for one:

1. In the log, find each `control_id` with one `message_type` that has more
   than one `message acknowledged` event with `ack` `AA`. The
   `mllp_connection` span around the event names the peer. The same peer
   twice is most often a message sent again, and two peers are two senders.
2. In the CDR, find the compositions whose `FEEDER_AUDIT` names that MSH-10
   as a feeder system item id. The originating system names the sending
   application, or the device of a device source.
3. A sender or device of step 1 without a composition in step 2 lost its
   message. Have it send the message again.

Those versions did not read MSH-11 either and kept no trace of it, so only the
sender's own list can tell which of its earlier messages were tests or quality
controls.

### Values, units and bounds

| The sender writes | The record holds |
|---|---|
| A number with a unit (`NM`, OBX-6) | A quantity |
| A number without a unit (`NM`, `SN`), such as an INR or a pH. A coding system alone, `^^UCUM`, is no unit | A text that says so, such as `2.4 (no unit given)`, with its range in words and its flag. The `AA` carries a warning at its OBX-6 |
| The same of a test the source names as one [without a unit](#tests-without-a-unit) | A quantity with the unit `1` |
| A number in a text (`ST`) without a unit | The text as it is, `5.4`. Nothing says that the unit is missing (#3055) |
| A bound in a numeric field, such as `<5` | A quantity with the bound |
| A text (`ST`, `TX`, `FT`) with a unit | The text with the unit after it, such as `4.85 mmol/L`: the unit's text (OBX-6.2) or else its code, and once when the text has it already |
| Any other value with a unit | The value. The unit is counted as `unmapped-field` |

A message does not say whether a value has no unit or somebody forgot it, and HL7
v2.5.1 §7.4.2.6 asks one only of a value on a continuous scale. An openEHR quantity
cannot leave its unit out, so the number is stored as a text and no unit is made up.
A query on numbers, such as a trend, does not find it, and a FHIR reader gets it as
`valueString`.

An empty field says nothing of what stands (§2.5.3). So for one result that stands as
final:

| Stands | Comes as `F` | The record |
|---|---|---|
| The number without a unit | The same number with one | Holds it with its unit, in a new version, without `C` |
| The number with a unit | The same number without one | Keeps it as it stands. The `AA` says so at OBX-6 |
| Either | Another number, or another range, flag or method beside it | Keeps what it holds, until the laboratory sends a `C` |

A withdrawal finds the number either way.

### Tests without a unit

A person at the laboratory knows which tests have no unit. Name them in the source, by
the code and the coding system the sender writes in OBX-3:

```json
{
  "tests_without_unit": [
    { "code": "34714-6", "system": "LN" },
    { "code": "2744-1", "system": "LN" },
    { "code": "1759-0", "system": "LN" }
  ]
}
```

Take the codes from the list of your own source (below) and not from this page: a
laboratory that sends the INR in plasma (6301-6) sees no change from the first line. These
three are LOINC codes: the
[INR in blood by coagulation assay](https://loinc.org/34714-6), the
[pH of arterial blood](https://loinc.org/2744-1) and the
[albumin/globulin mass ratio in serum or plasma](https://loinc.org/1759-0). FerroBRIDGE
names no test of its own.

- An empty OBX-6 of such a test gives a quantity with the unit `1`, the unity of
  [UCUM](https://ucum.org/ucum) (§18), without a warning. Its reference range gets limits,
  and a FHIR reader a `valueQuantity`.
- **A unit the sender does give stands.** A graph of the INR can then hold `1` and
  `{INR}`, which are two units to a program that compares them.
- `system` is empty (`""`) for a sender that writes no coding system. The code can also be
  the alternate one (OBX-3.4 and OBX-3.6). A name never counts.
- Leave out what has a unit that somebody can forget: a ratio of two amounts such as
  albumin/creatinine (mg/g or mg/mmol), a per cent, a count.
- A setting changes nothing in the record. A result that was stored as a text becomes a
  quantity when a new message brings the same number. Until then a graph starts on the day
  the test was named, so show the texts beside it.

To see what to name, ask the operator API for the tests of the source that came without a
unit, each by its code with the number of messages that brought it without one and with one:
[`GET /operator/sources/{id}/tests-without-unit`](operator-api.md#get-operatorsourcesidtests-without-unit).
Compare the two counts. **A test that also comes with a unit has one**, and somebody forgot
it: 3 without and 4,120 with is such a test, so do not name it. One that never comes with a
unit may have none: ask the laboratory before you name it. A test you named stays on the list
when messages bring it with a unit, which says that it was named by mistake, or that the
laboratory began to send its unit.

**A test that was named by mistake:**

1. Remove it from the source.
2. Find what stands with an AQL query on its code and `value/units = '1'`.
3. When the laboratory sends such a result again without a unit, it becomes the text again,
   and with a unit it gets that unit. Correct the others by hand.

### Results that belong together

A culture with two organisms has the results of each under its own sub-ID (OBX-4, HL7 v2.5.1
§7.5.5.1). The record has an event for each organism, named "Result with results of its own",
with the organism first and its antibiotics below it. Results of no organism, such as a Gram
stain without a sub-ID, stand in the event of the report itself. A FHIR client gets each
organism as an `Observation` that lists its antibiotics in `hasMember`. The comment of each of
several organisms gives its number: "sent with the sub-ID 2".

An antibiotic stands with an organism only when the whole order says so for certain:

- no test stands twice under one sub-ID,
- the first result under each sub-ID is a code or words, and not an answer or a number,
- and that first result is of the same test (OBX-3) for every organism.

The group is what stands before the first point or letter of the sub-ID, so `1.1`,
`1.2` and `1a` are group 1.

**When it is not certain, everything is stored and the record says so.** The results stand in an
event named "Panel of results". The comment of each says that nobody named its organism, with
the sub-ID as it was sent, and the answer has a warning (`W`) at the OBR. Read such a culture at
the laboratory before anyone chooses an antibiotic by it. This happens when the laboratory
sends no sub-ID with two organisms, numbers every line, or uses the sub-ID for the bottle. One
organism with its antibiotics and no sub-ID is stored as one list, without a warning.
The bridge does not see two organisms written as text without an `S`, `I` or `R` for one
antibiotic of both, or antibiotics in an order of their own that names no parent.

**An antibiogram in an order of its own** names its organism by the parent result (OBR-26 with
OBR-29). It is stored as a report of its own. The comment of each result says "result for the
organism sent with the sub-ID 2 of order FILLED-1", and the answer has a warning (`W`) at OBR-26.
Look for that number in the comments of the culture. The name of the organism is never looked up,
since a laboratory can change it later. The first organism has no number when it came alone, without
antibiotics; each one after it has. An organism sent as a long text (OBX-2 `TX` or `FT`) has a
number only when an antibiogram in the same message names its test, since the lines of a letter are
numbered in the same way.

Later messages about such a culture:

| What comes | What happens |
|---|---|
| An antibiotic with the sub-ID of an organism that stands | It joins that organism |
| An antibiotic whose organism is not certain | It is not stored, and is listed as `organism-unclear` |
| A result under the sub-ID of an organism, whose order has another time (OBR-7) and which comes without that organism | It can be of another specimen, so it never joins that organism: it has a report of its own when its time is another one, and is listed as `organism-unclear` otherwise |
| An antibiotic the organism has already, under a sub-ID written in another way (`1a` and then `1b`) or from another device | It is not stored, and is listed as `organism-unclear`: it can be of a second isolate |
| A remark such as "ESBL positive" with the sub-ID of an organism | It joins that organism, with the antibiotics that come with it |
| Antibiotics with a sub-ID in one message, with several times of their own (OBX-14) | Each joins its organism, with a warning (`W`) at each OBX-14 that is not stored. When the organisms stand in two reports, since they came with two times, or a number has no `S`, `I` or `R`, the message is stored in part or refused, and what is not stored is listed as `organism-unclear`: the laboratory sends the results of each organism in a message of its own |
| Another organism, with or without antibiotics | It gets an event of its own |
| Another organism without antibiotics, after a first one that came alone, without antibiotics too | Both stand in the list of the report, and the second gives its number |
| Another organism, while an antibiotic stands in the report without a sub-ID, or was stored by a release before 0.0.48 | Refused (`AE`, `organism-unclear`): the antibiotic would read as one of both. The answer names the order (OBR), and the queue the composition. The laboratory sends the whole culture again under the same sub-IDs. When the old results had none, see [the culture that gets sub-IDs later](#a-culture-that-gets-sub-ids-later) |
| A corrected name (`C`) without the antibiotics | The name changes and the antibiotics stay. The event says that they were not sent again, and the queue lists it as `organism-renamed` |
| An organism taken back (`D`) without its antibiotics | It goes. The antibiotics stay, and each says that nobody knows its organism. The queue lists it as `organism-taken-back`. When the sub-ID comes back, it opens a new event |
| "No growth" without a sub-ID that was final, and then an organism | Both stand, and the queue lists it as `organism-beside-final`. One that was not final keeps the report partial until the laboratory takes it back |
| A culture without sub-IDs, and then one with them at another time (OBX-14, OBR-7), of the same tests | Both stand, with a warning (`W`) at each result, and the queue lists it as `organism-beside-earlier` with the earlier composition: the laboratory takes the earlier results back when the two are one: `D`, no sub-ID and the time they were sent with (OBX-14) |
| A culture that gets sub-IDs, while an earlier result that stands with no organism at another time is not sent again | The culture is stored and the earlier result still stands, with a warning (`W`) and an entry `organism-beside-earlier`: the laboratory says whether it holds |
| A correction of one result of a test that stands twice without a sub-ID | Not made, and listed as `organism-unclear` or `withdrawal-unclear`. A message that names each of them, or takes the whole culture back, is carried out |

What this does not do yet:

- **The time of an antibiotic (OBX-14) is not stored when it is not that of its organism.** An event
  has one time, that of the organism. The answer has a warning (`W`) at each such OBX-14 (#3701). An
  antibiotic that comes later, alone, joins its organism whatever its OBX-14 says, when its order has
  the same OBR-7 or none. With another OBR-7 it is a result of another specimen, in a report of its
  own.
- **A concentration (MIC) without an `S`, `I` or `R`** does not show the bridge that a result is an
  antibiotic. When a second organism comes in a message of its own with such numbers alone, they
  stand in the list of the report, without a warning. Ask the laboratory to send the
  interpretation, in OBX-5 or OBX-8.
- **A remark without a sub-ID beside one organism** stands with the report. It reads as one about
  each organism once a second comes.
- **What a comment of the bridge says of a missing organism stays**, also when the laboratory names
  it later in words.
- **A culture an earlier release stored** has no groups: see
  [the upgrade to 0.0.48](upgrades.md#cultures-that-are-still-running-0048).

An order that is no antibiogram and names one result of several as its parent is refused with an
`AE` and listed as `result-group-unstored`. So is a radiology report with an
impression and a description under each number, until such reports are stored as the
document they are (#3201).

#### A culture that gets sub-IDs later

Some laboratories number the organisms of a culture only once a second one grows. When a culture that
stands without sub-IDs comes again with them, the bridge writes it anew if the message leaves no doubt
which organism the old results are of. All of this has to hold:

- Every result of the report that stands comes again, with the same value, flag, reference range,
  method and comment (NTE).
- They all come under one sub-ID, and there is no second sub-ID under which they all come.
- The message says for certain which results belong to each organism, and it has an organism under
  the sub-ID 1. A message with a later organism alone never takes the place of the first one.
- No result it brings stands without a sub-ID in another report of the order. A culture without
  sub-IDs has a report for each time of its results (OBX-14), and an old antibiotic would stay there.

The old results then move into the event of that organism, with the status the message gives them,
and the other organism gets an event of its own. The version before keeps the culture as it was.

In every other case the message is refused (`AE`, `organism-unclear`) and the record stays as it is, so
a preliminary result still stands. That is so when one value differs, when a comment is new, when a Gram stain that stands
comes again without a sub-ID, or when the sub-IDs are letters. The laboratory then takes the old results
back (OBX-11 `D`, with the OBX-14 they were sent with) and sends the whole culture with sub-IDs, which can be in one message. HL7 v2.5.1
§7.5.5.1 says nothing of a culture that had no sub-IDs before: this is FerroBRIDGE's own design.

### Results of several lines

A text result can have many lines, as a microbiology or radiology report does.
HL7 v2 repeats OBX-5 for each line of a `TX`, and an `FT` holds commands such as
`\.br\` and ends a line at the separator `^`. The face writes them as one text with
line breaks, in the order of the message and with the empty lines. openEHR keeps
such a text in one `DV_TEXT`: a list of texts for it (`DV_PARAGRAPH`) is deprecated
(RM 1.1.0, Data Types §5.1.2). Indents and highlights carry no text and are left
out.

A `^` or `&` that the sender did not escape stays in a text, so
`No growth & see note` is kept whole. This also holds for a note (NTE-3) and for
the name of a code. A result of another type with a part that has no place, such
as a number of two parts, refuses the message at its OBX-5. The face also holds
every text it copies, of any field, against the words the sender wrote, and
refuses the message when one is missing.

OBX segments of the type `TX` or `FT` that follow one another and differ in
nothing but OBX-1 and OBX-5 are the lines of one text, and are stored as one
result with its empty lines. HL7 v2.5.1 §7.4.2.4 tells results of one test apart
by their sub-ID (OBX-4), so another sub-ID begins another text: `1, 1, 2, 2` is two
texts. With another status, a comment (NTE), or a number beside a word or two, each
line is stored as a result of its own, and the `AA` says so at its OBX-3. It says the
same of lines numbered in OBX-4 (`1, 2, 3`), which can be results of their own. Ask a
laboratory that numbers its lines so to give a whole text one OBX-4.

A file (`ED`) among the results, such as the report as a PDF, is stored with the
result it stands in, byte for byte. As FHIR it is the value of its Observation, in the
extension FHIR names for `Observation.value` of R5, with the `dataAbsentReason`
`unsupported` for a reader that does not know it. A PDF, RTF, HTML or plain text is
the `presentedForm` of the report as well, under the name of its test: the message
does not say whether it is the whole report or that of one test. An image is not.
A PDF below the last of several orders is in the report of that order alone.

When a result of the report changes or is taken back and the file stays, the file can
show the old value. Its title then begins with `OLDER THAN THE RESULTS (FerroBRIDGE)`, in the
record and as FHIR (`Attachment.title`), and the `AA` has a `W` at that result. A new file
(OBX-11 `C`) comes without it. If you build an application, show that title in the list and
where the file is open: nothing in the file itself says that it is older.
A file that is corrected alone gets a `W` that the results beside it stand as they were. A
change in the report of another order marks nothing.

FerroBRIDGE does not check that the bytes are of the type the sender names. An
application that shows a file does that in a sandbox, and never as HTML in a page of its
own.

In encoding `A` the sender has to escape each separator (`&` as `\T\`, `^` as `\S\`): a
file with a bare one is refused, since only a piece of it could be read. `Base64` needs no
escape. A file whose type, encoding or data cannot be read is
named at its OBX-5 and the other results are stored. Without `[state]` there is no failures
queue to list it, and the whole message is refused with `AE`. ED.2 and ED.3 have to name a
media type, or `media_types` in the source does it for them. The whole message has
to fit in `frame_limit`, and Base64 adds a third to the size of a file: the default of 1 MiB
holds a PDF of about 750 kB, and a larger message is answered `AR`. For scanned reports,
set `[hl7v2] frame_limit = "8MiB"`, which holds one of about 6 MB. FerroBRIDGE holds several
copies of a message while it stores it, and each open connection can keep a buffer of twice
the limit, so lower `max_connections` to about the number of your senders with it.

An OBX-5 that repeats a coded answer (`CE`, `CWE`) becomes one Observation with a
component for each answer, and the laboratory mapping FerroBRIDGE ships stores each
of them. With a mapping of your own that stores values and reads no
components, such a message is refused and nothing of it is stored.

### Results that are not final

A result is stored with the status its sender gives it (OBX-11, HL7 table 0085), and one
that is not final never reads as final. The terminology server says which FHIR status a code
is. The shipped laboratory mapping stores it with the result:

| OBX-11 | In FHIR | In the record (Result status) |
|---|---|---|
| `F` final, `V` final and confirmed | `final` | Final |
| `P` preliminary, `R` entered and not verified, `S` partial | `preliminary` | Partial: the data "may be incomplete or unverified" |
| `I` pending, without a value | `registered` | Registered, without a value |
| `C` corrected | `corrected` | Corrected |
| `A`, and `B` final with information added | `amended` | Amended |
| `X` cannot be obtained | `cancelled` | Cancelled |

- **One result that is not final holds back no final one.** A report of three final results
  and one that is not verified is stored whole.
- **The report is as final as its results.** When OBR-25 says `F` and a result of the report
  is not final, in the message or in the record, the report is stored as `partial`, and the
  sender is told. It becomes final with the message that makes its last open result final.
  A report that its sender calls preliminary stays so, also when each result in it is final,
  and one that was corrected stays corrected. The sender of an open result in such a
  report is told so (`W` at OBR-25 and that OBX-11).
- **A result in several OBX is as final as its parts.** When one part corrects (`C`) and
  another is not verified (`R`), the whole takes the place of the result it corrects and is
  not final, so its final value needs no `C`. A value that is not verified never takes the
  place of a whole with a verified part: it is refused as `result-already-final`.
  Nor does another value for a verified part, without `C`, also when that part is the only one
  with a value. Of several values, one final value in one part is that of the whole, so it is
  stored. When a verified part is not in it, the `AA` has a
  warning at that OBX-5, and the failures queue lists it as `verified-part-replaced`: the
  entry names the field and the message the part came in, and an earlier version of the
  composition holds its value.
- **The final result takes the place of the earlier one,** in a new version, as the next
  section says. A result that is not final never takes the place of a final one. The sender
  is told that the final result still stands (`W` at that OBX-11), also when the value is the
  same: when it does not hold, `C` with the value that holds replaces it.

No specification says how a receiver sets the status of a report over its results: this is
our own design.

### Corrected and withdrawn results

HL7 v2 corrects a result by sending it again (HL7 v2.5.1 §7.4.2.11, OBX-11). The
bridge finds the result it stored by four things of the message: the filler order
number (OBR-3) with who gave it, the test that was ordered (OBR-4), the result's own
test and sub-ID (OBX-3, OBX-4; the alternate code when OBX-3 has nothing else), and the device that measured it when it names one
(OBX-18). Of a test that was measured at several times, it takes the result of the
time the message names. A number without an assigning authority is the sender's own
(MSH-3 and MSH-4). It changes nothing in the record of another patient than the
message names. It keeps digests of all of these, never the number or a value. No
specification says how a receiver finds a result again: this is our own design.

| What arrives | What the bridge does |
|---|---|
| `C` or `A`: a correction | The result takes the place of the one it corrects, in a new version of the report with the change type amendment |
| `F` after a result that was not final (`P`, `R`, `S`, `I`) or could not be obtained (`X`) | The result takes its place, in a new version. The next two rows are the exceptions |
| `F` with a value and dated (MSH-7) before the `X` that stands | `AE`: the last word of the laboratory is that there is no result. When the value holds, send it with `C`. After a value that a correction took away, the older `F` is passed over and the `AA` names it |
| `F` without a value (OBX-5 empty or `""`) after `X` | The result stays Cancelled, and the `AA` says so at OBX-5. A comment (NTE) of the message is taken in when the record holds none, since it can say why there is no value |
| `F` with `""` in OBX-5, dated (MSH-7) before a value that is not final | Nothing is stored for that result: the newer value stands |
| `P`, `R`, `S` or `I` that deletes the value (OBX-5 `""`), after a value that is not final | The result stands without a value, with the status it has, in a new version. The version before keeps the value, and the `AA` says at OBX-5 that it no longer stands. A final value, or a result with a verified part, stays as it is, and the `AA` says so |
| `X` after a final result that has no value | The result becomes Cancelled, in a new version, also when it was corrected. The comment that stands stays with it, beside one that the message brings, and the `AA` says so |
| `X` with an empty OBX-5, after a value that is not final (`P`, `R` or `S`) | The result becomes Cancelled without a value, in a new version, with the comment that the message brings. The version before keeps the value, and the `AA` says at OBX-11 that it no longer stands. An older message (MSH-7) changes nothing |
| `X` with a number in OBX-5, whatever the record holds of the test, or nothing | `AE`, and nothing of the message is stored: a value and "no result" contradict each other |
| `X` with words in OBX-5 | The same as `X` with an empty OBX-5 and the words as a comment (NTE) |
| `X` after an `X` that an earlier release stored with its words as the value | The result stays Cancelled, in a new version without that value |
| `X` after a result that has a value and is final, corrected or verified in part, also when `X` brings a comment | `AE`: the value still stands. Send `C` with `""` in OBX-5 first, which takes the value away, and then `X` |
| `X` after `X` with another comment, reference range, flag or method | `AE`: send the comment that holds with `C` first, and then `X` |
| A result that says what the record holds already, or less | Nothing is stored, and the message is answered `AA`. A comment that stands stays |
| `F` after `F` with the same value and something new beside it, such as a first comment or another time of analysis | It is taken in, in a new version |
| `F` after `F` with the same value and now a time (OBX-14, OBR-7, SPM-17), where the first stated none | It is the same result. The time takes its place in a new version, which has no mark of a time that is not stated. The text below the table says when |
| `F` after `F` with the same value and another comment, reference range, flag or method | `AE`: these change what a reader makes of the value, so they take a correction |
| `F` from a second device (OBX-18) with the same value | A report of its own: two devices that agree are two results |
| `F` from a second device with another value | `AE`. Measured at another time (OBX-14, OBR-7) it is a result of its own, unless both messages give one specimen number (SPM-2): then it is `AE` as well |
| Two devices with a result of the same test (OBX-3, OBX-4) and time in one message | Two results that stand side by side, also when the record held the one of the first device alone |
| `C`, `A`, `X`, `D` or `W` that names its device, while two devices have a result of the test | It changes the result of that device alone |
| The same without a device, or with a third one | `AE`: nothing says which of the two it is about. The answer says in which field of which message each device with a value is named. A `D` or `W` with the value of one of them takes that one back |
| `C` from a second device, while the first alone has a result | It corrects that one: a rerun on another device |
| `X` from a second device, while the first alone has a value | `AE`: the value of the first stands. Leave the result of the second out |
| A new result of an order the record holds a report of | It joins that report, in a new version. On another specimen (SPM-2), at another time (OBX-14, OBR-7) or with another conclusion it becomes a report of its own |
| A result on another specimen or at another time than a preliminary one (`P`, `R`, `S`, `I`) | A report of its own. The preliminary one stays as it is, at its own time, until its final result comes |
| `F` after a final result, with another value | `AE`: the message does not say that it corrects the first. A final `""` is told the same: it deletes the value, which a `C` has to say |
| `F`, `V`, `B`, `C` or `A` without a value (OBX-5 empty), after a result with one | `AE`: an empty field does not say that the value is wrong, so it still stands. A line that is not verified (`R`) and has no value either, beside it for the same result, changes nothing of that |
| `C` or `A` that deletes the value (OBX-5 `""`) | The result stands without a value, in a new version, and the `AA` names it |
| `D` or `W` beside another line of the same test, such as `I` with "pending", `X` or `P` | The old value is taken out first, and the other line is held against what stands then. With `I` the test stands as Registered without a value. With `F` or `C` and a value it is a correction |
| `F` after a correction, with something new beside the same value | The new is taken in, and the result, its report and its status stay corrected |
| A message older (MSH-7) than the one that set the result | Nothing is stored for that result: the newer one holds, and the `AA` names the result. An older correction that says something else is refused with `AE`, and so is an older final result with another value when nobody corrected the one that stands |
| `C` that names another time than the result, and the same specimen or none | It corrects the time as well, when the message holds the whole report |
| `C` that names another specimen than the result, and not its time | `AE`: it may be about another measurement |
| `U`: a status that changes, without the result | `AE`, also with a value beside it |

**Two final results of one test can stand under one order number.** The bridge
compares a second `F` with the first only when nothing says that it is another
measurement, so a second `F` with another value is stored and not refused when:

- the second names another specimen (SPM-2) or conclusion than the first,
- the first message states no time and the second does (OBX-14, OBR-7, SPM-17), or
- both state a time, the times differ, and the messages do not name two devices
  (OBX-18) for one specimen number (SPM-2).

A laboratory that means to change the first value has to send a correction (OBX-11 `C`).

**A result that comes again with its time is one result.** The first message states no
time and the second does. Both have the same order, test and value, both are `F`, and they
do not name two specimens, devices or conclusions. A specimen, a device or a conclusion
that only one of the two names is no other. The report then takes the time when the second
message holds all of it: each result, specimen and conclusion that stands, with the
comments, ranges, flags and methods. The `AA` then carries a warning (`W`) at each of
these results that it was taken as the earlier one, and one at OBX-18 when the first
message named a device and the second names none: the new version names no device, and the
version before still does. When a message has the value at several
times, one takes the place of the report without a time and the others are reports of their
own. Three cases differ:

- **The stated time is more than 15 minutes later than the first message (MSH-7).** What was
  measured after a message cannot be in it, so this is another measurement and becomes a
  report of its own. A period counts by its end, and a date alone by its first moment in the
  zone the message is read in. A date alone that begins within a day of the first message
  can still be the day of that message, so the `AA` then has a warning that the value stands
  twice. The first message is the one that first told of the value, also when it came again
  since without a time. When the first message has no MSH-7, the bridge cannot tell,
  and takes the result as the earlier one, with the warning.
- **The second message leaves out a part of the first report and brings nothing new.** It is
  answered `AE` and the first report stays as it is, since nobody says the time of the rest:
  ask the laboratory for the whole report.
- **It leaves out a part and brings a result the first report does not have.** The new
  result must not be lost, so the message is stored as a report of its own. The same value
  then stands twice, and the `AA` has a warning at it: correct the record by hand when the
  two are one measurement.

A second measurement with the same value from before the first message cannot be told from
the first one sent again, so a laboratory that measures twice has to state the time of both.
When the warning says that a result was taken as the earlier one and it is another
measurement, send it under an order number of its own and correct the first with its own
time (OBX-11 `C`).

The other results of the report stay as they are, with their specimen and their time,
and the versions before stay readable in the CDR. A message that corrects one result
and does not name the specimen or the time changes neither. One that says something
else of the same specimen, such as another body site, counts as another specimen. One
that adds something to it is stored without that, and the `AA` carries an `ERR` that
says so.

A report that comes again is compared with the one that stands, composition with
composition. What is new is added in a new version. What says something else, such as
another ward (PV1-3), does not replace what stands: the `AA` then carries an `ERR` of
severity `W` that names each thing that was not stored. Three things belong to the
message alone and are not compared: its own number (MSH-10), the identifiers the
bridge gives its nodes, and a time the bridge filled in because the message gives none.

A remark on the order (the NTE lines below the OBR) is of the whole report. A message that
brings a part of the order, or a report that comes again, adds its remark to the ones that
stand, unless one has those lines. When it joins another, the `AA` has a warning at that OBR.
A message that has the whole order and changes it takes the place of the report: its remark is
then the only one, and the `AA` names the OBR when an earlier one went.

#### A message stored in part

A laboratory sends thirty results and one of them needs a person: a final value came again
with another one, or a test gives no result (OBX-11 `X`) and holds a number. The other
twenty-nine are stored, and that one is not.

**Read these entries of the failures queue every day.** The answer is `AA`, so a laboratory
that does not read the `ERR` takes a correction (`C`) or a withdrawal (`D`, `W`) in it as
made. It was not made: the old value still stands. The report calls it in dispute, and the
queue has the reason.

- **The sender** gets `AA` with a warning (`W`) at that OBX, before any other `ERR`. HL7
  v2.5.1 has one code for a whole message (§2.9.2.2). After an `AE` many senders send the
  message again or stop their queue, although a repeat would change nothing. The warning
  says that only a part of the message is stored, so it does not read as "all is stored".
- **The failures queue** lists the result under its reason code before the others are
  stored. When the queue cannot keep it, nothing is stored and the answer is `AR`. It names
  the message, the OBX and the reason, and no value: ask the laboratory for that. The same
  result in a later report counts one more try on the same entry.
- **The record** keeps what it held of that test. A result of several OBX is held back whole.
- **A test the record holds nothing of** stands by its name when the message alone shows what
  is wrong: `X` or `I` with a value, no status, OBX-11 `U`, a value or a code that cannot be
  stored, also when only the mapping finds that out (the warning and the entry then say its
  reason), or a time (OBX-14) that is none. It has no value, the status Registered and the
  comment "FerroBRIDGE: a result of this test arrived and was not stored. Ask the
  laboratory.", so the report is Partial. The right result takes its place without `C` and
  closes the entry.
- **A value in dispute** stands as the laboratory verified it. When the refused result says
  something else about it (another value, `X`, `""`, or a correction or withdrawal that was not
  made), the report is Partial and has the comment "FerroBRIDGE: the laboratory sent something
  else about Potassium, and it was not stored. What this report says of it may not hold. Ask the
  laboratory." When other results were held back with it, the comment says "Potassium and the
  results that belong to it". The same value with another comment, range or method is in the
  queue alone, and so is the same number with its unit in one of the two alone.
- **Over FHIR** the `DiagnosticReport` is `partial` and has the comment as an extension, and the
  `Observation` of that test has the same words as a `note`, also when it is read or found alone.
  Its status stays the one the laboratory gave.
- **The same number written otherwise** is the same value: 5.40 and 5.4. The unit has to be written
  the same or have the same UCUM code (`mmol/L^^UCUM`); nothing is converted and no unit is
  guessed. `5,4` is no number in HL7 v2, so it is a text and another value than 5.4. A result
  stored by an earlier release is compared as it was written. A unit that one of the two
  messages alone gives says nothing against the other ([above](#values-units-and-bounds)).
- **The dispute ends** when the laboratory corrects or withdraws the test in a later message, or
  sends the final result of one that was not final, or when a person dismisses the entry after
  asking. The comment goes in a new version of the report, and the entry closes after that one is
  stored. A report that somebody changed in the
  CDR by hand is not touched: an entry stays open, and says so, while the report still has the
  comment about its test. Another dispute of the same report keeps none open.
- **What is about the held result** is held back with it, so an antibiogram does not stand
  beside another organism of the record than the one its message names:
  - each order whose parent result (OBR-26) it is. An order that names another order of the
    message as its parent (OBR-29) is not about it;
  - the results that come after it in its group (OBX-4), when it is a code or a text. A number,
    and an answer to an antibiotic such as `S`, `I` or `R`, holds back nobody of its group. So a
    faulty potassium holds back no sodium when a laboratory writes the same OBX-4 on every
    result, and an antibiotic holds back no organism that comes before it;
  - when it is a code, or a text and the record holds something else of its test: the results
    of its order without an OBX-4, the whole order when it has no OBX-4 itself, and each order
    that names its order in OBR-29 and no parent result in OBR-26.

  The sender is told at each of them, and the queue has one entry that names them all. An
  antibiogram that comes in a later message than its organism is not held back
  (#3566).
- **A repeat** of the message gets the same warning. When the laboratory sends the whole
  report again with that result put right, the result is stored and the others stay as they
  are, once.

The message is still refused whole, with `AE`, when

- it has no other result, or each of them is refused;
- the fault is of the message: another patient's result, one test in two groups, a time
  that lies after the message, a time of an order or a specimen that is none, a report without a status, an order that is busy (`AR`);
- an order of it has no filler number (OBR-3), or a mapping of your own puts a result where
  the bridge does not find it again: the results that were stored would be stored once more
  with the next report;
- a mapping of your own stores no status, so a line without a value would read as final;
- the bridge keeps no failures queue, so nobody at the hospital would hear of the result.

A message that is refused whole because its results dispute what stands, such as `4.5 F` alone
over a verified 5.4, shows in the report as well, by the same rules as above. Nothing else of
the message is written. The queue then lists each of its results and not the message, so the
entry closes when the laboratory settles the test. The `ERR` of the `AE` says that the report is
marked. It leaves that out when the CDR did not answer or somebody changed the report by hand:
the entry is open then, and the same message sent again marks the report once the CDR answers. A
message that is refused for anything else marks no report, such as one for another patient, one
that cannot be read, or one that does not say which result it is about.

When a correction names another specimen or time than the report that stands, or the whole
report has to be replaced, all results of that report are held back, and those of the other
orders in the message are stored. Without the refused one they would read as results of
another measurement and stand twice.

No specification says what a receiver does with one result of several: this is our own
design.

**A correction that is not made is refused,** with `AE` or, beside other results, with the
warning above, and the failures queue lists it. The old value then still stands in the
record, so act on each of these:

| Reason | What to do |
|---|---|
| `result-already-final` | Ask the laboratory which result holds, and let it send a correction (OBX-11 `C`), or a second measurement under a number of its own. For a test that is now said to give no result (OBX-11 `X`) while a final value stands, let it first send `C` with `""` in OBX-5. The reason says so too when `X` comes with another comment than the record holds. A value dated before the `X` that stands is listed here as well, and so is an `X` of one device (OBX-18) while another one has the value: that value stands, and the laboratory sends the message without the `X` |
| `result-stands-twice` | A mapping of your own put the first result where the bridge does not find it again, so the same one of a later message stands beside it. The entry names both compositions. Take one out by hand and correct the mapping. A further repeat adds no entry |
| `result-not-found-again` | The result is stored, and your mapping puts it where the bridge does not find it again. Correct the mapping: a correction of this result will be refused |
| `result-absent-with-value` | The message says that the test gives no result (OBX-11 `X`) and has a number in OBX-5. The result is not stored. Ask the laboratory whether the number is the result, and let it send that with its own status, or `X` with an empty OBX-5 |
| `result-value-left-out` | The laboratory left the value out of a final or a corrected result. Ask it which value holds, and let it send that, or `""` in OBX-5 of a correction (OBX-11 `C`) to take the value away |
| `correction-older` | The correction is dated before the message that set the result. Ask the laboratory which value holds, and look at the clock and the time zone of the sender |
| `result-status-alone` | Let the laboratory send the result itself, with its final status |
| `correction-unnumbered` | The order has no filler number. Correct the record by hand, and ask the laboratory to fill OBR-3 |
| `correction-unclear` | The bridge cannot tell which result is meant, or somebody changed the composition in the CDR. Correct the record by hand |
| `correction-ambiguous` | The order number names several results of this test. When two devices (OBX-18) measured it, let the laboratory send the message with the device it is about. Otherwise correct the record by hand |
| `correction-other-patient` | The result is in the record of another patient than the message names, and the patient index does not say that the two are one person. Ask the laboratory whose it is. Nothing is changed in either record |
| `number-of-two-patients` | The patient index has two active patients under the number, as around the day on which it is handed on. Have the message sent again once the index names one of them. When both stay, correct the last day of the first one in the index, or merge the two when they are one patient. When the registration of the next one is parked (`pseudonym-refused`), retry it after the last day first |
| `number-names-another-record` | The message came again for an allergy that was missing. Its first part is in the record the patient number named then, and the number names another one now. Find out whom the message is about. When the patient index is wrong, correct it and send the same message again. When the first part is in the record of somebody else, [move it](undone-merge.md) to the right record first and send the same message again. When it is in the right record and the number was given to somebody else since, do not send the message again: take it off the error list of the sender, enter the allergy by hand in the record of the patient the message is about, and close the entry. A record the first one was merged into is no other one |
| `patient-with-two-records` | The patient was merged and the message changes something in both records. Ask the laboratory to send each order in a message of its own |
| `correction-original-gone` | The bridge no longer knows where the result is. Look for it in the record, and correct it by hand |
| `correction-other-collection` | The message names another specimen, collection time or conclusion than the report and cannot take the place of that whole report. When it corrects a part of the report, ask the laboratory for the whole report. When the report keeps a withdrawn result beside which somebody else wrote, move what they wrote to another place, take the withdrawn result out of the report by hand, and have the message sent again |
| `correction-other-measurement` | The message names another specimen than the result, and not its time. Ask the laboratory which result it corrects |
| `result-still-final` | The message calls a result not final of which the record holds a final one, and brings another result that needs the whole report. Let the laboratory send the first as `F`, or as `C` with the value that holds |
| `correction-original-unfound` | A mapping of your own puts the result where the bridge does not find it again. The first `AA` to its message had a warning that names every such result at its OBX. A final result with another value, or an `X`, for the same time and specimen is refused as a correction is. One that does not speak against the first is stored beside it, and the `AA` says that the test stands twice. When a correction that was stored is sent again, the warning names the first of them alone. Correct the record by hand. A result of another patient or another time is not held up, and once a corrected mapping stores the result again, that one can be corrected |
| `correction-in-part` | A mapping of your own gives the results of a report no node of their own, so one cannot be replaced. Correct the record by hand, or let the sender send the whole report |

A correction of a result that the bridge never stored is stored as a result, with
the status corrected. A result stored before this release is not found either, so
its correction stands beside it: find the earlier one in the record and correct it
in the CDR (#3073).

When the bridge stops after it stored a correction and before it noted where the result
stands, it refuses the next correction of that result. The same correction sent again
writes the missing note, but only when its MSH-7 is later than that of the message it
corrects. With the same MSH-7, or when one of the two messages has none, it is answered
`AA` and writes no note, so the next correction is still refused with `AE`: correct the
record by hand then.

**A withdrawn result (`D` or `W`)** says that a result sent before is to be deleted
or is wrong, for example because it was sent for the wrong patient. The bridge takes
it out of the record:

| What arrives | What the bridge does |
|---|---|
| `D` or `W` for one result of a report | A new version of the report without that result. The others stay, and the report has the status corrected |
| `D` or `W` for the last result of a report | The composition is deleted |
| `D` or `W` beside corrections or new results | All of it in one change |
| `D` or `W` with the same result as `F` or `C` in one message | The result is corrected |
| The same withdrawal again | Nothing changes, also when another result came since, and the answer is the same |
| The message that brought the result, again | Nothing is stored, and the `AA` says that the result was taken back |
| The withdrawn result in a message that is not dated (MSH-7) after the withdrawal | `AE`, as it may be the old one that comes late. A newer message stores it as a new result, and so does one of the same moment with another value |

**A result that somebody else changed in the record.** A client can change a result over FHIR, or
in the CDR itself, after the laboratory reported it. The laboratory stays the authority on its own
result, and nothing that the other one wrote goes without a word:

| The laboratory then sends | What happens |
|---|---|
| `F` or `C` with the number and unit that stand now, when that is what the other one changed | It is stored as the result of the laboratory, with its observer, and the answer is `AA`. When the other one also wrote something beside the value, such as a note, that stays as in the row of a new comment below, with its warning |
| `C` or `A`, whatever it says | It takes the place of the changed one, in a new version. The `AA` says so at the OBX with a warning, and the failures queue lists `changed-result-replaced` with the version that held the change |
| `F` as it was first reported, also by another observer (OBX-16) or with another time of analysis (OBX-19) | It says nothing new, so the changed result stays, also when only a comment, a flag, a range or a status was changed. The `AA` says so at the OBX with a warning, and the failures queue lists `changed-result-stands` once. When the result of the laboratory holds, it has to send it with `C` |
| `F` with the first value and a new comment, flag, range or method, or the unit it had left out | It is stored. When the other one changed the value, that of the laboratory takes its place with all that stood beside it. Otherwise the comment of the other one stays, and so do their flag and range where the message leaves these empty; what the message fills takes their place. The same holds for each later `F` with something new, until a correction takes the place of all of it. The `AA` says so, and the queue lists `changed-result-replaced` |
| `F` with a third value | `AE`, as for any final result |

An `AA` ends the matter for the sending system: nobody there sees a warning unless the interface engine
shows ERR segments of severity `W`. An `AE` stops it or puts it on its list of errors.

The entries `changed-result-stands` and `changed-result-unclear` close by themselves, once the laboratory
corrects the result or confirms the value that stands. A comment beside an unchanged value closes none, and an entry
about another result of the report stays open. It also stays open when the other one puts the value of the laboratory
back, or when the laboratory withdraws the result: close it by hand then.

Somebody can change the record while a message is being stored. A message changes only the version it was judged
on. When there is a newer one, the bridge judges it again, up to two times more, and the table above holds for what it then finds.
When the CDR stored a message and its answer was lost, the sender sends the message again, and the bridge then tells of the change
that stood before the first delivery.
When the record changed each time, the answer is `AE`, nothing of the message is stored, and the failures queue lists
`changed-while-stored`: look at what stands there, and let the sender send the message again. The same holds for
a message about a visit, which is not judged again. An allergy that somebody changed meanwhile stays as it is, with the rest of
the message stored, an `AE` and `allergy-not-changed` in the queue.

The bridge sees a change by holding the version that the laboratory last set against the one that stands.
It knows a confirmed value by its number and unit alone, with the unit written as in the record: a final
text or code that says what a client wrote is answered `AE`, and goes in with `C`.

Sometimes the bridge cannot tell whether somebody changed a result. It then finds the result no longer, or the
record of a merged patient moved after the laboratory reported it. What it does then is on the safe side:

| The laboratory then sends | What happens |
|---|---|
| `C` or `A` for a result that is not found | `AE` with `correction-unclear`, whatever the value |
| `C` or `A` for every result of the report | The report is stored in the place of the old one. The `AA` says so with a warning, and the queue lists `changed-result-unclear` |
| `F` as it was first reported | Nothing is put over what stands. The `AA` says so with a warning, and the queue lists `changed-result-unclear` once |

This is so in a report of several results that a client updated over FHIR through release 0.0.48, since such an
update took the `uid` by which the bridge finds each result. To find these reports before a correction comes, look
in the CDR for the compositions with a result (`CLUSTER.laboratory_test_analyte`) that has no `uid`:

```sql
SELECT DISTINCT e/ehr_id/value, c/uid/value
FROM EHR e CONTAINS COMPOSITION c CONTAINS CLUSTER r[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]
WHERE NOT EXISTS r/uid/value
```

The list also has reports that never came from the laboratory, such as those a client or another application
created: leave these out. It does not have a report a client took a result out of, nor one that moved with
a merged patient.

Let the laboratory send such a report again as a whole, with `C` for every result; from then on the bridge
finds its results. Many laboratories cannot send an unchanged result as `C`. Then correct the report by hand.

When the bridge stored the same result before and could not find it again, that earlier copy
still stands. The `AA` then says so at the OBX, and the failures queue lists its composition as
`withdrawn-copy-stands`: correct it by hand.

The versions before stay readable in the CDR. FHIR reads and searches no longer show the
result, and the next OMOP run takes its rows out, unless `[etl] deletions` is `report`: a
run then keeps the rows of a deleted composition. The `AA` says at the OBX that the result
is taken back, and the failures queue lists it once as `result-taken-back` with the place of
each OBX, so that a person can tell whoever acted on it.

A withdrawn result that somebody else changed in the record stays there as entered in error, without
its value and its flag and with the comments beside it: openEHR laboratory analyte result, result
status `at0022`. So does the last result of
a report in which somebody else wrote: such a report is never deleted. The version before still
holds all of it. The `AA` and the entry `result-taken-back` say so, since what the other one wrote
can rest on a result that does not hold. It stays there with its comments when the laboratory corrects
another result, sends the report again or sends a new result of the same test, which then stands beside
it. A query that lists the results of a report has to read the result status too: without it, such a
result looks like one without a value.

A withdrawal that is refused leaves the result as it stood, and its entry comes before all others in
Failures. To hear of it, turn on the event `withdrawal_refused` in the
[`notifications`](operator-api.md#settings-registers) register: one notice goes out for each such entry
while it is open. The entries are `draft-open`, `withdrawal-changed-since`, `withdrawal-unclear`,
`withdrawal-original-unfound`, `withdrawal-unnumbered`, `withdrawal-older`, `withdrawal-other-patient`
and `withdrawal-in-part`. The entry `marked-inactive` has no notice and no first place: nothing of that
composition is given out while it is marked. A withdrawal of everything in it goes through, and the
composition is deleted, unless somebody else changed the report before. A letter that its sender cancelled and that still stands has no notice.

A comment under the withdrawn result
(NTE), such as why it is wrong, is not stored, and the `AA` names its place.

The bridge takes back the result of the patient, the order, the test, the time and the
specimen the message names, and the device when it names one. A value in the message has to
be the one that stands. When one result is left by all the rest, words without a digit where a
number stands, such as `withdrawn`, count as no value, and a number that has its
unit in one of the two messages alone is compared as a number. When results of one test stand at several times, such as a glucose
curve, the message has to name the time of the result itself (OBX-14), or a value with its unit
that only one of them all has: the time of the order (OBR-7) is that of the first. A result for the wrong patient leaves the
record of the patient the message names, and the result of the right one stays, whether it
came before or after.

A withdrawal that is not made is refused with `AE`, nothing of the message is stored, and
**the result still stands**:

| Reason | What to do |
|---|---|
| `withdrawal-without-original` | The bridge knows no such result, for example because it was stored before the bridge kept its place. Look whether the record holds it, and correct it by hand. When the result still comes, it is stored, so let the laboratory take it back again |
| `withdrawal-unclear` | The time, the specimen, the device or the value is another than what stands, or several results fit. Let the laboratory send the withdrawal as it sent the result |
| `withdrawal-original-unfound` | The withdrawal can mean a result that a mapping of your own puts where the bridge does not find it again, so no other result is taken out for it, and it is not answered as done when another result was taken back before. The first `AA` to its message had a warning that names every such result at its OBX. Correct the record by hand, or let the laboratory send the withdrawal with the value and the time of the result it means |
| `withdrawal-changed-since` | Somebody else, or an earlier release of the bridge, changed the composition in the CDR, and the bridge cannot tell what of it is theirs, or its template has no place to say that a result is withdrawn. Take the result out by hand, or mark it as entered in error, and close the entry: the message need not be sent again. Leave the other results of the report. Delete the composition only when it holds no other result. A message that takes back several things and stores none deletes them one after another, so the reason can say that a part may be withdrawn already. Sent again, it finishes the rest |
| `awaits-a-decision` | A person has to decide first in whose record the composition belongs. Decide about it in the failures queue, then send the message again |
| `number-of-another-patient-now` | What the message changes came in under a patient number that is another patient's now. Nothing is stored. Look whose the visit or the report in the record is, and whom the message is about. The patient who has the number now: the sender uses a visit number or an order number of its own. The one who had it before: close the entry of the composition in the lane **Patient record** first, have the message sent again under the number they have now, and only then close this entry. When no such entry is there, correct the record by hand ([a number that was given to the next patient](undone-merge.md#a-number-that-was-given-to-the-next-patient)) |
| `draft-open` | Somebody is still writing in the composition. Send the message again when they are done. The message can withdraw a result that stands until then, so the entry comes before all others, as one that needs a decision |
| `marked-inactive` | Somebody marked the composition as no longer valid for use, and the message would store a new `complete` version, which makes it current again. Nothing is stored. When the composition holds after all, store its content as `complete` and send the message again. Else put right what the message corrects or takes back **before you close the entry**: take the result out in the record, or delete the composition in the CDR. Otherwise the wrong value is given out again when somebody makes the composition `complete` |
| `withdrawal-older` | The message is dated before the one that set the result. Ask the laboratory whether it holds |
| `withdrawal-other-patient` | The result is in the record of another patient. Ask the laboratory whose it is |
| `withdrawal-unnumbered` | The order has no filler number. Correct the record by hand |
| `withdrawal-in-part` | A mapping of your own gives the results no node of their own. Correct the record by hand |

A report that an earlier release corrected or completed counts as changed by somebody else,
since that release did not keep the version it wrote. A composition the bridge moved to the
record of another person after an undone merge counts as its own when the version it copied
did.

Check the failures queue for these reasons every day, since the sender's own screen
may not show the refusal.

#### Results of a merged patient

A patient into whom another was merged has [two records](configuration.md#after-a-merge).
The rules above hold for the reports in both, whichever of the two numbers the message
names:

| What arrives | Where it goes |
|---|---|
| A correction, a final result after a preliminary one, or anything else that changes a report | Into the record where the report stands, as a new version |
| A result the record holds already | Nowhere: `AA`, and nothing is stored |
| `F` after `F` with another value | Nowhere: `AE`, as without a merge |
| A result of a new order | Into the record of the current number |
| The same, and the current number has no record | With `ehr_policy = "create_on_first_write"` the bridge makes one. With `"existing"` it answers `AR` and says that the patient was merged: make the EHR in the CDR, and the sender sends the message again. The failures queue lists it as `patient-merged-without-record` |
| Changes to a report in each of the two records, in one message | Nowhere: `AE`, `patient-with-two-records` |

A new report in a message that also changes one that stands goes into the same record
as that one, since a message is stored as a whole. Once the merge is undone they are
two patients again, each with the reports in their own record, corrections included. What was stored
in the wrong one is [listed](undone-merge.md). Letters and vaccinations follow the
same rules.

### A batch file

A frame that opens with FHS or BHS is read as an HL7 batch file (HL7 v2
chapter 2 §2.10.3): an optional file header, one or more batches each with an
optional BHS and BTS around their messages, and an optional file trailer.
Each message is decoded, mapped and committed as if it had arrived alone, and
the face answers with one response batch that acknowledges every message, in
order (§2.10.3.2). The response carries an FHS and an FTS when the file did,
a BHS for each batch that had one, and a BTS for every batch whose BTS-1
counts the acknowledgments in it. Each response header swaps the sending and
receiving application and facility and echoes the file's FHS-11 or BHS-11 in
its FHS-12 or BHS-12.

A file whose segments stand outside that structure (a second FHS, a segment
before a batch's first MSH other than its BHS, anything after the FTS) is not
answered, since no header addresses an answer, and a warning names the
segment. A BTS-1 or FTS-1 count that disagrees with the file is logged as a
warning, and the messages are answered all the same. A message in the batch
that cannot be answered (no readable MSH) is left out of the response and
counted in the batch's log event as `unanswered`.

## What is logged

Each connection runs in an `mllp_connection` span naming the peer, with the
count of messages it answered (`messages`) and of messages refused for their
sender (`refused`), and each
message in an `hl7v2_message` span naming its MSH-10 and message type. One
event per message names the acknowledgment code and how many entries were
committed and skipped. With `log_outcomes` an `AE` or `AR` also logs, at debug
level, each outcome kind of the run with its count. No byte of a message, no
FHIR resource and no CDR error body reaches a log line; the `ERR` segments
travel only to the sender. A plain connection refused for its address, and
a plain message refused for its MSH-4, each log a warning naming the peer
address and nothing of the message.

The boot banner has an `hl7v2` line naming the address the listener binds and
the CDR and terminology hosts it reaches, and `/health/readiness` carries an
`hl7v2-listener` indicator that is down from the stop signal on.
`/health/info` lists every lane under `lanes`; the `hl7v2` lane carries its
`listen` address and `up`, whether the TLS listener accepts connections now
(both absent when no TLS listener runs),
`plain` with the plain listener's `listen` and `up` when one is
configured, and `sources_without_domains` when a source names no
`patient_domains`. Readiness carries an `hl7v2-plain-listener` indicator beside the
`hl7v2-listener` of the TLS one, each only while its listener is configured.
The senders are listed by `GET /operator/sources`. The
facade's `CapabilityStatement` adds one sentence to `implementation.description`
naming the HL7 v2 face as another inbound path under the same identity and
replay rules, only when the face is configured. On `SIGTERM`
the listener stops accepting, every message in flight is mapped, committed and
acknowledged, and the connection closes, within the same
`[server] shutdown_timeout` as the HTTP drain.

## Limits

- The claims that hold a message in flight live in one process, so point
  every sender of a feed at one replica. The identity map that recognises a
  resent message is shared through the state store.
- MLLP Release 2's commit acknowledgment is not spoken. A sender that asks for
  both acknowledgments of the enhanced mode gets the
  [commit acknowledgment](#a-commit-acknowledgment) alone.
- The allow list matches MSH-4, tied to the client certificate of the
  connection, or for a plain device to the network address it connects
  from; the sending application (MSH-3) is not checked.

## What a site needs before a message is stored

[Your first HL7 v2 message](../tutorials/first-hl7v2-message.md) shows the whole way on
one machine. These messages are stored with no mapping of your own. Their shipped sets run when
`[hl7v2]` is on and `[mappings]` names no set and no directory:

| Message | Set |
|---|---|
| A laboratory result (ORU^R01) | [`hl7v2-laboratory`](../evaluate/hl7v2-laboratory-mapping.md) |
| A new document (MDM^T02) | [`hl7v2-document`](../evaluate/hl7v2-document-mapping.md) |
| A vaccination (VXU^V04) | [`hl7v2-vaccination`](../evaluate/hl7v2-vaccination-mapping.md) |
| A visit (ADT) | [`hl7v2-visit`](../evaluate/hl7v2-visit-mapping.md) |
| [An allergy](#allergies) (AL1 or IAM in an ADT message) | `hl7v2-allergy`, which `annex-x` holds too |

1. Connect the CDR, the patient index and the terminology server, and turn the
   facade and the inbound intake on.
2. Get the templates of the sets into the CDR: set `[mappings] store_templates = true`,
   or let the administrator of the CDR load the files that
   `ferrobridge mapping templates --directory templates hl7v2-allergy hl7v2-document hl7v2-laboratory
   hl7v2-vaccination hl7v2-visit`
   writes.
3. Load the [value maps](#loading-the-value-maps).
4. Add the [sender](#the-senders) and leave its `profiles` empty. For an analyser, set
   its `origin` to `device` and name its `device_identifier_issuer`: its results name no
   clinician, so the device itself is the composer. Without the two, each of them is
   answered `AE`.
5. Run [`ferrobridge check`](configuration.md#checking-the-whole-set-up). It names
   what is still missing in any of these servers.
6. Send a message through the dry run (`POST /operator/hl7v2/transform`) and read
   the Bundle.

While the CDR lacks a template, a message that needs it is answered `AR` and nothing of it is
stored
([the shipped sets](configuration.md#mappings)).

When `[mappings]` names something, only what it names runs, so list
these sets beside your others. Leave `hl7v2-allergy` out when you name `annex-x`: they hold
the same mapping of an allergy, and the bridge does not start with both.

For other content, or in place of the shipped set, write a FHIRconnect context for
the resources you need over a template of yours, name its directory in `[mappings]
directory`, and claim its profile under `profiles` of the sender. A sender that names
a profile goes to your mapping alone and never to a shipped set as well.
