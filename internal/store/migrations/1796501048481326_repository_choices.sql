CREATE TABLE repository_choices (
  identity TEXT NOT NULL,
  host TEXT NOT NULL,
  pinned INTEGER NOT NULL DEFAULT 0,
  default_clone TEXT,
  PRIMARY KEY (identity, host)
);
CREATE UNIQUE INDEX repository_choices_one_pin ON repository_choices(identity) WHERE pinned = 1;
