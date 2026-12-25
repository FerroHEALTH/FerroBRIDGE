<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Messages of an analyser in a practicum

Two HL7 v2.4 messages as an Abbott Afinion 2 sent them in a practicum, byte
for byte. The patients are made up: the numbers in PID-3 were typed for the
practicum and belong to nobody. The owner of the project gave the messages for
these tests on 2026-12-24.

They show the shape such a device sends. They are no statement that
FerroBRIDGE supports a device: it supports the protocol.

| File | Shape |
|---|---|
| `lipid-panel-bounds.hl7` | Six results as text, four of them below or above what the device measures |
| `acr-no-result.hl7` | Three results, one of them `---`: no result |
