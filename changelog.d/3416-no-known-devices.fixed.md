- **"No known devices" is no longer stored as a device, nor "no known allergies" as a
  problem.** A FHIR write of a `DeviceUseStatement` whose `Device` says that there is none, or
  that nothing is known (SNOMED CT 787483001, `no-known-devices` and `no-device-info` of the
  IPS), is refused with `422`, and the answer says that this is a statement of none. So is a
  `Condition` with a code that says there is no allergy, such as the retired 160244002.
