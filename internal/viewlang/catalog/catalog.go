package catalog

import _ "embed"

const Language = 1

//go:embed script.md
var scriptGuide string

type ArgKind int

const (
	ItemsArg ArgKind = iota + 1
	FieldArg
	NameArg
	CommandArg
	FlagArg
	TextArg
	ChoiceArg
	DurationArg
	KeyedFieldArg
	FileArg
	ScriptFileArg
)

func (k ArgKind) Positional() bool {
	return k == ItemsArg || k == FieldArg || k == NameArg || k == CommandArg
}

type Arg struct {
	Name        string
	Kind        ArgKind
	Required    bool
	Source      bool
	Choices     []string
	Placeholder string
	Doc         string
}

func (a Arg) Form() string {
	placeholder := a.Placeholder
	if placeholder == "" {
		placeholder = a.Name
	}
	switch {
	case a.Kind == FlagArg:
		return a.Name
	case a.Kind.Positional():
		return "<" + placeholder + ">"
	}
	return a.Name + "=<" + placeholder + ">"
}

type Body int

const (
	NoBody Body = iota
	ProseBody
	MediaBody
	TasksBody
	QuestionBody
	TextQuestionBody
	MediaPairBody
	FieldsBody
	FactsBody
	SlotsBody
	TableBody
	BlocksBody
	TextBody
	ControlsBody
	CommandsBody
	ScriptBody
)

type SlotKind int

const (
	TemplateSlot SlotKind = iota + 1
	CommandSlot
	CommandsSlot
	TextSlot
)

type Slot struct {
	Name string
	Kind SlotKind
	Doc  string
}

type Part struct {
	Name    string
	Colons  int
	Written string
	Summary string
	Args    []Arg
	Body    Body
	Slots   []Slot
	Keys    string
	Reports string
	TopOnly bool
	Example string
	Guide   string
	Tiles   []Named
}

func (p Part) Container() bool { return p.Colons == 4 }

func (p Part) Opener() string {
	switch p.Colons {
	case 3:
		return ":::" + p.Name
	case 4:
		return "::::" + p.Name
	}
	return ""
}

type Named struct {
	Name string
	Doc  string
}

var answerName = Arg{Name: "name", Kind: NameArg, Required: true, Doc: "the name the answer is saved under"}

var itemsArg = Arg{Name: "items", Kind: ItemsArg, Required: true, Doc: "the field that holds the items, or a .json or .jsonl file in the view's folder"}

var rowSlots = []Slot{
	{Name: "lead", Kind: TemplateSlot, Doc: "the mark at the start of the row. A state word (such as success, failure, or pending) or an agent's state draws as a colored dot, and ✓ draws as a green check"},
	{Name: "title", Kind: TemplateSlot, Doc: "the row's main text"},
	{Name: "sub", Kind: TemplateSlot, Doc: "a second, quieter line"},
	{Name: "aside", Kind: TemplateSlot, Doc: "text at the end of the row. Each state word draws as a colored dot, and ✓ draws as a green check, as in `lead`"},
	{Name: "press", Kind: CommandSlot, Doc: "the command run when pressing the row or pressing ↩ on it"},
	{Name: "controls", Kind: CommandsSlot, Doc: "the commands the row offers, separated by commas"},
	{Name: "empty", Kind: TextSlot, Doc: "what the list says when it has no items"},
	{Name: "group-aside", Kind: TemplateSlot, Doc: "text at the end of the heading above the list"},
	{Name: "group-controls", Kind: CommandsSlot, Doc: "the commands the heading above the list offers, separated by commas"},
}

