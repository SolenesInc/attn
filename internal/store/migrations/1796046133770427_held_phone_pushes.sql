CREATE TABLE held_phone_pushes (
	fact TEXT NOT NULL,
	subject TEXT NOT NULL,
	kind TEXT NOT NULL,
	PRIMARY KEY (fact, subject)
);
