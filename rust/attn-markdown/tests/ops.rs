use attn_markdown::attndoc::{
    BlockOp, apply_ops, canonical_text, decode_ops_json, encode_ops_json, parse_strict,
    transform_ops,
};

const VECTORS: &str =
    include_str!("../../../internal/attndoc/testdata/golden/block_ot_vectors.json");

#[test]
fn shared_golden_block_ot_vectors() {
    let raw: serde_json::Value = serde_json::from_str(VECTORS).expect("parse vectors");
    for tc in raw["converge"].as_array().expect("converge array") {
        let name = tc["name"].as_str().unwrap();
        let base = parse_strict(tc["initial"].as_str().unwrap())
            .unwrap_or_else(|e| panic!("{name}: initial: {e}"));
        let client_ops = decode_ops_json(&tc["client_ops"].to_string()).unwrap();
        let server_ops = decode_ops_json(&tc["server_ops"].to_string()).unwrap();
        let client_first = tc["client_first"].as_bool().unwrap();
        let want = tc["want"].as_str().unwrap();

        let (after_server, committed_server) =
            apply_ops(&base, &server_ops).unwrap_or_else(|e| panic!("{name}: server: {e}"));
        let (after_client, committed_client) =
            apply_ops(&base, &client_ops).unwrap_or_else(|e| panic!("{name}: client_arm: {e}"));
        let committed_server = decode_ops_json(&encode_ops_json(&committed_server))
            .unwrap_or_else(|e| panic!("{name}: wire round-trip server: {e}"));
        let mut committed_client = decode_ops_json(&encode_ops_json(&committed_client))
            .unwrap_or_else(|e| panic!("{name}: wire round-trip client: {e}"));
        if tc["client_sends_no_old_text"] == true {
            for op in &mut committed_client {
                if let BlockOp::Replace { old_text, .. } = op {
                    *old_text = None;
                }
            }
        }
        let transformed_client = transform_ops(&committed_client, &committed_server, client_first);
        let (server_first_doc, _) = apply_ops(&after_server, &transformed_client)
            .unwrap_or_else(|e| panic!("{name}: client: {e}"));
        assert_eq!(
            canonical_text(&server_first_doc),
            want,
            "{name} (server-first)"
        );

        let transformed_server = transform_ops(&committed_server, &committed_client, !client_first);
        let (client_first_doc, _) = apply_ops(&after_client, &transformed_server)
            .unwrap_or_else(|e| panic!("{name}: server_arm: {e}"));
        assert_eq!(
            canonical_text(&client_first_doc),
            want,
            "{name} (client-first TP1)"
        );
    }

    for tc in raw["rejected"].as_array().expect("rejected array") {
        let name = tc["name"].as_str().unwrap();
        let base = parse_strict(tc["initial"].as_str().unwrap()).unwrap();
        let ops = decode_ops_json(&tc["ops"].to_string()).unwrap();
        let err = apply_ops(&base, &ops).expect_err(name).to_string();
        let want = tc["error_contains"].as_str().unwrap().to_lowercase();
        assert!(
            err.to_lowercase().contains(&want),
            "{name}: got {err:?}, want {want:?}"
        );
    }
}
