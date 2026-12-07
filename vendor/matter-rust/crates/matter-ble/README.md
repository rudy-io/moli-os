# matter-ble (Moli export)

Sans-IO BTP (Bluetooth Transport Protocol) engine of
[`matter-rust`](https://github.com/phunapps/matter-rust): commissionable
advertisement parsing, the handshake request/response codec and `BtpSession`
(reassembly, segmentation, window and ack-timeout accounting). No I/O, no
async, no Bluetooth stack: you feed it bytes and it tells you what to send.

The upstream `central` feature (btleplug) is not vendored. In Moli the GATT
link is relayed by the phone or browser that shows the interface; see
`MOLI-PROVENANCE.md` at the root of this export.
