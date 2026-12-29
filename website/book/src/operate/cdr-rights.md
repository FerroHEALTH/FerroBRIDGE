<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The rights FerroBRIDGE needs in the CDR

FerroBRIDGE signs in at the CDR as itself, with a client credentials token of
your authorization server. Give that client the rights of the lanes you use and
no other. openEHR does not say which rights a bridge needs: this list is
FerroBRIDGE's own, in the scopes of SMART on openEHR and the grants of FerroEHR.

<!-- toc -->

## The rights of each lane

The first column of rights is what the token carries. The second is what
FerroEHR itself grants the client, because a token's scope alone lets no system
write a record or query every record.

| Lane | Scopes of the token | Grants in FerroEHR |
|---|---|---|
| Every lane, to check that the CDR holds its templates | `system/template-*.r` | none |
| Every lane, when the bridge stores its templates itself (`[mappings] store_templates`) | `system/template-*.cr` | none |
| Patients over HL7 v2: find a record, open one | `system/template-*.r system/composition-*.cr` | `commit_composition` |
| Vaccinations over HL7 v2 | the same | `commit_composition` |
| Documents over HL7 v2, where a signed letter takes the place of the dictated one | `system/template-*.r system/composition-*.cru` | `commit_composition` |
| Results over HL7 v2, which later messages correct, complete or take back | `system/template-*.r system/composition-*.crud` | `commit_composition` |
| FHIR in, with `[mappings] store_templates` on | `system/template-*.cr system/composition-*.cr`, and the `u` of `composition-*` when a client updates (`PUT`) | `commit_composition` |
| A visit, which later messages change or cancel | `system/template-*.r system/composition-*.crud` | `commit_composition` |
| FHIR out: read and search | `system/template-*.r system/composition-*.r system/aql-*.s` | `query_system_wide` |
| The patient summary | `system/template-*.r system/composition-*.r system/aql-*.s` | `query_system_wide`; by a `Patient` id also `access_demographic` |
| Moving a composition [after an undone merge](undone-merge.md), which can change the copy as well | `system/template-*.r system/composition-*.crud system/aql-*.s` | `commit_composition`, `query_system_wide` |
| [Consent](../integrate/facade-consent.md) (`[facade.consent]`), with the token exchanged for the person who asks | `composition-*.cru` of that person: `patient/` for the patient, `user/` for a gate-keeper | none |

- **Patients.** In SMART on openEHR an EHR has no scope of its own. FerroEHR
  counts it under `composition-*`, and opening one is a write.
- **A change is `u` and a deletion is `d`,** also inside a CONTRIBUTION. FerroEHR asks both
  from 6.0.0-rc19 on, and answers `403` without them: give the bridge the rights of this
  table before you upgrade the CDR.
- **Every read of a composition** asks
  `GET /ehr/{ehr_id}/versioned_composition/{versioned_object_uid}/version` of
  ITS-REST 1.1.0, which says whether the version is finished. It falls under the `r`
  of `composition-*`. A CDR or a gateway that grants its routes one by one has to
  grant this one too, for every lane that reads: without it a read, the patient
  summary, the OMOP load and an outgoing event all fail.
- **Templates.** The bridge asks the CDR for its list of templates to tell
  whether it is ready, and reads the ones its mappings name when it starts. It
  writes the ones of its shipped sets only with `[mappings] store_templates`
  on, which needs the `c` of `template-*`. Leave the key off to load them
  yourself.
- **`commit_composition`** names the origin (`relay` for a message about what a
  person did, `device` for a device's own registration, and for [what names no
  clinician](hl7v2-face.md#a-result-that-names-no-clinician)) and each facility the
  bridge may write for. FerroEHR refuses a composition of any other facility.
  For FHIR in that is the identifier of `[facade.custodian]`; for HL7 v2 the
  facility the message names.
- **`query_system_wide`** lets the client query across all records. Leave it out
  when you use no lane that searches.

The family demo proves the rows of its working lanes: it runs with these rights
and no other. The demo's file
[`e2e/family/rights.tsv`](https://github.com/FerroHEALTH/FerroBRIDGE/blob/main/e2e/family/rights.tsv)
holds the list per lane, and a lane that starts to work proves its own row.

## At the authorization server

Register the bridge with `client_credentials`, the CDR's openEHR base among its
resources, its public key, and the scopes of your lanes. In FerroSMART:

```json
{
  "client_id": "ferrobridge",
  "client_name": "FerroBRIDGE",
  "token_endpoint_auth_method": "private_key_jwt",
  "jwks": { "keys": [{ "kty": "EC", "crv": "P-384", "kid": "ferrobridge", "use": "sig", "x": "…", "y": "…" }] },
  "scope": "system/template-*.r system/composition-*.crud",
  "resources": ["https://ehr.example.org/ferroehr/rest/openehr/v1"],
  "grant_types": ["client_credentials"]
}
```

## In FerroEHR

FerroEHR admits only the operations its configuration allows, so name the ones
of your lanes:

```toml
[authz.grants]
allowed = ["commit_composition", "query_system_wide"]
```

An administrator then writes two parties through the Demographic API: an `AGENT`
that carries the client's id, and a `ROLE` it performs that holds the grants.
FerroEHR's book shows both in full under *Worked policy examples, A system
client*. The demo writes the same two with
[`ferroehr-client.jq`](https://github.com/FerroHEALTH/FerroBRIDGE/blob/main/e2e/family/ferroehr-client.jq).

## In the bridge

```toml
[cdr.endpoint]
url = "https://ehr.example.org/ferroehr/rest/openehr/v1"

[cdr.endpoint.credentials.oauth]
issuer = "https://smart.example.org"
client_id = "ferrobridge"
client_auth = "private_key_jwt"
private_key_file = "/run/secrets/ferrobridge-client.pem"
kid = "ferrobridge"
resource = "https://ehr.example.org/ferroehr/rest/openehr/v1"
scope = "system/template-*.r system/composition-*.crud"
```

For a call a person makes, such as a patient's own summary, the bridge can use
that person's rights in place of its own
([Running behind FerroSMART](behind-ferrosmart.md#the-patient-summary-reads-ferroehr-as-the-patient)).
