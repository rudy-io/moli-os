# Matter natif expérimental / Experimental native Matter (IP)

[Guide de revue et matrice de validation / Maintainer handoff](REVIEW.md).

**Matter IP testé sur pont Hue / Hue IP validation: [hardware report](HARDWARE.md).** Native Rust controller; no Matter Server
or Python service. The standard build has no BlueZ/BLE dependency. Devices are added **from the
interface, by their code, without a restart** (System → Add a device → A Matter device?): a device
already on the network (shared from another app) over IP, and a **new Thread device over the
Bluetooth of the screen** showing the page (Moli app on Android, or Chrome/Edge over https), which
only relays bytes while Moli runs the protocol and gives the device the border router's Thread
network; see [thread.md](thread.md).
Physical validation covers OnOff on the Hue bridge, and read-only electrical
measurement on one IKEA GRILLPLATS plug ([report](HARDWARE.md)): covers, lock and
thermostat ran on the virtual accessory, not on hardware.
The default release image exceeds the project's 25 MB budget. An optional compact
build is measured below that budget, at the cost of symbolized local backtraces; see
`docs/components/exploitation.md` and `docs/PERFORMANCE.md`.

```toml
[[driver]]
id = "matter"
kind = "matter"
[driver.options]
paa_roots = "/run/matter-trust/paa"
cd_roots = "/run/matter-trust/cd"
# udp_port = 5541 # Optional fixed listener; scope the host firewall accordingly.
```

Requires Rust 1.89 or newer (durable cross-process vault locking). The complete
default-feature application passes `cargo check --locked -p moli-os` on Rust 1.89.0;
this minimum-version check does not validate BLE hardware.
The corrected Matter library is included inside Moli at `vendor/matter-rust`.
Controller/codec and their sibling crates resolve through local paths. Building
Moli requires no personal fork or sibling checkout. Apache-2.0 license, upstream
origin, export boundaries and local adaptations are recorded in
[`MOLI-PROVENANCE.md`](../../vendor/matter-rust/MOLI-PROVENANCE.md).

Both directories must contain production attestation roots accepted by
`matter-controller::AttestationTrust::from_dirs`. Supply these explicitly and mount them
read-only in containers. Example/test roots are never selected automatically.
IPv6 and mDNS multicast must reach the device (normally host networking).

### Adding a device

From the interface: **System → Add a device → A Matter device?** Type the code (11 digits, or the
`MT:…` text of the QR code) and say whether the device is new (Thread, over Bluetooth) or already in
another app (open its sharing there: « Turn on pairing mode », « Share »). The code goes to the
running driver in memory (`POST /api/integrations/matter/pairings`, people at home only, see
`docs/components/api.md`): it is never written, never logged, and used once. The new node is
watched at once; nothing restarts. One pairing at a time; nothing is retried by itself. On a failure
whose outcome is unknown, inspect the device's fabric membership before trying again.

For a new Thread device, the screen that started the pairing relays the Bluetooth link (GATT writes
and indications, as base64) and Moli runs BTP (the vendored sans-IO `matter-ble` engine), PASE,
attestation, NOC installation, Thread provisioning, then CASE over IP through the border router
(`MatterController::commission_over_link`). The Thread dataset comes from the border router's REST
API (`otbr` option) or, once pasted in the page, from the vault (`thread_dataset`); no route ever
sends it back, and it is never logged. Only the `otbr` address of the configuration is queried,
never one coming from the page.

Validated on hardware: a new IKEA GRILLPLATS (Thread, firmware 1.4.6) added this way with Chrome,
then Brave, on Android (2026-12-05), and with the Moli Android app (2026-12-06; `moli-ble` module,
which relays GATT the same way). **Not yet validated on hardware: “already in another app”**
(sharing over the network); it is covered by tests only. No Bluetooth relay on iOS.

```toml
otbr = "192.168.1.x"                  # OpenThread border router API, port 8081 by default
```

The older path remains for scripted installs: feed a code through stdin with
`moli-os secrets set matter pairing_code` and restart; it is read once per driver run and consumed
**before** network commissioning, so a supervisor restart cannot silently repeat it. Never put a
code in TOML, shell arguments, logs or tickets.

