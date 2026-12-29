CREATE TABLE bot_messages (
    id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL,
    exchange_id TEXT NOT NULL,
    from_bot TEXT NOT NULL,
    from_name TEXT NOT NULL,
    to_bot TEXT NOT NULL,
    to_name TEXT NOT NULL,
    text TEXT NOT NULL,
    answer_wanted INTEGER NOT NULL,
    turn TEXT NOT NULL,
    sent_at TEXT NOT NULL,
    in_writers_chat INTEGER NOT NULL,
    not_started TEXT NOT NULL DEFAULT '',
    ask_id TEXT NOT NULL DEFAULT '',
    read_at TEXT NOT NULL DEFAULT ''
);
CREATE INDEX bot_messages_exchange ON bot_messages (exchange_id);
CREATE INDEX bot_messages_unread ON bot_messages (to_bot) WHERE read_at = '';
CREATE INDEX bot_messages_unplaced ON bot_messages (from_bot) WHERE in_writers_chat = 0;
