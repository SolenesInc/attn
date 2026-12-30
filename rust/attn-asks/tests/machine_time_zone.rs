//! A process of its own, because the answer comes from its environment.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use attn_asks::automation::machine_time_zone;
use attn_rt::files;

#[test]
fn the_machines_time_zone_is_named_as_the_zone_database_names_it() {
    for (set, want) in [
        ("Europe/Stockholm", "Europe/Stockholm"),
        (":America/Sao_Paulo", "America/Sao_Paulo"),
        ("/usr/share/zoneinfo/Asia/Kolkata", "Asia/Kolkata"),
        (
            "/usr/share/zoneinfo/America/Argentina/Salta",
            "America/Argentina/Salta",
        ),
        ("", "UTC"),
    ] {
        // SAFETY: no other thread of this process reads the environment.
        unsafe { std::env::set_var("TZ", set) };
        let zone = files::here(|fs| machine_time_zone(fs));
        assert_eq!(zone.as_deref(), Ok(want), "with TZ={set:?}");
    }
}
