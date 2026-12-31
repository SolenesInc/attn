CREATE TABLE session_message_positions (
    session_id TEXT NOT NULL,
    conversation TEXT NOT NULL,
    cursor TEXT NOT NULL,
    PRIMARY KEY (session_id, conversation)
);

CREATE TABLE chat_last_reads (
    session_id TEXT PRIMARY KEY,
    harness TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    deletes_log INTEGER NOT NULL DEFAULT 0
);
