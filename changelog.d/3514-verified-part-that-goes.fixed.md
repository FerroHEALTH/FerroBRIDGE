- A result in parts with a verified one (OBX-11 `F`), then one final value for the whole that leaves
  the verified part out: the value is stored as before, and the laboratory now gets a warning at
  that OBX-5. The failures queue lists it as `verified-part-replaced` and names the field and the
  message the part came in. A final result without a value no longer takes a verified part away:
  it is refused as `result-already-final`.
