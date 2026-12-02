- A FHIR transaction Bundle reads each entry's `request`, as FHIR R4
  processes each entry "as if they were an individual interaction"
  (http.html §3.1.0.11): a `PUT [type]/[id]` entry updates that resource
  inside the Bundle's contribution, replacing its entry and keeping every
  other entry of the composition; a `PUT [type]?…` entry is a conditional
  update (§3.1.0.4.3); a `GET` entry is answered after the writes
  (§3.1.0.11.2); `DELETE`, `PATCH` and `HEAD` entries are refused with `405`;
  an entry with no `request` is refused with `400` (`bdl-3`), and so are two
  entries that update one resource. A `PUT` entry was mapped as a create
  keyed on the resource `id` and `meta.versionId` before. A transaction with
  no entry answers an empty `transaction-response`.