**A device that never shows up for pairing.** Some Thread devices, shared from another
controller, open their commissioning window but their commissionable record (`_matterc._udp`
with `CM=1`/`2`) never reaches the LAN through the border router: mDNS discovery then fails
(`Driver/Discovery`) although the device would accept the code. A human can give the address
where it listens — its operational address (`_matter._tcp` AAAA record, port 5540) — and,
for a sleepy device, its pace (`SII`/`SAI` from the same record, in ms):

```toml
pairing_address = "[fd00::1]:5540"   # tried instead of mDNS for a device shared from another app
pairing_idle_ms = 5000                # SII; both or neither, and only with an address
pairing_active_ms = 2200              # SAI
```

Without the pace, PASE uses the spec defaults and gives up after about 5.6 s per message,
before a sleepy device wakes. Remove the options once the device is paired.

### Removing or re-pairing a device

From the interface: **System → Add a device → A Matter device? → Manage Matter devices**. Two
gestures, deliberately distinct:

- **Forget here** (`POST /api/integrations/matter/nodes/{node}/forget`) asks for the fresh house
  code, then drops this installation's record of the device and stops watching it. **Nothing is sent
  to the device**: it keeps the fabric and
  its other administrators. Values and room stay in the house's files; the device stops being
  driven. Re-pairing by code works only if the device is in commissioning mode: a device that still
  holds Moli's fabric must first be factory-reset by its manufacturer gesture.
- **Remove on the device** (`POST /api/integrations/matter/nodes/{node}/fabrics/{index}/remove`)
  sends `RemoveFabric` to the device. It is reserved to the owner, needs a fresh house code, and
  names the exact device, fabric and effect before confirming. Moli only offers a **stale fabric held
  marked with Matter's shared Moli/test vendor ID (`0xFFF1`): the fabric this controller is using
  right now is never offered, and other vendor IDs are never offered. That ID is also used by
  Matter test tools and is not unique to this installation; the confirmation warns the owner to
  inspect the fabric label before proceeding. The
  controller library re-checks the active fabric (`WouldRemoveSelf`) and fails closed when the
  device cannot report `CurrentFabricIndex`; there is no force override. After a confirmed removal
  the fabric table is read again.

**Effects to keep in mind.** A manufacturer factory reset erases *every* fabric on the device and
puts it back in pairing mode: it is the only clean way back when a device keeps a fabric Moli
cannot remove. Forgetting locally alone leaves the device paired to Moli (and to the other apps);
Moli simply no longer knows it. Removing one stale Moli fabric frees that administrator's slot but
does not reset the device. If the device is offline, the fabric list cannot be read and no removal
is offered; if the answer to a removal is uncertain, the page says so and re-reads the table — it
**never retries automatically**. No gesture ever wipes the vault, deletes anything on logout, or
shares a key or a pairing code.

The encrypted vault stores `controller_snapshot` (private fabric keys, hex encoded,
maximum decoded size 1 MiB). Back up the vault and master key together. Never copy this
snapshot between simultaneously running controllers. Without a writable vault the driver
fails closed. An empty fabric reports a clear waiting status and exposes no commands.

Descriptor DeviceTypeList (attribute 0) and ServerList (attribute 1) are read together.
Endpoint 0 and aggregator containers are excluded; child IDs use node ID plus endpoint.
Malformed `ServerList` entries, lists above the local bound, or incomplete metadata
abort that discovery cycle instead of publishing a partial device list.
Bridged NodeLabel is used as a display name when present and bounded; renaming
refreshes discovery without changing identity. Missing labels keep the generated name.
Rediscovery preserves surviving devices and compatible samples; only disappeared
endpoints are removed. Upsert prunes obsolete or incompatible point readings. Supported functions include OnOff, dimming/color, covers, thermostats, guarded locks,
sensor measurements and electrical metering (power, voltage, current, cumulative energy). On lights advertising Level Control with OnOff, setting
`brightness` while the lamp is off turns it on at that level (Matter
MoveToLevelWithOnOff). The exact capability gates and limitations are in
[COMPATIBILITY.md](COMPATIBILITY.md). BooleanState is contact only for device
type 0x0015 (true = closed), leak only for 0x0043 (true = water detected). Unknown or
contradictory contact/leak types are ignored. Known invalid/null sensor samples publish
Null to clear stale readings. Bridged endpoints (type 0x0013 or server 0x0039) remain
offline until Reachable (0x0039/0x0011) reports true as well as node connectivity;
reconnect invalidates that priming. Writes use the same endpoint availability gate.
Descriptor arrays over 128 servers or 32 types are rejected.

