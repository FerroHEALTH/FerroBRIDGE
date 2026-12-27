<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Post-quantum inventory

This page lists every cryptographic use in FerroBRIDGE (the bridge, the
operator console, the library crates and the release workflows), the
algorithm each uses, and whether it resists a cryptographically relevant
quantum computer. The machine-readable copy is
`conformance/post-quantum.tsv`, one row per use, with five tab-separated
columns: `use`, `algorithm`, `safe` (`yes` or `no`), `pq_standard` (the
standard that defines the post-quantum form, or `no standard yet`) and
`location`. Every change that adds, removes or changes a cryptographic use
updates the tsv in the same pull request, and
`scripts/checks/post-quantum.sh --update` rewrites the table below and the
README badge from it. CI fails when the table, the badge or a location
disagrees with the tsv.

## The sources

- **NIST IR 8547 (final):** ECDSA, EdDSA and RSA signatures (§4.1.1) and
  ECDH, DH and RSA key establishment (§4.1.2) are deprecated after 2030 and
  disallowed after 2035. Symmetric primitives with at least 128 bits of
  classical security, AES-128 and up, SHA-256 and HMAC-SHA-256 among them,
  stay (§4.1.3). FIPS 203, 204 and 205 define ML-KEM, ML-DSA and SLH-DSA.
- **The EU coordinated implementation roadmap (NIS Cooperation Group,
  v1.1):** a use case is high-risk when its confidentiality must hold for
  10 years or more, which health records need, and high-risk use cases
  complete the transition by 31.12.2030 (§4.2). After 2030 they use no
  quantum-vulnerable public-key mechanism stand-alone, and standardised
  hybrid solutions are recommended (§4.1).
- **RFC 10024:** the TLS 1.3 hybrid group X25519MLKEM768 (codepoint
  0x11EC), within the hybrid design of RFC 9954.
- **RFC 9964:** ML-DSA for JOSE and COSE (key type `AKP`), the
  post-quantum form of the JWS rows. **RFC 9881:** ML-DSA in X.509.
- **`draft-ietf-tls-mldsa-06`:** ML-DSA in the TLS 1.3 handshake, whose
  SignatureScheme code points `mldsa44`, `mldsa65` and `mldsa87` (0x0904 to
  0x0906) IANA's TLS registry already lists (read 2026-12-05). The draft is
  in the RFC Editor queue.

