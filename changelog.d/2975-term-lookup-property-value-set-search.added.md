- `ferrobridge-term` 0.39.0: `Client::lookup_properties` names the properties a
  `CodeSystem/$lookup` answers (`property`, such as `parent` and `child`), and
  `Client::value_sets` lists a server's value sets a page at a time, narrowed by
  `title` or `url`, with `Client::value_sets_at` for the next page. This breaks
  the API: a `Request::Lookup` you write field by field now takes `properties`,
  and an empty list asks what it asked before.
