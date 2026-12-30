//! What the bridge answers, against recorded values.

#![expect(
    clippy::disallowed_methods,
    reason = "test helper reads fixture files directly"
)]

use attn_rt::files::here;
use attnd_bridge_transport::KeyKind;
use serde::Deserialize;

use super::hello::{Hello, Identity, build_refusal, greeting, instance_refusal};
use super::hostkey::{handed_over_key, host_key_order, read_or_make};
use super::output_frame::{decode, encode_output_event};
use super::output_path::{OutputPath, Sent};

#[derive(Deserialize)]
struct Values {
    paths: Vec<Path>,
    hellos: Vec<(String, String)>,
    refusals: Vec<Refused>,
    frames: Vec<String>,
    bad_frames: Vec<(String, String)>,
    host_keys: Vec<(String, String)>,
    keys: Vec<Key>,
}

#[derive(Deserialize)]
struct Path {
    events: Vec<String>,
    after: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Refused {
    home: Identity,
    outpost: Identity,
    instance: String,
    build: String,
}

#[derive(Deserialize)]
struct Key {
    pinned: String,
    handed_over: String,
    order: [String; 2],
    takes: String,
}

fn values() -> Values {
    serde_json::from_str(include_str!("../../testdata/bridge.json")).unwrap()
}

fn bytes(hex: &str) -> Vec<u8> {
    let digits = hex.as_bytes().chunks(2);
    let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
    digits.map(byte).collect()
}

#[test]
fn a_way_is_taken_for_as_fast_as_go_takes_it() {
    for (at, path) in values().paths.into_iter().enumerate() {
        let mut taken = OutputPath::default();
        let mut sent = [Sent::new(), Sent::new()];
        for (event, after) in path.events.iter().zip(&path.after) {
            let said = event.split(' ').map(|number| number.parse().unwrap());
            let said: Vec<i64> = said.collect();
            let [what, flow, n, now, outstanding] = said[..] else {
                panic!("{event}");
            };
            let flow = flow.unsigned_abs();
            let of = &mut sent[usize::from(flow == 1)];
            match what {
                0 => taken.sent(of, n, now),
                1 => taken.returned(flow, of, outstanding, n, now),
                _ => taken = OutputPath::default(),
            }
            assert_eq!(taken.told(), *after, "path {at} at {event:?}");
        }
    }
}

#[test]
fn a_hello_is_read_and_refused_as_go_does() {
    for (line, want) in values().hellos {
        let got = Hello::read(line.as_bytes()).map_or("unreadable".into(), |hello| {
            if let Err(err) = hello.check() {
                return format!("error: {err}");
            }
            let again = greeting(&hello.identity, &hello.host_key, hello.refused.as_ref());
            String::from_utf8(again.unwrap()).unwrap().trim_end().into()
        });
        assert_eq!(got, want, "{line}");
    }
    for refused in values().refusals {
        let said = |refusal: Option<super::Refusal>| {
            refusal.map_or(String::new(), |refusal| {
                format!("{}: {}", refusal.reason, refusal.detail)
            })
        };
        let Refused { home, outpost, .. } = &refused;
        assert_eq!(said(instance_refusal(home, outpost)), refused.instance);
        assert_eq!(said(build_refusal(home, outpost)), refused.build);
    }
}

#[test]
fn a_frame_of_gos_reads_and_is_written_again_the_same() {
    for frame in values().frames {
        let frame = bytes(&frame);
        let event = decode(frame[4], &frame[5..]).unwrap().unwrap();
        assert_eq!(encode_output_event(event).unwrap(), frame);
    }
    for (frame, want) in values().bad_frames {
        let frame = bytes(&frame);
        let read = decode(frame[4], &frame[5..]);
        match &want[..] {
            "unreadable" => assert!(read.is_err()),
            want if want.starts_with("error: ") => {
                assert_eq!(format!("error: {}", read.unwrap_err()), want);
            }
            _ => assert!(read.unwrap().is_none(), "{want}"),
        }
    }
}

#[test]
fn the_host_keys_that_go_wrote_are_read() {
    for (data, want) in values().host_keys {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        let (read, after) = here(|fs| {
            fs.write(&path, data.as_bytes(), 0o600).unwrap();
            let read = read_or_make(fs, &path).map(|keys| keys.ml_dsa);
            (read, fs.read(&path).unwrap())
        });
        let got = match read {
            Err(_) => "error".into(),
            Ok(_) if after != data.as_bytes() => {
                assert!(after.starts_with(data.as_bytes()));
                let again = here(|fs| read_or_make(fs, &path).unwrap().ml_dsa);
                assert_eq!(Ok(again), read);
                "made".into()
            }
            Ok(line) => line,
        };
        assert_eq!(got, want, "{data}");
    }
}

#[test]
fn a_pinned_key_is_followed_as_go_follows_it() {
    for key in values().keys {
        let named = |kind| match kind {
            KeyKind::MlDsa65 => "ssh-mldsa-65",
            KeyKind::Ed25519 => "ssh-ed25519",
        };
        assert_eq!(
            host_key_order(&key.pinned).map(named),
            key.order,
            "{}",
            key.pinned
        );
        let takes = handed_over_key(&key.pinned, &key.handed_over).unwrap_or_default();
        assert_eq!(takes, key.takes, "{} then {}", key.pinned, key.handed_over);
    }
}
