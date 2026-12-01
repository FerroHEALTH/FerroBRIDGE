- The facade fetches the references of one level concurrently, at most
  eight at a time, in place of one after another, and reads a remote body
  up to 4 MiB: a `Content-Length` past the limit, or a body that runs past
  it while it is read, refuses the request that reads the reference with a
  `502` naming the limit.
