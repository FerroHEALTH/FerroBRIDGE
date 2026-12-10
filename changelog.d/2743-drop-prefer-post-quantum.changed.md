- `ferrobridge-term` and `ferrobridge-hl7v2` no longer enable the rustls
  `prefer-post-quantum` feature, which has no effect from rustls 0.23.48 on,
  and require rustls 0.23.48 or newer. The key exchange order is unchanged:
  every rustls configuration the bridge builds names X25519MLKEM768 first,
  then X25519, P-256 and P-384.
