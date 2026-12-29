# Why this copy is here

This is zbus 5.15.0 as published on crates.io (MIT, see `LICENSE`), with one repair.

A message whose header held a field or a flag that zbus didn't know ended the connection to the
desktop's message bus (RUSTSEC-2026-0724). The D-Bus specification asks for both to be ignored.
The authors corrected it in 6.9.0, which the Tauri plugins that use zbus don't take yet.

What differs from the published package:

- `src/message/unknown_fields.rs` (new), called from `src/connection/socket/mod.rs`: unknown fields
  are taken out of a message as it arrives, before anything decodes them.
- `src/message/header.rs`: unknown flags are left out as the header is read.
- `tests/unknown_header_parts.rs` (new), and its entry in `Cargo.toml`.

`cargo audit` passes over a copy like this one, so it won't tell of anything found in zbus later:
look at https://rustsec.org/packages/zbus.html before each release.

To run its tests: `cargo test --features p2p --test unknown_header_parts` in this folder.

The copy can go, with the `[patch.crates-io]` entry in `desktop/dashboard/Cargo.toml`, once
`tauri-plugin-opener` and `tauri-plugin-single-instance` both use zbus 6.9.0 or later.