Primary references: [device types](https://github.com/project-chip/connectedhomeip/blob/master/src/app/zap-templates/zcl/data-model/chip/matter-devices.xml),
[contact polarity implementation](https://github.com/project-chip/connectedhomeip/blob/master/examples/contact-sensor-app/nxp/k32w0/main/AppTask.cpp),
[water leak example](https://project-chip.github.io/connectedhomeip-doc/examples/water-leak-detector-app/linux/README.html),
[Reachable definition](https://github.com/project-chip/connectedhomeip/blob/master/data_model/1.6/clusters/BridgedDeviceBasicInformationCluster.xml).
Fixtures are synthetic protocol descriptors, not captures or hardware validation.

There are at most 64 node workers, 128 endpoints per node and 128 queued updates.
Subscriptions mark devices offline during reconnect, retry failed discovery/subscription
after ten seconds, and rebuild after lag. Commands require a known online capability, validated input and a live caller deadline.
Invokes, explicitly timed lock operations and attribute writes carry that deadline
through queueing, reconnect and retransmissions; acknowledgements must be unambiguous
and match the expected path.
No optimistic state update is published. A node paired from the interface is enumerated at
once, without a restart.
After queueing an order, a deadline, controller shutdown or unusable acknowledgement
is reported as an unknown outcome and is never automatically replayed; inspect the
observed state before submitting another command. An explicit Matter status refusal
is definitive and also does not trigger follow-up retries.

FR : configurer explicitement les racines d'attestation de production, puis ajouter les appareils
depuis l'interface (Système → Ajouter un appareil → Matter), par leur code, sans redémarrer : un
appareil déjà dans une autre application par son code de partage, en IP ; un appareil Thread neuf
par le Bluetooth du téléphone (appli Moli) ou du navigateur qui affiche la page, qui ne fait que
relayer. Moli lui donne le réseau Thread du routeur de bordure (`otbr`). Le code n'est jamais écrit.
Le coffre chiffré conserve le tissu Matter ; un essai réel sur pont Hue (OnOff uniquement) est
documenté dans `HARDWARE.md` — stores, serrure et thermostat n’ont tourné que sur l’accessoire
virtuel — et l'appairage Thread par Bluetooth relayé reste à valider sur matériel.

Pour compléter les essais réels sans confondre résultats simulés et matériels,
utiliser la [matrice de validation communautaire](COMMUNITY-TESTS.md). Le seul
essai physique documenté dans cette contribution porte sur On/Off via un pont
Hue v2; les autres familles et Thread restent explicitement non validés sur
matériel.

### Bridges and bounded subscriptions

Subscription filters use endpoint wildcards and are deduplicated per
cluster/attribute. Reports retain concrete endpoint paths; dispatch accepts only
discovered endpoints and command planning still checks their own capabilities and
policies. This avoids repeating identical filters for every bridged endpoint.
A synthetic 100-endpoint regression checks this filter-count bound; it is not a
100-device hardware capacity claim. Distinct cluster/attribute count and the SDK's
bounded report buffering still limit very large or heterogeneous bridges.

The later Hue failure was localized with phase diagnostics: Descriptor and
capability reads succeeded, but 212 repeated subscription paths caused
`Transport/PayloadTooLarge`. Compacting them to 28 filters restored subscription
and live OnOff, with independent read-only observation and state restoration.
It was an application request-size defect, not evidence of bridge non-conformance
or a network-only failure. See [hardware evidence](HARDWARE.md).

### Host firewall and UDP listening port

`udp_port` is optional and defaults to `0` (an ephemeral port, preserving existing
behavior). Set a free fixed port, for example `udp_port = 5541`, when the host
firewall needs an explicit inbound rule. Allow UDP to that port only from the
intended Matter devices or trusted device network; IPv4/IPv6 and mDNS discovery
need rules appropriate to the deployment. Moli never changes the host firewall.

An established outgoing UDP flow can expire before the publisher's next report:
initial reads and commands may succeed while the first idle subscription report
and its MRP retries are blocked. Diagnose this using the firewall logs and the
negotiated reporting interval rather than lengthening timeouts or polling battery
devices. A fixed listener and a narrow inbound rule preserve unsolicited reports.
