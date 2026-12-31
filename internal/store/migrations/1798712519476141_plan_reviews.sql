CREATE TABLE plan_reviews (
    profile_id TEXT NOT NULL,
    plan TEXT NOT NULL,
    text TEXT NOT NULL,
    marks_json TEXT NOT NULL,
    sent_at TEXT NOT NULL,
    PRIMARY KEY (profile_id, plan)
);
