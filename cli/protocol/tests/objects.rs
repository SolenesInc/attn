use attn_protocol::ApprovalRulesKeepMessage as Message;

fn read(json: &str) -> Result<String, String> {
    serde_json::from_str::<Message>(json)
        .map(|message| serde_json::to_string(&message).expect("a message is written"))
        .map_err(|err| err.to_string())
}

const WHOLE: &str = r#"{"cmd":"c","patterns":["p"],"scope":"s","session_id":"i","tool":"t"}"#;

#[test]
fn a_message_is_read_in_any_order_and_what_it_does_not_know_is_passed_over() {
    let shuffled =
        r#"{"tool":"t","new":{"a":[1]},"patterns":["p"],"session_id":"i","cmd":"c","scope":"s"}"#;
    assert_eq!(read(shuffled).as_deref(), Ok(WHOLE));
}

#[test]
fn a_field_given_twice_or_of_another_type_is_refused_by_name_or_place() {
    let twice = read(r#"{"tool":"t","tool":"t"}"#).expect_err("a field twice");
    assert!(twice.starts_with("duplicate field `tool`"), "{twice}");
    let number = read(r#"{"tool":3}"#).expect_err("a number for a text");
    assert!(
        number.starts_with("invalid type: integer `3`, expected a string"),
        "{number}"
    );
}

#[test]
fn a_message_without_a_field_it_must_have_is_refused() {
    let missing = read(r#"{"cmd":"c","patterns":null,"scope":"s"}"#);
    #[cfg(feature = "missing_as_zero")]
    assert_eq!(
        missing.as_deref(),
        Ok(r#"{"cmd":"c","patterns":[],"scope":"s","session_id":"","tool":""}"#)
    );
    #[cfg(not(feature = "missing_as_zero"))]
    {
        let missing = missing.expect_err("fields missing");
        assert!(
            missing.starts_with("missing field `session_id`"),
            "{missing}"
        );
    }
}
