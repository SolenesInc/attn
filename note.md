# Fix reused `request_id` in `TestAnAttnxChatCompactsWhereItsOwnProviderSaysWhenTwoOfferTheModel`

Follow-up fix for `9b607053aa` ([s-p9kpwx](attn://seed/s-p9kpwx)):

- `internal/daemon/attnx_connections_wire_test.go:322-323` passed `"balance"` as the `request_id` of both `pickModel` (`chat_model`) and the immediately following `sendToChat` (`chat_send`). With stored requests active on `chat_model`, `chat_send` deduplicated against `chat_model`'s stored `"balance"` outcome and returned `Done` without running the turn.
- Changed `pickModel`'s `request_id` to `"pick-balance"`.
- Audited all Go (`internal/daemon`, `cmd/attnd`), Rust (`attn-testworld`, `attn-chats`), and native tests: no other test reuses a `request_id` across commands in a chat.
- Verified: `./scripts/check-no-new-go origin/main` PASS, `TestAnAttnxChatCompactsWhereItsOwnProviderSaysWhenTwoOfferTheModel` PASS (`0.47s`).
