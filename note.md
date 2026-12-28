# Close a bot's finished worker once the bot has read the result

**What changes for the user.** A worker that a bot started in a terminal closes by itself some time after its seed is done, once the agent that started it has read the news. Its session waits in the ledger. A message from the bot, to the worker or to its seed, opens it again with its conversation and without a tile. Opening a closed worker by hand puts it beside its bot's chat. Removing a bot closes its workers.

**Limit.** A worker in a chat stays open, because attn deletes a chat's log when the chat closes.

**Agreed with the Orchestrator:** the limit, and three new texts: "reopened session …; the mail is delivered once it reads input", "queued: outpost … is unreachable; attn tries again in …", and the close reason "attn could not reopen it for a message from its bot: …".

**Unchanged:** delegates that no bot started, crew members, routine chats.

**Proof.** Wire tests in `internal/daemon/bot_workers_close_wire_test.go` (Claude and Codex terminals, a chat, a restart, a close by the user, a start that fails, a removed bot) and `TestAClosedWorkerOnAnOutpostComesBackThereForItsBotsMessage`, all with `-race`.

**Review.** Two readers found one defect: a message was lost when its worker failed to start. It is fixed, and its test fails without the fix.
