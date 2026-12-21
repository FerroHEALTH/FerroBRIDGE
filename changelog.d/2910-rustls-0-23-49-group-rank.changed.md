- FerroBRIDGE builds on rustls 0.23.49 (#2910). A rustls server from that
  release picks the key exchange group by its own rank, whatever order the
  client lists: a post-quantum group first, then P-384, then X25519 and
  P-256, in TLS 1.2 as in TLS 1.3. The listeners agree on X25519MLKEM768
  with every client that offers it, and on P-384 with a classical client
  that offers it. The clients still offer X25519MLKEM768 first, then X25519,
  P-256 and P-384, and agree on X25519MLKEM768 with every peer that supports
  it. With a classical peer the group is the peer's choice, P-384 from a
  rustls peer. The test stand-ins record the groups each `ClientHello`
  offers, and the client tests assert that order. `docs/post-quantum.md`
  states both.
