- The facade and the operations lane share one cache of the
  terminology server's `$translate` and `$lookup` answers across requests,
  bounded by `[terminology.cache] max_entries` (default 10000, least recently
  used out first) and `max_ttl` (default 5 minutes, `0s` turns it off). An
  answer is kept only when the server sent it with a `2xx` status and no
  `no-store`, `no-cache` or `private`, and only while the freshness the
  server stated holds (RFC 9111 §4.2), never past `max_ttl`. The usage report
  counts `terminology_cache_hits` and `terminology_cache_misses`.
- `ferrobridge-term` 0.28.0 reads the freshness of each answer from its
  caching headers: `Client::translate_fresh`, `Client::lookup_fresh` and
  `Client::batch_fresh` return the answer with a `freshness::Freshness`, and
  `Freshness::read` reads one from a status and headers. `eehrxf` 0.56.0
  and `ferrobridge-validator` 0.29.0 move to it.
