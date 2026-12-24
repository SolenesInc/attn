# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place. A package that is not named leaves nothing out.

## All packages

- Go's tests one by one. `internal/rustvalues` prints Go's answers to `testdata/values.json`, and the tests here compare each.
- Text that is not UTF-8. A `String` cannot hold it.
- JSON that only Go's reader takes, and no writer of these records produces, such as a name in another case. The words of a refusal are serde's.

## ask

- The way Go reads a script that holds `<!--` and later a `<` before neither a letter nor `/`. Go takes the comment to be over. The page is read as the HTML standard says and as browsers read it. 1,100,000 made-up texts were compared, and nothing else differed.
- An image whose percent-escapes are not UTF-8, such as `a%FF.png`. Its path has replacement characters.
- A stored ask with two questions of one key, which `parse` refuses. Go hides or shows both by the last one's condition, and here each follows its own.
- The references that Go found before a link that it refuses. The refusal comes alone, and no caller in Go reads more.

## automation

- The `Deliverer` interface. Nothing in Go uses it, and the daemon that is converted later calls its delivery directly.
- YAML that yaml.v3 and libyaml-safer read differently (`attn_rt::yaml`, which the catalog reads with too). 400,000 broken variants of definitions were compared. Both refuse almost all that differ, with other words or another line. The rest:
  - Refused here and read by Go: a colon at the end of a plain value inside `{}` or `[]`, such as `{driver: codex:}`, a tag with a comma or a bracket in it, and a block text at the end of the file whose last line is only spaces past its indent. The library panics on a tag that a comma follows, and on that last line. `parse` catches it and answers "cannot read this document".
  - Read here and refused by Go: a question mark in a plain value inside `{}` or `[]`, such as `{driver: co?dex}`, and the escape `\/` in quotes.
  - `overrides: {}` alone in the location of an automation with a member or a bot.
- What is left of 60,019 mutated definitions, 60: another refusal in 43, another of several faults in `overrides` named first in 15, and in 2 a name with U+FEFF that both read alike and Go writes back with more escapes after it.
- The random order in which Go names one of several faults in `overrides`. It is fixed here.
- A zip file as `ZONEINFO`. A folder is read.
- A guard whose background process left its process group and holds the output open. Go waits for that process after it killed the group. Here the guard ends with the kill.
- A guard that is cancelled before it starts names the cause of the cancellation. Go says "context canceled" whatever the cause.
- The endless loop of robfig's cron over a day that a zone skipped, such as 30 December 2011 in `Pacific/Apia`. The walk goes on with the next day here.
- robfig's step into a month whose first midnight the clock skipped, as in Beirut in 1992. It misses a later midnight, and the walk here finds it. 168,828 cases around the clock changes from 2025 to 2040 agree in all zones.
- A cron expression in which a range of weekdays runs backwards, such as `5-2`. `RoutineWords` panics on it in Go, and says "Cron" with the expression here. A definition that was accepted has none.

## homemove

- The words of SQLite's errors, when a database cannot be opened.
- The parts of a data folder's path that SQLite reads as its own, such as `?mode=ro`. A path is a path here.

## review

- A path of the repository that is not UTF-8. It has replacement characters, so its file is not found.
- The words of the system's errors when the document cannot be written.
