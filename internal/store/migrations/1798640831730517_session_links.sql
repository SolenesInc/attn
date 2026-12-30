CREATE TABLE session_links (
    session_id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL,
    main_session_id TEXT NOT NULL,
    driver_file TEXT NOT NULL,
    root_conversation INTEGER NOT NULL,
    agent_conversation INTEGER NOT NULL,
    parent_session_id TEXT NOT NULL,
    origin_program INTEGER,
    separate INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    UNIQUE(main_session_id, driver_file, root_conversation, agent_conversation)
);
CREATE INDEX idx_session_links_main ON session_links(main_session_id);
CREATE INDEX idx_session_links_profile_main ON session_links(profile_id, main_session_id);
CREATE TRIGGER session_links_follow_session AFTER DELETE ON sessions BEGIN DELETE FROM session_links WHERE session_id = OLD.id; END;

CREATE TABLE session_drivers (
    main_session_id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL,
    driver_file TEXT NOT NULL,
    root_conversation INTEGER NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TRIGGER session_drivers_follow_session AFTER DELETE ON sessions BEGIN DELETE FROM session_drivers WHERE main_session_id = OLD.id; END;