var Parts = []Part{
	{Name: "markdown", Written: "prose", Summary: "Prose, headings, links, and code blocks, drawn as markdown.", Body: ProseBody, Example: "markdown.md"},
	{Name: "media", Written: "![label](file)", Summary: "A picture or an audio clip, chosen by file type, on its own line. A picture placed first, right above the view's title (a `#` heading), acts as the view's mark. It draws 64 points high beside the title and its following prose, unless the title heads a list or an each.", Body: MediaBody, Keys: "Space plays or pauses a clip, and ⇧← and ⇧→ skip 5 s", Example: "media.md"},
	{Name: "tasks", Written: "- [ ] text", Summary: "A task list drawn as checkboxes.", Body: TasksBody, Keys: "x checks", Reports: "which tasks are checked", Example: "tasks.md"},
	{Name: "question", Colons: 3, Summary: "A question with choices, written as in an ask: the question on the first line, then one `- [ ] choice` per line, and `Recommended:` if one choice is best. With no choices it takes text.", Args: []Arg{answerName}, Body: QuestionBody, Keys: "digits pick", Reports: "the choice", Example: "question.md"},
	{Name: "question-multi", Colons: 3, Summary: "A question where the user picks any number of choices.", Args: []Arg{answerName}, Body: QuestionBody, Keys: "digits pick and unpick", Reports: "the choices", Example: "question-multi.md"},
	{Name: "question-text", Colons: 3, Summary: "A question answered with text. `Value:` gives the text it starts with.", Args: []Arg{answerName}, Body: TextQuestionBody, Keys: "e or ↩ edits, Escape leaves the field", Reports: "the text, when it differs from `Value:`", Example: "question-text.md"},
	{Name: "question-file", Colons: 3, Summary: "A question answered with a file.", Args: []Arg{answerName}, Body: QuestionBody, Keys: "↩ chooses a file (f inside a `one-by-one` item), and ⌫ removes it", Reports: "one entry per file, with the command to save it", Example: "question-file.md"},
	{Name: "compare", Colons: 3, Summary: "Two media lines side by side, or one flipped over the other.", Body: MediaPairBody, Keys: "f flips", Example: "compare.md"},
	{Name: "data", Colons: 3, Summary: "Names one source of the view's values. It draws nothing.", Args: []Arg{
		{Name: "attn", Kind: ChoiceArg, Source: true, Choices: dataSetNames(), Placeholder: "data set", Doc: "one of attn's data sets"},
		{Name: "run", Kind: TextArg, Source: true, Placeholder: "program and arguments", Doc: "a program and its arguments that prints one JSON object. attn runs it in the view's folder without a shell. Give a command name such as `gh`, or a file in the view's folder by a path with a slash, such as `./status.sh` or `scripts/status.sh`. attn detects changes to any files in the view's folder named on this line"},
		{Name: "every", Kind: DurationArg, Placeholder: "duration", Doc: "how often attn reruns `run`, such as 30s or 10m (at most once a second). Without it, attn runs the command once each time the view is shown"},
		{Name: "file", Kind: FileArg, Source: true, Doc: "a JSON or JSON Lines file in the view's folder"},
		{Name: "store", Kind: TextArg, Source: true, Doc: "the name of a store owned by a kept view (lowercase letters, digits, and dashes). Its body lists fields as `name: type`, one per line, using lowercase letters, digits, and _. Do not declare `id`, `created_at`, or `updated_at`, which every item already has. Values appear under the store's name, and a view can own one store. `store=\"view/set\"` reads another kept view's store. It takes no body, and only the view that owns the store changes its items"},
		{Name: "as", Kind: TextArg, Placeholder: "field", Doc: "the field the values appear under"},
	}, Body: FieldsBody, Keys: "r starts", TopOnly: true, Example: "data.md"},
	{Name: "status", Colons: 3, Summary: "A state mark with its word.", Args: []Arg{{Name: "field", Kind: FieldArg, Required: true, Doc: "the field that holds the state"}}, Example: "status.md"},
	{Name: "facts", Colons: 3, Summary: "Lines of label and value, one `label | value` per line.", Body: FactsBody, Example: "facts.md"},
	{Name: "list", Colons: 3, Summary: "One row per item, written as slots, one `slot: value` per line.", Args: []Arg{
		itemsArg,
		{Name: "foldable", Kind: FlagArg, Doc: "the heading above the list folds it"},
		{Name: "count", Kind: FlagArg, Doc: "the heading above the list shows how many items it has"},
	}, Body: SlotsBody, Slots: rowSlots, Keys: "j and k move, ↩ runs press, a row control's letter runs that control on the highlighted row, and a group-controls letter runs that control on the highlighted heading", Reports: "the row's answers", Example: "list.md"},
	{Name: "table", Colons: 3, Summary: "One table line per item. The body is a markdown table whose one row is the template for each item.", Args: []Arg{itemsArg}, Body: TableBody, Keys: "j and k move", Example: "table.md"},
	{Name: "chart", Colons: 3, Summary: "A line chart of the items.", Args: []Arg{
		itemsArg,
		{Name: "x", Kind: KeyedFieldArg, Required: true, Placeholder: "field", Doc: "the item field along the bottom"},
		{Name: "y", Kind: KeyedFieldArg, Required: true, Placeholder: "field", Doc: "the item field up the side"},
	}, Example: "chart.md"},
	{Name: "each", Colons: 4, Summary: "Its content once per item: prose, headings, media, questions, and parts.", Args: []Arg{
		itemsArg,
		{Name: "foldable", Kind: FlagArg, Doc: "a heading on an item's first line folds everything else in that item"},
	}, Body: BlocksBody, Keys: "with `foldable`, ↩ on an item's heading folds or unfolds the item, ← folds it, and → unfolds it", Reports: "each item's answers", Example: "each.md"},
	{Name: "one-by-one", Colons: 4, Summary: "One item at a time, with progress and a summary before sending.", Args: []Arg{itemsArg}, Body: BlocksBody, Keys: "↩ keeps and advances, s skips, ← and → step. Inside an item's questions, e edits, digits pick, and f chooses a file", Reports: "each item's answers, and whether the user kept, changed, or skipped it", Example: "one-by-one.md"},
	{Name: "entry", Colons: 3, Summary: "A line to type in. Pressing ↩ runs the command with the typed text, which a view's own command receives as its last argument. The body is the hint shown while the line is empty.", Args: []Arg{{Name: "command", Kind: CommandArg, Required: true, Doc: "the command and its arguments"}}, Body: TextBody, Keys: "its shortcut letter focuses the line, ↩ runs, and Escape leaves it", Example: "entry.md"},
	{Name: "controls", Colons: 3, Summary: "The view's own buttons, at the right of its header, one command per line.", Body: ControlsBody, Keys: "each control's letter", TopOnly: true, Example: "controls.md"},
	{Name: "commands", Colons: 3, Summary: "Defines the view's own commands, one `name: program arguments` per line. `name: confirm=\"Question?\" program arguments` asks the user first. It draws nothing.", Body: CommandsBody, TopOnly: true, Example: "commands.md"},
	{Name: "script", Colons: 3, Summary: "A Luau script that draws the whole tile and hears the pointer and the keys, so the user can explore or play with it. A view runs one script and draws nothing else: beside it, a view holds only `:::data` and `:::commands` parts, and may begin with one `# Title` line, which names the tile. It needs the experimental setting `scripted_tiles_enabled`.", Args: []Arg{
		{Name: "file", Kind: ScriptFileArg, Required: true, Placeholder: "name.luau", Doc: "a Luau file in the view's folder"},
	}, Body: ScriptBody, TopOnly: true, Example: "script.md", Guide: scriptGuide, Tiles: []Named{
		{Name: "board", Doc: "Cards in four columns. The user drags a card with the pointer, or moves the highlighted one with ⇧ and the arrows. It shows `ui.drag`, a spring stepped in `frame`, `layout` motion, `ui.keys`, answers, and state. Its `cards.json` holds `{ \"columns\": [\"Backlog\", \"Doing\", \"Review\", \"Done\"], \"cards\": [{ \"id\": \"c-1\", \"title\": \"Write the brief\", \"column\": 1 }] }`"},
		{Name: "motion", Doc: "A list that opens into a detail, staggered entrances, a rolling number, and buttons that orbit while staying pressable. It shows declared motion (`matched`, `enter`, `layout`) beside motion the script steps in `frame`, and `task`"},
		{Name: "game", Doc: "Driftlight, an arcade game drawn on one canvas: 240 motes from buffers in one call each, held keys read in `frame`, a pause when the tile hides, and a best score kept in state"},
		{Name: "paint", Doc: "Strokes drawn with the pointer on two stacked canvases, with undo, redo, colours and widths from buttons and keys"},
	}},
}

