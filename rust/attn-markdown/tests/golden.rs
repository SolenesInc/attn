use std::path::PathBuf;

use attn_markdown::attndoc::{
    FallbackReason, ParseOutcome, canonical_text, parse_strict, parse_tolerant,
};

#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn read_golden(name: &str) -> String {
    let path = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../internal/attndoc/testdata/golden")
    .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

#[test]
fn shared_golden_corpus_round_trips_canonical_and_unknowns() {
    for file in ["full.attndoc", "unknowns.attndoc"] {
        let raw = read_golden(file);
        let doc = parse_strict(&raw).unwrap_or_else(|e| panic!("parse_strict({file}): {e}"));
        assert_eq!(canonical_text(&doc), raw, "{file}");
    }
}

#[test]
fn shared_golden_duplicate_ids_and_raw_fallbacks() {
    let dup_raw = read_golden("duplicate_ids.attndoc");
    assert!(parse_strict(&dup_raw).is_err());
    match parse_tolerant(&dup_raw) {
        ParseOutcome::Parsed { doc, repaired_ids } => {
            assert_eq!(repaired_ids.len(), 4);
            assert_eq!(
                canonical_text(&doc),
                read_golden("duplicate_ids.repaired.attndoc")
            );
        }
        ParseOutcome::RawFallback { reason, detail } => {
            panic!("unexpected raw fallback: {reason:?} {detail}");
        }
    }

    for (file, want) in [
        ("malformed_json.attndoc", FallbackReason::InvalidJson),
        ("conflict_markers.attndoc", FallbackReason::ConflictMarkers),
        (
            "unsupported_version.attndoc",
            FallbackReason::UnsupportedVersion,
        ),
    ] {
        match parse_tolerant(&read_golden(file)) {
            ParseOutcome::RawFallback { reason, .. } => assert_eq!(reason, want, "{file}"),
            ParseOutcome::Parsed { .. } => panic!("{file} parsed unexpectedly"),
        }
    }

    #[derive(serde::Deserialize)]
    struct InvalidCase {
        name: String,
        raw: String,
        reason: String,
    }
    #[derive(serde::Deserialize)]
    struct CanonicalCase {
        name: String,
        raw: String,
        want: String,
    }
    #[derive(serde::Deserialize)]
    struct ParityCases {
        invalid: Vec<InvalidCase>,
        canonical: Vec<CanonicalCase>,
    }
    let parity: ParityCases =
        serde_json::from_str(&read_golden("parity_cases.json")).expect("parse parity_cases.json");
    for tc in parity.invalid {
        let want = match tc.reason.as_str() {
            "invalid_json" => FallbackReason::InvalidJson,
            "conflict_markers" => FallbackReason::ConflictMarkers,
            "unsupported_version" => FallbackReason::UnsupportedVersion,
            other => panic!("unknown fallback reason {other}"),
        };
        match parse_tolerant(&tc.raw) {
            ParseOutcome::RawFallback { reason, .. } => {
                assert_eq!(reason, want, "{}", tc.name)
            }
            ParseOutcome::Parsed { .. } => panic!("{} parsed unexpectedly", tc.name),
        }
    }
    for tc in parity.canonical {
        let doc =
            parse_strict(&tc.raw).unwrap_or_else(|e| panic!("parse_strict({}): {e}", tc.name));
        assert_eq!(canonical_text(&doc), tc.want, "{}", tc.name);
    }
}
