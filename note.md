# The practice copy leaves no pasted key behind, and worktrees on the outposts are practised

Fixes bug daaeaef (review pass 250): `switch-practice copy` left most forms of pasted keys in the search tables of documents, because an index holds a text without underscores and cut into words.

- **The copy.** It drops the search tables, overwrites keys in the documents, and makes the tables again from them. It is refused when a piece of a found key is left in any table; the refusal names the column and never the text. It now also knows `Bearer`, a line break in JSON, and then a token.
- **The practice.** Both outposts of the made-up home have the same worktrees as the home: one with an agent and unfinished work through every change, and ones that the home's agent delegates into and that the next daemon deletes or restores. An agent closed just before each change must come back under the next daemon.

## Checked

- Ten forms of keys in an indexed document: with the old program three parts of each are in the bytes of the copy and the search finds them; with this one none is.
- The five walks of `scripts/switch-practice.sh` pass on Linux with round 12 and its switch commit.
- No copy of real data exists any more, and none is made for round 12, which changes nothing that writes the database.

The practice tests skip in the usual suite. They serve seed s-8dxsw6 and go when the Go daemon goes.
