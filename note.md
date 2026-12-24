# Main's check of the Rust links knows the phone's new `slugs` field

Nothing changes for a user. This repairs a check on main that broke when the phone learned to ask its home about seed slugs.

A recording holds how the Go daemon writes each message between a home and a phone, and the Rust daemon is checked against it. The new optional `slugs` field of `seed_lookup` was missing from that recording, so the check failed. The recording now has it. The Rust code already wrote the field the same way and did not need to change.