var Formats = []Named{
	{Name: "duration", Doc: "a number of seconds, drawn as a duration such as 1h 4m"},
	{Name: "ago", Doc: "an instant, drawn as how long ago it was, such as 4m ago, or how long until it comes, such as in 2h"},
}

// DataSet is one of attn's data sets, with the fields its values hold.
type DataSet struct {
	Name   string
	Doc    string
	Fields string
}

var DataSets = []DataSet{
	{Name: "sessions", Doc: "the profile's sessions", Fields: "`commands`, `empty`, `all_settled`, `settled`, and `unreachable`. `asks` holds ask rows (as in `asks`). `turns` and `snoozed` hold session rows. `waits` holds the open waits, soonest deadline first, as wait rows. `groups` holds groups with `key`, `label`, and `rows` of session rows. Each session row has `id`, `name`, `harness`, `folder` (the folder it works in), `branch` (its Git branch, when it works in a repository), `state`, `unknown_because`, `priority`, `offline`, `chief`, `activity`, `activity_at`, `activity_stale`, `turn_opened_at`, `snoozed_until`, and `commands`. Each wait row has `id` (the seed's), `slug`, `seed` (its title), `tender` (who waits), `note`, `next` (the note's first line), `deadline`, `conditions`, `wakes` (`open_session`, `closed_session`, or `member`), `check` (`ok` or `at_risk`), `check_reason`, `resume_blocked`, `mark`, `said` (how it stands), and `commands`"},
	{Name: "pull-requests", Doc: "the pull requests attn follows", Fields: "`commands`, `polling_off`, `rate_limited_until`, `empty`, `needing`, and `review_count`. `yours` holds pull request rows. `review` holds one entry per repository, each with `id`, `repo`, `name`, `count`, `commands`, and `rows` of pull request rows. Each pull request row has `id`, `repo`, `number`, `title`, `url`, `author`, `heading`, `host`, `role`, `role_said`, `role_mark`, `updated`, `updated_said`, `approved`, `approved_mark`, `settled`, `ci`, `reason`, and `commands`"},
	{Name: "asks", Doc: "the open asks, and those answered in the last day", Fields: "`commands`, plus `open`, `snoozed`, and `answered` holding ask rows. Each ask row has `id`, `from`, `subject`, `session`, `to_chief`, `questions`, `created_at`, `snoozed_until`, `answered_at`, and `commands`"},
	{Name: "seeds", Doc: "the open seeds", Fields: "`commands`, plus `groups` with `key`, `label`, and `rows` of seed rows. Each seed row has `id`, `slug`, `title`, `status`, `ready`, `pulse`, `pulse_at`, `bed`, `tender`, `part_of`, `since`, and `commands`"},
	{Name: "app", Doc: "attn itself: its version and what is new", Fields: "`commands`, `name`, `tagline`, and `version`. `whats_new` holds one row with `id` (the release), `line`, and `commands` until the user dismisses it for this release, then none"},
}

