- The CDR onward lane reads the `iss` and `sub` of the token the onward
  issuer returns through two typed claims, never the whole payload into a
  `serde_json::Value`, refuses a payload that is no JSON object, and refuses
  a payload segment longer than 16 KiB before it decodes it
  (`security/vex/serde-json.openvex.json`). Under serde_json 1.0.156 a
  hostile issuer could otherwise overflow the bridge's stack with a deeply
  nested payload (RUSTSEC-2026-0650).
