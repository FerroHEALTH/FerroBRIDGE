# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# The two parties FerroEHR reads a client's rights from, as its book writes them
# (Worked policy examples, A system client): with $party "agent" the AGENT that
# carries the client's id, with "role" the ROLE it performs, which holds one
# capability per operation in the arguments. A commit is a relayed act of a
# person or the registration of a system that signed in, at the one facility of
# the demo.

def text($value): {_type: "DV_TEXT", value: $value};
def code($code): {_type: "DV_CODED_TEXT", value: $code, defining_code: {_type: "CODE_PHRASE",
  terminology_id: {_type: "TERMINOLOGY_ID", value: "openehr_access"}, code_string: $code}};
def element($node; $name; $value): {_type: "ELEMENT", archetype_node_id: $node, name: $name, value: $value};
def tree($node; $name; $items): {_type: "ITEM_TREE", archetype_node_id: $node, name: text($name), items: $items};
def archetyped($archetype): {_type: "ARCHETYPED", archetype_id: {_type: "ARCHETYPE_ID", value: $archetype},
  template_id: {_type: "TEMPLATE_ID", value: ($archetype + ".0.0")}, rm_version: "1.1.0"};
def identity($identity; $tree; $element): [{_type: "PARTY_IDENTITY", archetype_node_id: $identity,
  name: text("Name"), details: tree($tree; "Items"; [element($element; text("Name"); text($client))])}];

def capability($operation; $origin): {_type: "CAPABILITY", archetype_node_id: "id6", name: text($operation),
  credentials: tree("id8"; "Grant";
    [element("id90"; text("Operation"); code($operation))]
    + if $operation == "commit_composition" then [
        element("id18"; code("origin"); code($origin)),
        if $origin == "relay" then element("id20"; code("professional_identifier_issuer"); text("urn:oid:2.999.8"))
          else element("id14"; code("device_identifier_issuer"); text($issuer)) end,
        {_type: "CLUSTER", archetype_node_id: "id10", name: code("facility"), items: [
          element("id11"; code("issuer"); text("urn:oid:2.999.7.1")),
          element("id12"; code("identifier"); text("EXAMPLE"))]}]
      else [] end)};

if $party == "agent" then
  "openEHR-DEMOGRAPHIC-AGENT.system.v1" as $archetype
  | {_type: "AGENT", archetype_node_id: $archetype, archetype_details: archetyped($archetype),
     name: text("System agent"),
     details: tree("id2"; "Identifiers"; [element("id3"; code("client_id");
       {_type: "DV_IDENTIFIER", issuer: $issuer, id: $client, type: "client_id"})]),
     identities: identity("id4"; "id5"; "id6")}
else
  "openEHR-DEMOGRAPHIC-ROLE.system_client.v1" as $archetype
  | {_type: "ROLE", archetype_node_id: $archetype, archetype_details: archetyped($archetype),
     name: text("System client"), identities: identity("id2"; "id3"; "id4"),
     performer: {_type: "PARTY_REF", namespace: "demographic", type: "AGENT",
       id: {_type: "HIER_OBJECT_ID", value: $agent}},
     capabilities: [$ARGS.positional[]
       | if . == "commit_composition" then capability(.; "relay", "device") else capability(.; null) end]}
end