var StoreTypes = []Named{
	{Name: "text", Doc: "text"},
	{Name: "number", Doc: "a number"},
	{Name: "yes-no", Doc: "yes or no"},
}

// Runner is the side of attn that runs one of its view commands: the home
// daemon, or the app window the control is in.
type Runner int

const (
	RunsAtHome Runner = iota + 1
	RunsInApp
)

// Reveal is when a row shows one of its controls.
type Reveal int

const (
	ShowsOnHover Reveal = iota
	ShowsAlways
)

// Command is one of attn's view commands. Each owns what its control does:
// who runs it, what its control says when not its name, the glyph a row's
// control draws instead of words and the words it adds, the question it asks
// first, when a row shows it, the key that runs it on the highlighted row,
// whether it is a switch, and whether the view's header draws it as its glyph
// alone. A control shows
// only where the values around it list the command in their `commands`.
type Command struct {
	Name        string
	Doc         string
	Runs        Runner
	Label       string
	Glyph       string
	Said        string
	Confirm     string
	Reveal      Reveal
	Key         string
	Switch      bool
	HeaderGlyph bool
}

var Commands = []Command{
	{Name: "open", Doc: "opens the row's session, ask, seed, or pull request", Runs: RunsInApp, Glyph: "pop-out"},
	{Name: "new-session", Doc: "starts a session. On a pull request row, starts it in a new worktree of that branch", Runs: RunsInApp, Glyph: "pop-out"},
	{Name: "choose-harness", Doc: "picks the harness of a new session", Runs: RunsInApp, Glyph: "caret-down", Key: "H"},
	{Name: "unsnooze", Doc: "brings a snoozed session back", Runs: RunsAtHome, Glyph: "undo", Reveal: ShowsAlways},
	{Name: "wake-now", Doc: "ends a seed's wait now and wakes its tender with the wait's note", Runs: RunsAtHome, Label: "Wake now", Reveal: ShowsAlways},
	{Name: "cancel-wait", Doc: "ends a seed's wait without waking its tender", Runs: RunsAtHome, Label: "Cancel", Confirm: "Cancel the wait on {id}? Nothing wakes {tender} then."},
	{Name: "resume-here", Doc: "resumes the closed session that tends a seed whose wake could not resume it", Runs: RunsInApp, Label: "Resume here", Reveal: ShowsAlways},
	{Name: "hand-over", Doc: "opens a seed with its handover to a new agent", Runs: RunsInApp, Label: "Hand over", Reveal: ShowsAlways},
	{Name: "approve", Doc: "approves a pull request", Runs: RunsAtHome, Glyph: "check"},
	{Name: "merge", Doc: "merges a pull request", Runs: RunsAtHome, Glyph: "merge", Confirm: "Merge PR #{number}?"},
	{Name: "mute", Doc: "mutes a pull request", Runs: RunsAtHome, Glyph: "bell-slash"},
	{Name: "mute-author", Doc: "mutes a pull request's author", Runs: RunsAtHome, Glyph: "person", Said: "{author}"},
	{Name: "mute-repo", Doc: "mutes a repository", Runs: RunsAtHome, Glyph: "ban", Reveal: ShowsAlways},
	{Name: "refresh", Doc: "fetches the data again", Runs: RunsAtHome, Glyph: "refresh", HeaderGlyph: true},
	{Name: "follow", Doc: "turns following the next turn on or off", Runs: RunsInApp, Label: "Take me to the next agent that needs you", Switch: true},
	{Name: "settings", Doc: "opens Settings", Runs: RunsInApp, Glyph: "gear", HeaderGlyph: true},
	{Name: "whats-new", Doc: "shows what is new in attn", Runs: RunsInApp, Label: "What's new"},
	{Name: "dismiss-whats-new", Doc: "hides the line about what is new in attn until the next release", Runs: RunsAtHome, Label: "Dismiss what's new", Glyph: "times", Reveal: ShowsAlways},
}

// FindCommand is attn's view command name, when it is one.
func FindCommand(name string) (Command, bool) {
	for _, command := range Commands {
		if command.Name == name {
			return command, true
		}
	}
	return Command{}, false
}

type StoreCommand struct {
	Name  string
	Field bool
	Value bool
	Type  string
	Doc   string
}

var StoreCommands = []StoreCommand{
	{Name: "add", Field: true, Doc: "adds an item with the typed text in the field"},
	{Name: "set", Field: true, Value: true, Doc: "sets the row's field to the value"},
	{Name: "toggle", Field: true, Type: "yes-no", Doc: "switches the row's yes-no field"},
	{Name: "remove", Doc: "removes the row"},
}

func dataSetNames() []string {
	names := make([]string, 0, len(DataSets))
	for _, set := range DataSets {
		names = append(names, set.Name)
	}
	return names
}

func FindPart(name string) (Part, bool) {
	for _, part := range Parts {
		if part.Name == name && part.Colons > 0 {
			return part, true
		}
	}
	return Part{}, false
}

func Form(name string) Part {
	for _, part := range Parts {
		if part.Name == name {
			return part
		}
	}
	panic("catalog: no form " + name)
}
