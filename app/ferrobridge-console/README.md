<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# ferrobridge-console

The FerroBRIDGE Console, the bridge operator's console: a Laravel for Rust
app whose pages are React components drawn with FerroUI
(`@ferrohealth/ui`) in the FerroBRIDGE brand, in front of the bridge's
operator API.

Part of [FerroBRIDGE](https://ferrobridge.eu), a pure-Rust bridge between
openEHR and two interoperability targets: HL7 FHIR through the FHIRconnect
specification, and the OMOP Common Data Model through the OMOCL
specification. This crate is never published to crates.io.

The console keeps no clinical record and shows no clinical value. Operators
sign in at an OpenID Provider (authorization code with PKCE); the session
lives on the console's server behind an opaque cookie, and the console calls
the bridge with the operator's own token.

The binary serves the pages' bundle from `public/build/` and the root view
from `resources/views/` beside it. Build both, from this directory:

```sh
npm ci && npm run build
cargo build --release -p ferrobridge-console
```

The commands, the image and the configuration are the book's
[operator console page](https://ferrobridge.eu/docs/operate/operator-console.html).
