- The inbound intake's `standard-webhooks` verifier follows Standard
  Webhooks 1.4.2, the release that publishes the `v2a` scheme (Ed25519 over
  the SHA-256 of `endpoint_id.msg_id.timestamp.payload`) and deprecates
  `v1a`; `v1`, `v1a` and `v2a` verify as before, and the documentation cites
  the release in place of a commit on the main branch.
- The end-to-end lane runs against FerroEHR 6.0.0-rc10, FerroSMART 0.12.2 and
  FerroTERM 0.6.1, and the CI tools move to shellcheck 0.12.0, hadolint
  2.16.1, cargo-deny 0.22.3, cargo-semver-checks 0.52.0, trivy 0.77.0 and
  Chrome for Testing 159.0.8154.59.
- `ferrobridge-fhirpath` converts quantities with the UCUM 2.3 essence, which
  adds eight units (`D`, the three Shore scales, `[Torr]`, `[UA]`,
  `[acr_ft]` and `[acr_i]`) and corrects the astronomical unit, the phot,
  the unified atomic mass unit and the electric and magnetic constants.