The count follows the FerroHEALTH family's one rule
([FerroHEALTH#229](https://github.com/FerroHEALTH/FerroHEALTH/issues/229)): a
use is `safe` only when it is so as installed. A use that may also run
classically as installed, by a default, by the operator's key or certificate
or by what the peer supports, has a second row that is not safe and says when
it applies, naming the setting where one decides.

A row is `safe` when every key it depends on is established or verified by
a post-quantum or hybrid mechanism, or when it is a symmetric primitive or
hash. A row is `no standard yet` when no published standard defines a
post-quantum form of its mechanism, or when a third party runs the
mechanism and offers none FerroBRIDGE could choose; its location ends with
the reason in parentheses. Such a row counts as not safe and stays out of
the README badge's fraction and colour. Every other row counts in the
fraction (for example `20/23`), safe or not. A row whose keys the
operator's certificates hold counts, so TLS certificate authentication
counts here as in every FerroHEALTH product (RFC 9881), once for an ML-DSA
certificate and once for any other.

The `no standard yet` rows, re-checked on 2026-12-01:

- **TLS 1.2 key exchange:** no post-quantum key exchange exists or will be
  specified for TLS 1.2; the TLS working group works on TLS 1.3 and later
  only (RFC 9851 §2). X25519MLKEM768 is a TLS 1.3 group (RFC 10024). The
  row stays for the peers that cannot speak TLS 1.3, which an operator
  serves by lowering a `min_version` to `"1.2"`.
- **Inbound webhook signatures, public key:** the Standard Webhooks
  specification defines `v1` (HMAC-SHA256), `v1a` and `v2a` (Ed25519) and no
  post-quantum scheme.
- **Release provenance and SBOM attestations:** the Sigstore algorithm
  registry lists ML-DSA-44, ML-DSA-65 and ML-DSA-87 as experimental and not
  operational within Sigstore.
- **crates.io publishing:** GitHub runs the OIDC issuer Trusted Publishing
  exchanges, and its discovery document lists only `RS256` as
  `id_token_signing_alg_values_supported` (checked 2026-12-01). ML-DSA for
  JOSE exists (RFC 9964), but GitHub does not offer it.

TLS certificate authentication and the outbound certificate
verification rows count, as in every FerroHEALTH product (RFC 9881 and the
TLS signature schemes above).

## What FerroBRIDGE does

Every TLS 1.3 session FerroBRIDGE takes part in offers X25519MLKEM768 first,
then X25519, P-256 and P-384 for a peer that lacks the hybrid group:

- The HTTP listeners of the bridge and the console, every outbound client
  built from an endpoint table (the CDR, the terminology server, the
  outbound FHIR server, the audit feed, the token issuers and their token
  endpoints, the OTLP export), the reference fetcher, the inbound recovery clients, the
  usage report client, the AMQP client, the MLLP listener and the
  PostgreSQL clients of the CDM and the state store take the provider of
  `ferrohealth-server` (`tls::provider`), which orders the groups so and
  offers in TLS 1.2 only the four suites RFC 9325 §4.2 recommends.
- The operator console's client of the bridge takes reqwest's own rustls
  configuration over the process default provider, which `run::Run` of
  `ferrohealth-server`, the console's run path, sets to that crate's
  provider before the job runs (`ferrohealth-server` 0.16.5).
- The notifier's two clients, the mail server's (`lettre`,
  `[notifications.smtp]`) and the webhook's (`reqwest`), take the same
  process default provider in the bridge.

The notifier's two clients set no TLS floor, so each accepts a server that
speaks only TLS 1.2, whose key exchange is classical. Every other TLS session
FerroBRIDGE configures is TLS 1.3 alone by default, as
`ferrohealth-server` configures its listeners and clients. The MLLP listener
(`[hl7v2.tls]`), the AMQP client (`[events]`), the reference fetcher
(`[facade.references]`), the inbound recovery clients (`[inbound]`), the
usage report client (`[usage_report]`) and the operator console's client of
the bridge (`[bridge]` of the console) each take a `min_version` key, and the PostgreSQL clients a `tls_min_version` key
in `[cdm]` and `[state]`, beside those tables' other `tls_` keys, each with
the semantics of the `ferrohealth-server` tables: `"1.3"` unless lowered to
`"1.2"` for a peer that cannot speak TLS 1.3, which RFC 9325 §3.1.1 allows.
Every one resolves the key through `ferrohealth-server`'s
`tls::protocol_versions`.

The tests hold this for the HTTP listener, the MLLP listener in the crate and
in the bridge, the CDR, terminology and outbound FHIR clients and the
PostgreSQL pool: each agrees on X25519MLKEM768 with a peer that offers it and
on P-384 with a peer that offers only classical groups. The server side of
a handshake picks the group: a rustls server from 0.23.49 on picks by
`NamedGroup::rank`, whatever order the client lists, a post-quantum group
first, then P-384, P-521 and X448, then X25519 and P-256, in TLS 1.2 as in
TLS 1.3. FerroBRIDGE's clients offer X25519MLKEM768 first, then X25519,
P-256 and P-384, so with a peer that lacks the hybrid the classical group
is the peer's choice, P-384 from a rustls peer, which is no weaker than
X25519. The stand-ins record each `ClientHello`, and the tests of the
clients hold that each offers X25519MLKEM768, X25519, P-256 and P-384 in
that order. For the MLLP
listener, the PostgreSQL pool, the AMQP client, the reference fetcher, the
inbound recovery clients and the console's client of the bridge the tests
also hold the floor: by default each agrees on TLS 1.3 with X25519MLKEM768
and refuses a peer that speaks only TLS 1.2, and with `min_version = "1.2"`
it reaches that peer. For the MLLP listener and the state store's
connection they also hold the suites: lowered to TLS 1.2, each refuses a
peer that offers only ChaCha20-Poly1305.

The key exchange protects what a session carries against an attacker who
records it now and decrypts it later, the risk the roadmap gives first
place.

A certificate authenticates in TLS 1.3 with ML-DSA-44, ML-DSA-65 or
ML-DSA-87 when the operator's certificate and key are ML-DSA, every rustls
configuration taking the `aws-lc-rs` provider, which signs and verifies the
three schemes. The tests hold this with material whose every key is
ML-DSA-65: the MLLP listener serves and names a sender over such a chain,
the HTTP listener presents such a certificate, the CDR client verifies such
a chain to the root its `trust_roots_without_revocation_file` names, and the
PostgreSQL pool reaches a server presenting one. A chain to a root of an
endpoint's table is verified by webpki on every operating system, and a
chain to a platform root by the platform's verifier. The bridge ships Linux
tarballs and images only (`.github/workflows/release.yml`), and on Linux
rustls-platform-verifier verifies with webpki over the same provider, which
verifies ML-DSA: a Linux test runs the CDR client in a child process whose
`SSL_CERT_FILE` names one ML-DSA-65 root, and it verifies the chain, while a
child trusting another root refuses it. The macOS verifier refuses ML-DSA
(FerroHEALTH/FerroSYS#470) and the Windows verifier is untested; neither is
a release target, so the row is safe on the release targets only.

Every JWS the bridge signs or verifies takes ML-DSA (RFC 9964) through
`ferrohealth-smart`, and none does so by default. An issuer's `algorithms` list
and that of `[auth.dpop]` hold RS256, RS384, PS256, PS384, ES256 and ES384
until the operator names `ML-DSA-44`, `ML-DSA-65` or `ML-DSA-87`, or sets
`[auth] post_quantum_only = true`, which admits ML-DSA alone in both. The
issuer's key set publishes the key as an `AKP` JWK. A `private_key_jwt` client signs
its assertions, and a `dpop_key_file` signs its DPoP proofs, with an ML-DSA
key its PEM file holds, each proof carrying the `AKP` public key in its
`jwk` header (RFC 9449 §4.2). The operator console accepts an ML-DSA ID
Token once `[oidc] algorithms` names the parameter set.

Three kinds of use stay classical:

- **What the peer or the operator's key decides.** A peer without
  X25519MLKEM768, a certificate or client key that is not ML-DSA, and the
  signature lists above at their defaults. Each has its own row.
- **TLS 1.2.** A listener or client whose `min_version` an operator lowers
  to `"1.2"` accepts TLS 1.2, whose key exchange is ECDHE, and so do the
  notifier's clients as installed.
- **Release signing.** crates.io Trusted Publishing and the Sigstore
  attestations use the keys GitHub and Sigstore issue, RS256 for the
  Trusted Publishing token and ECDSA P-256 for the attestations.

FHIR R4 defines `Attachment.hash` as SHA-1, which FerroBRIDGE writes as the
specification asks. Its row counts as safe against a quantum computer, since
Grover's algorithm halves a hash's preimage strength and no more; SHA-1's
collision weakness is classical.

## The inventory

<!-- inventory:begin -->
| Use | Algorithm | Safe | Post-quantum standard | Location |
|---|---|---|---|---|
| TLS 1.3 key exchange of the HTTP listeners of the bridge | X25519MLKEM768 with a client that offers it; with one that does not, the classical group rustls 0.23.49 ranks highest of those both sides support: P-384, then X25519 or P-256 | yes | RFC 10024 | `Cargo.toml (ferrohealth-server =0.16.5), app/ferrobridge-server/src/lib.rs (serve_until)` |
| TLS 1.3 key exchange of the MLLP listener | X25519MLKEM768 with a client that offers it; with one that does not, the classical group rustls 0.23.49 ranks highest of those both sides support: P-384, then X25519 or P-256 (the ferrohealth-server tls::provider); TLS 1.3 alone unless [hl7v2.tls] min_version lowers it | yes | RFC 10024 | `crates/ferrobridge-hl7v2/src/mllp/tls.rs, app/ferrobridge-server/src/hl7v2/authorities.rs` |
| TLS 1.3 key exchange of the CDR, terminology, outbound FHIR, audit feed, issuer and token endpoint clients, the reference fetcher, the inbound recovery clients, the usage report client and the OTLP export | X25519MLKEM768 offered first, then X25519, P-256 and P-384; a peer without the hybrid chooses among those, a rustls 0.23.49 server by its rank, P-384 first (TlsClient::platform_config) | yes | RFC 10024 | `app/ferrobridge-server/src/config/resolve/cdr.rs, app/ferrobridge-server/src/config/resolve/terminology.rs, app/ferrobridge-server/src/config/resolve/fhir_outbound.rs, app/ferrobridge-server/src/config/resolve/audit.rs, app/ferrobridge-server/src/config/resolve/auth.rs, app/ferrobridge-server/src/config/credentials.rs, crates/ferrobridge-term/src/client/mod.rs, app/ferrobridge-server/src/facade/references/mod.rs, app/ferrobridge-server/src/inbound/clients.rs, Cargo.toml (ferrohealth-usage-report =0.8.0), app/ferrobridge-server/src/lib.rs (ferrohealth-server telemetry, the OTLP export)` |
| TLS 1.3 key exchange of the PostgreSQL clients of the CDM and the state store, writer and pool | X25519MLKEM768 offered first, then X25519, P-256 and P-384; a server without the hybrid chooses among those, a rustls 0.23.49 server by its rank, P-384 first (the ferrohealth-server tls::provider); TLS 1.3 alone unless [cdm] or [state] tls_min_version lowers it | yes | RFC 10024 | `crates/omop-cdm/src/connection/mod.rs, crates/omop-cdm/src/connection/relay.rs, app/ferrobridge-server/src/config/credentials.rs` |
| TLS 1.3 key exchange of the console to bridge client | X25519MLKEM768 offered first, then X25519, P-256 and P-384; a peer without the hybrid chooses among those, a rustls 0.23.49 server by its rank, P-384 first (the ferrohealth-server tls::provider, which the console's boot installs as the process default reqwest reads); TLS 1.3 alone unless [bridge] min_version lowers it | yes | RFC 10024 | `app/ferrobridge-console/src/console.rs (install_tls_provider), app/ferrobridge-console/src/bridge.rs` |
| TLS 1.3 key exchange of the AMQP events client | X25519MLKEM768 offered first, then X25519, P-256 and P-384; a broker without the hybrid chooses among those, a rustls 0.23.49 server by its rank, P-384 first (the ferrohealth-server provider through TlsClient::client_config, handed to lapin's rustls connector); TLS 1.3 alone unless [events] min_version lowers it | yes | RFC 10024 | `app/ferrobridge-server/src/events/amqp.rs, app/ferrobridge-server/src/config/resolve/events.rs` |
| TLS 1.3 key exchange of the notifier's clients: the mail server ([notifications.smtp], STARTTLS or implicit TLS) and the webhook of the notifications register | X25519MLKEM768 offered first, then X25519, P-256 and P-384 (the ferrohealth-server tls::provider, the process default run::Run installs, which lettre and reqwest read) | yes | RFC 10024 | `app/ferrobridge-server/src/notify/send.rs, app/ferrobridge-server/src/notify/mod.rs, app/ferrobridge-server/src/lib.rs` |
| TLS 1.3 key exchange of every listener and client above with a peer that supports no X25519MLKEM768 | X25519, P-256 or P-384: the listener chooses by the rustls 0.23.49 rank, P-384 first, and a client takes what the server chooses | no | RFC 10024 | `Cargo.toml (ferrohealth-server tls::provider offers the classical groups after the hybrid, and no setting takes them out)` |
| TLS 1.2 key exchange, as installed on the notifier's clients (the mail server and the webhook), which set no floor, and elsewhere only where a min_version lowers it: the MLLP listener ([hl7v2.tls]), the PostgreSQL clients ([cdm] and [state] tls_min_version), the AMQP client ([events]), the reference fetcher ([facade.references]), the inbound recovery clients ([inbound]), the usage report client ([usage_report]), the console to bridge client (the console's [bridge]) and a listener or client of a ferrohealth-server table | ECDHE over X25519, P-256 or P-384, a listener choosing by the rustls 0.23.49 rank, P-384 first | no | no standard yet | `app/ferrobridge-server/src/notify/send.rs, app/ferrobridge-server/src/notify/mod.rs, crates/ferrobridge-hl7v2/src/mllp/tls.rs, app/ferrobridge-server/src/hl7v2/authorities.rs, crates/omop-cdm/src/connection/mod.rs, app/ferrobridge-server/src/events/amqp.rs, app/ferrobridge-server/src/facade/references/mod.rs, app/ferrobridge-server/src/inbound/clients.rs, app/ferrobridge-console/src/bridge.rs (RFC 9851 §2: TLS 1.2 gets no post-quantum key exchange; every other site defaults to TLS 1.3 alone, and a lowered floor offers only the four TLS 1.2 suites of RFC 9325 §4.2 where the ferrohealth-server provider serves it)` |
| TLS server and client certificate authentication by an ML-DSA certificate | ML-DSA-44, ML-DSA-65 or ML-DSA-87 in TLS 1.3 | yes | RFC 9881; draft-ietf-tls-mldsa-06 (IANA TLS SignatureScheme 0x0904 to 0x0906) | `crates/ferrobridge-hl7v2/src/mllp/tls.rs, app/ferrobridge-server/src/hl7v2/authorities.rs, crates/omop-cdm/src/connection/mod.rs, ferrohealth-server tls (the HTTP listeners)` |
| TLS server and client certificate authentication by any other certificate | ECDSA, RSA or Ed25519, as the operator's certificates hold: the bridge makes no certificate, and the keys and certificates of [server.tls], [hl7v2.tls] and each client_identity_file decide | no | RFC 9881; draft-ietf-tls-mldsa-06 (IANA TLS SignatureScheme 0x0904 to 0x0906) | `crates/ferrobridge-hl7v2/src/mllp/tls.rs, app/ferrobridge-server/src/hl7v2/authorities.rs, crates/omop-cdm/src/connection/mod.rs, ferrohealth-server tls (the HTTP listeners)` |
| Outbound TLS certificate verification of an ML-DSA chain to a root of trust_roots_file or trust_roots_without_revocation_file | ML-DSA-44, ML-DSA-65 or ML-DSA-87 in TLS 1.3, verified by webpki over the provider's algorithms on every operating system, the first file with a revocation check | yes | RFC 9881; draft-ietf-tls-mldsa-06 (IANA TLS SignatureScheme 0x0904 to 0x0906) | `app/ferrobridge-server/src/config/resolve/cdr.rs, crates/ferrobridge-term/src/client/mod.rs (ferrohealth-smart ServerTls over ferrohealth-server PlatformTls)` |
| Outbound TLS certificate verification of an ML-DSA chain to a platform root | ML-DSA-44, ML-DSA-65 or ML-DSA-87 chains in TLS 1.3 on the release targets: the bridge ships Linux tarballs and images only, and on Linux rustls-platform-verifier 0.7.1 verifies with webpki over the provider's algorithms, ML-DSA included; the macOS verifier refuses ML-DSA (FerroHEALTH/FerroSYS#470) and the Windows verifier is untested, neither a release target | yes | RFC 9881; draft-ietf-tls-mldsa-06 (IANA TLS SignatureScheme 0x0904 to 0x0906) | `app/ferrobridge-server/tests/it/post_quantum.rs (platform_root: on Linux the CDR client verifies an ML-DSA chain to the one root SSL_CERT_FILE names), .github/workflows/release.yml (Linux targets only), app/ferrobridge-server/src/config/resolve/cdr.rs, app/ferrobridge-server/src/config/resolve/terminology.rs (ferrobridge-server chooses the platform verifier by passing ferrohealth-smart ServerTls over ferrohealth-server PlatformTls; the published ferrobridge-term only takes its caller's TlsBuilder)` |
| Outbound TLS certificate verification of a chain with any other certificate, to either kind of root | ECDSA, RSA or Ed25519, as the peer's certificates hold: no setting refuses them | no | RFC 9881; draft-ietf-tls-mldsa-06 (IANA TLS SignatureScheme 0x0904 to 0x0906) | `app/ferrobridge-server/src/config/resolve/cdr.rs, app/ferrobridge-server/src/notify/send.rs, crates/ferrobridge-term/src/client/mod.rs` |
| TLS record protection | AES-128-GCM, AES-256-GCM, ChaCha20-Poly1305 | yes | NIST IR 8547 4.1.3 | `Cargo.toml (rustls aws_lc_rs)` |
| Access token verification at the facade and the operator API with [auth] post_quantum_only = true, or for an issuer whose algorithms list ML-DSA alone | ML-DSA-44, ML-DSA-65 or ML-DSA-87 from an AKP key of the issuer's key set | yes | RFC 9964 | `app/ferrobridge-server/src/smart.rs, app/ferrobridge-server/src/config/resolve/auth.rs` |
| Access token verification at the facade and the operator API as installed, with post_quantum_only off and an issuer's algorithms left at their default | RS256, RS384, PS256, PS384, ES256 and ES384 | no | RFC 9964 | `app/ferrobridge-server/src/smart.rs, app/ferrobridge-server/src/config/resolve/auth.rs` |
| Verification of a caller's DPoP proofs ([auth.dpop]) with [auth] post_quantum_only = true, or with algorithms that list ML-DSA alone | ML-DSA-44, ML-DSA-65 or ML-DSA-87, by the AKP key the proof carries | yes | RFC 9964 | `app/ferrobridge-server/src/smart.rs, app/ferrobridge-server/src/config/resolve/auth.rs` |
| Verification of a caller's DPoP proofs ([auth.dpop]) with post_quantum_only off and algorithms left at their default | RS256, RS384, PS256, PS384, ES256 and ES384 | no | RFC 9964 | `app/ferrobridge-server/src/smart.rs, app/ferrobridge-server/src/config/resolve/auth.rs` |
| Basic credentials of [[auth.basic.users]] | Argon2id PHC hashes | yes | NIST IR 8547 4.1.3 | `app/ferrobridge-server/src/config/resolve/auth.rs` |
| Client assertions (private_key_jwt) the bridge signs for its own tokens with an ML-DSA key | ML-DSA-44, ML-DSA-65 or ML-DSA-87, the parameter set of the key | yes | RFC 9964 | `app/ferrobridge-server/src/config/credentials.rs, app/ferrobridge-server/src/credentials.rs` |
| Client assertions (private_key_jwt) the bridge signs for its own tokens with any other key | RS256 to PS512, ES256, ES384 or EdDSA, as the key of private_key_file holds | no | RFC 9964 | `app/ferrobridge-server/src/config/credentials.rs, app/ferrobridge-server/src/credentials.rs` |
| DPoP proofs the bridge signs for its own tokens with an ML-DSA key | ML-DSA-44, ML-DSA-65 or ML-DSA-87, the parameter set of the key | yes | RFC 9964 | `app/ferrobridge-server/src/config/credentials.rs` |
| DPoP proofs the bridge signs for its own tokens with any other key | ES256 or ES384, as the key of dpop_key_file holds | no | RFC 9964 | `app/ferrobridge-server/src/config/credentials.rs` |
| ID token verification of the operator console's sign-in with [oidc] algorithms naming ML-DSA alone | ML-DSA-44, ML-DSA-65 or ML-DSA-87 from an AKP key of the provider's key set | yes | RFC 9964 | `ferrohealth-smart oidc, ferrohealth-session config, app/ferrobridge-console/src/config/mod.rs` |
| ID token verification of the operator console's sign-in as installed, with [oidc] algorithms unset | RS256 to PS512, ES256, ES384 or EdDSA | no | RFC 9964 | `ferrohealth-smart oidc, ferrohealth-session config, app/ferrobridge-console/src/config/mod.rs` |
| Client assertions (private_key_jwt) the operator console signs at the provider's token endpoint with an ML-DSA key | ML-DSA-44, ML-DSA-65 or ML-DSA-87, the parameter set of the key | yes | RFC 9964 | `ferrohealth-session config, app/ferrobridge-console/src/config/mod.rs` |
| Client assertions (private_key_jwt) the operator console signs at the provider's token endpoint with any other key | RS256 to PS512, ES256, ES384 or EdDSA, as the key of [oidc] private_key_file holds | no | RFC 9964 | `ferrohealth-session config, app/ferrobridge-console/src/config/mod.rs` |
| PKCE challenge of the operator console's sign-in | SHA-256 (S256) | yes | NIST IR 8547 4.1.3 | `ferrohealth-smart oidc, app/ferrobridge-console/src/sign_in.rs` |
| Sealing of the operator console's cookies | AES-256-GCM | yes | NIST IR 8547 4.1.3 | `app/ferrobridge-console/src/console.rs` |
| Inbound webhook signatures, HMAC | HMAC-SHA-256 or HMAC-SHA-512 (hmac, Standard Webhooks v1) | yes | NIST IR 8547 4.1.3 | `app/ferrobridge-server/src/inbound/verify.rs` |
| Inbound webhook signatures, public key | Ed25519 (Standard Webhooks v1a and v2a) | no | no standard yet | `app/ferrobridge-server/src/inbound/verify.rs` |
| State store sealing of stored bodies and lookup keys | AES-256-GCM, HMAC-SHA-256 | yes | NIST IR 8547 4.1.3 | `app/ferrobridge-server/src/store/seal.rs` |
| SMART Health Links payload encryption | JWE dir with A256GCM | yes | NIST IR 8547 4.1.3 | `app/ferrobridge-server/src/shl/seal.rs` |
| SMART Health Links passcodes | Argon2id | yes | NIST IR 8547 4.1.3 | `app/ferrobridge-server/src/shl/passcode.rs` |
| SMART Health Links manifest ids, handles and tokens at rest | SHA-256 | yes | NIST IR 8547 4.1.3 | `app/ferrobridge-server/src/shl/store.rs` |
| OMOP person pseudonyms | HMAC-SHA-256 | yes | NIST IR 8547 4.1.3 | `crates/omop-cdm/src/writer/pseudonym.rs` |
| Derived identifiers, search cursor fingerprints, event dedupe keys and mapping file digests | SHA-256 | yes | NIST IR 8547 4.1.3 | `crates/fhirconnect/src/engine/identity.rs, crates/fhirconnect/src/engine/seam/identity.rs, crates/ferrobridge-hl7v2/src/map/run/resource.rs, app/ferrobridge-server/src/facade/search/cursor.rs, app/ferrobridge-server/src/inbound/event.rs, app/ferrobridge-server/src/mappings/files.rs` |
| FHIR Attachment.hash of documents | SHA-1, as FHIR R4 Attachment.hash defines | yes | NIST IR 8547 4.1.3 | `crates/eehrxf/src/document/metadata.rs, crates/fhirconnect/src/engine/lens/encapsulated.rs` |
| crates.io publishing | Trusted Publishing (OIDC token from GitHub, RS256) | no | no standard yet | `.github/workflows/release.yml, .github/workflows/publish-crates.yml (GitHub runs the OIDC issuer and lists only RS256 in its id_token_signing_alg_values_supported, checked 2026-12-01)` |
| Release provenance and SBOM attestations of the tarballs and images | Sigstore (ECDSA P-256) | no | no standard yet | `.github/workflows/release-build.yml, .github/workflows/release-image.yml, .github/workflows/release-console.yml` |
<!-- inventory:end -->
