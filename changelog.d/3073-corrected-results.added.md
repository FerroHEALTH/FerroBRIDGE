- **A corrected laboratory result takes the place of the old one.** A result sent again
  with OBX-11 `C` or `A` becomes a new version of the report that holds the first one, with
  the change type amendment. The other results of the report stay as they are, and the
  version before stays readable. The bridge finds the result by the filler order number
  (OBR-3) with the test, and keeps only digests of them. A preliminary result is followed by
  its final one in the same way, a result that comes later joins the report of its order,
  and a result that says what the record holds already is not stored again. Two devices
  (OBX-18) that agree are two results. What a repeated report says beside its results and
  the record does not take in is named in the `ERR` of its `AA`. A correction the
  bridge cannot make for certain is refused, and the reason says that the old value still
  stands. **For a sender:** a final result sent again with another value and without `C` is
  now refused with `AE`, where it was stored beside the first. **At the upgrade:** when your
  CDR has its sign-in on, give the bridge the right to change a composition as well
  (`system/composition-*.crud`), or the CDR refuses a correction (#3073)
