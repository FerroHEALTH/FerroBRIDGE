- An address that the record calls "Temporary accommodation" in words, without the code, is given with the `use`
  `temp`. It read as a permanent address (#3515).
  This is a known problem of v0.0.45, solved.
- An update that takes the end out of the `period` of an address or a number, because it holds again, is refused with
  what to do, also when the program fills in the `use` `home`, and for a mobile number, whose `use` the bridge gives
  itself. It was answered `200` while the record kept the end, so the next reader saw an address that is over (#3515).
- When the record holds the same address twice, once ended and once current, an update that leaves out one of the two
  is refused with what to do. It could take out the current one (#3515).
