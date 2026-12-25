pub(crate) use attn_markdown::attndoc::{
    BlockOp, JoinOp, apply_ops, decode_ops_json, encode_ops_json, transform_ops,
};

use super::{Block, Doc};

pub(crate) fn diff_doc_for_rebase(base: &Doc, snapshot: &Doc) -> Vec<BlockOp> {
    let mut ops = Vec::new();
    let mut base_blocks = Vec::new();
    collect_blocks(&base.blocks, &mut base_blocks);
    for blk in base_blocks {
        match snapshot.block(&blk.id) {
            Some(next) => {
                let old_text = blk.plain_text();
                let new_text = next.plain_text();
                if old_text != new_text {
                    let words = crate::notebook::live::word_changes(&old_text, &new_text);
                    for sp in attn_livedoc::in_turn(words) {
                        ops.push(BlockOp::Splice {
                            block_id: blk.id.clone(),
                            at: sp.at,
                            del: sp.del,
                            ins: sp.ins,
                        });
                    }
                }
            }
            None => {
                ops.push(BlockOp::Delete {
                    block_id: blk.id.clone(),
                    parent_id: String::new(),
                    index: 0,
                    deleted_ids: vec![blk.id.clone()],
                    split_off: Vec::new(),
                });
            }
        }
    }
    ops
}

fn collect_blocks<'a>(blocks: &'a [Block], out: &mut Vec<&'a Block>) {
    for b in blocks {
        out.push(b);
        collect_blocks(&b.kids, out);
    }
}

#[cfg(test)]
mod tests {

    use attn_markdown::attndoc::{canonical_text, parse_strict};

    use super::*;
    use crate::attndoc::Run;

    #[test]
    fn remote_replace_on_same_block_preserves_multi_op_local_typing() {
        use super::super::session::{BlockOtSession, OnOpsOutcome};
        use attn_protocol::DocBlockOpsMessage;

        let base = parse_strict(
            "{\"v\":1,\"blocks\":[\n  {\"id\":\"b1\",\"t\":\"p\",\"c\":[\"Hello world\"]}\n]}\n",
        )
        .unwrap();
        let mut session = BlockOtSession::detached(base.clone());
        let mut view =
            session.adopt_snapshot("bd-1".into(), "c-1".into(), 0, base.clone(), None, None);

        let local_batch_1 = vec![BlockOp::Splice {
            block_id: "b1".into(),
            at: 11,
            del: 0,
            ins: " A".into(),
        }];
        let local_batch_2 = vec![BlockOp::Splice {
            block_id: "b1".into(),
            at: 13,
            del: 0,
            ins: "B!".into(),
        }];
        view = apply_ops(&view, &local_batch_1).unwrap().0;
        session.push_ops(local_batch_1);
        let in_flight = session.next_message().expect("first op in flight");

        view = apply_ops(&view, &local_batch_2).unwrap().0;
        session.push_ops(local_batch_2);

        let remote_replace = vec![BlockOp::Replace {
            block_id: "b1".into(),
            block: Block {
                id: "b1".into(),
                t: "h2".into(),
                attrs: Default::default(),
                c: vec![Run {
                    text: "Say: Hello world".into(),
                    marks: Vec::new(),
                }],
                kids: Default::default(),
                extra: Default::default(),
            },
            deleted_ids: Vec::new(),
            old_text: None,
        }];
        let (server_after_replace, committed_replace) = apply_ops(&base, &remote_replace).unwrap();
        let remote_msg = DocBlockOpsMessage {
            doc: "bd-1".into(),
            client: "c-1".into(),
            rev: 1,
            op_id: "remote-replace-1".into(),
            ops_json: encode_ops_json(&committed_replace),
            ..DocBlockOpsMessage::new()
        };

        match session.on_ops(&remote_msg) {
            OnOpsOutcome::Remote { apply_to_view, .. } => {
                view = apply_ops(&view, &apply_to_view).unwrap().0;
            }
            _ => panic!("expected Remote outcome for concurrent replace"),
        }
        assert_eq!(view.blocks[0].t, "h2");
        assert_eq!(view.blocks[0].plain_text(), "Say: Hello world AB!");

        let in_flight_ops = decode_ops_json(&in_flight.ops_json).unwrap();
        let rebased_on_server = transform_ops(&in_flight_ops, &committed_replace, false);
        let (server_after_1, committed_1) =
            apply_ops(&server_after_replace, &rebased_on_server).unwrap();
        match session.on_ops(&DocBlockOpsMessage {
            doc: "bd-1".into(),
            client: "c-1".into(),
            rev: 2,
            op_id: in_flight.op_id,
            ops_json: encode_ops_json(&committed_1),
            ..DocBlockOpsMessage::new()
        }) {
            OnOpsOutcome::Acked { settled } => assert!(!settled),
            _ => panic!("expected Acked for first batch"),
        }

        let second_msg = session.next_message().expect("second batch ready");
        assert_eq!(second_msg.base_rev, 2);
        let second_ops = decode_ops_json(&second_msg.ops_json).unwrap();
        let (server_after_2, committed_2) = apply_ops(&server_after_1, &second_ops).unwrap();
        match session.on_ops(&DocBlockOpsMessage {
            doc: "bd-1".into(),
            client: "c-1".into(),
            rev: 3,
            op_id: second_msg.op_id,
            ops_json: encode_ops_json(&committed_2),
            ..DocBlockOpsMessage::new()
        }) {
            OnOpsOutcome::Acked { settled } => assert!(settled),
            _ => panic!("expected Acked for second batch"),
        }

        assert_eq!(canonical_text(&view), canonical_text(&server_after_2));
        assert_eq!(
            canonical_text(session.confirmed()),
            canonical_text(&server_after_2)
        );
        assert_eq!(
            server_after_2.blocks[0].plain_text(),
            "Say: Hello world AB!"
        );
    }
}
