package catalog

import (
	"fmt"
	"io/fs"
	"strings"
)

// Reference is what agents read about the view language: the guide, then
// one page for each part.
type Reference struct {
	Guide string
	Parts []PartPage
}

type PartPage struct {
	Name string
	Text string
}

// Text is the whole reference, the guide and then every part's page.
func (r Reference) Text() string {
	pages := []string{r.Guide}
	for _, part := range r.Parts {
		pages = append(pages, part.Text)
	}
	return strings.Join(pages, "\n")
}

func (r Reference) Part(name string) (string, bool) {
	for _, part := range r.Parts {
		if part.Name == name {
			return part.Text, true
		}
	}
	return "", false
}

// NewReference writes the reference from the catalog. examples holds the
// view files the reference shows under views/, and the reference tiles under
// tiles/, by the names the catalog gives them.
func NewReference(examples fs.FS) (Reference, error) {
	guide, err := writeGuide(examples)
	if err != nil {
		return Reference{}, err
	}
	reference := Reference{Guide: guide}
	for _, part := range Parts {
		text, err := writePartPage(examples, part)
		if err != nil {
			return Reference{}, err
		}
		reference.Parts = append(reference.Parts, PartPage{Name: part.Name, Text: text})
	}
	return reference, nil
}

func writeGuide(examples fs.FS) (string, error) {
	var out strings.Builder
	out.WriteString("# Views\n\n")
	out.WriteString("A view is a markdown file that attn draws in a tile in the app on a computer; it does not show on the phone. Write one when the user wants to go through many items one by one and answer about each, explore data, or watch something that changes, such as a CI run. When you need one decision or answer from the user, open an ask instead (`attn ask`). When the user must try a view to decide, such as a key flow of attn's own UI, link the view's file from the ask: with the setting `artifacts_enabled` on, as it is by default, the app draws the view beside the question, with no Send of its own, and a script's `tile.answer(name, value)` fills in the ask's question of that name for the user to send. Open a view beside your session with `attn open <file.md>`. When the user sends, their answers to the view's questions arrive as one message.\n\n")
	out.WriteString("When the user wants to explore or play with something, such as a board whose cards they drag, a chart that shows details under the pointer, a dashboard with its own motion, or a small game, write a view with a script part. Choose such a view over an artifact for the layout, flow, or key handling of attn's own UI: the view opens beside your session without a web server, and what the user does in the tile can come back to you as answers. For a web page to try, something that needs icons, a text field, or a scroll area, or anything that must work on the phone as well as on a computer, publish an artifact and link it from an ask: read `attn skill --reference artifacts`. Once the user starts the view's commands, a `:::data run=` part with `every=` reruns its command on a timer, and the script hears each new value through `tile.changed` and can animate it. A script runs only while the experimental setting `scripted_tiles_enabled` is on, and `attn settings get scripted_tiles_enabled` says whether it is.\n\n")
	out.WriteString("Check the view before you tell the user it is ready. `attn view read --path <file.md>` lists its problems and current values. While an app window shows the tile, `attn view shot --path <file.md>` saves a picture of the view as the app draws it and answers with the picture's file, and through attn's tools with the picture itself when your harness shows pictures. `attn view press --path <file.md> <key>...` presses the tile's keys. Look at each picture, reading its file when the answer does not show it, fix what looks wrong, and take another shot after each change or press.\n\n")
	out.WriteString("A view holds prose and parts. A part opens with `:::name` and its arguments on their own line, and closes with a line containing only `:::`. A container part that holds other parts opens with four colons and closes with `::::`. Quote an argument value when it contains a space, as in `run=\"scripts/weather.sh Stockholm\"`. Below the `# Title`, write one line of prose that tells the user what the view is for and what to do in it. A view with a script says it in its tile instead.\n\n")
	out.WriteString("A view's data comes from its `:::data` parts. Inside a part, `{field}` inserts a value from that data, `{ci.state}` accesses a nested field, and `{field|format}` draws a formatted value. Inside a list, a table, or a four-colon part, `{field}` refers to a field of each item.\n\n")
	fmt.Fprintf(&out, "This is language version %d. When attn keeps a view, it writes `<!-- attn-view %d -->` on the view's first line. Do not write that line in a view for one task: a view without it is read as the current version.\n\n", Language, Language)
	out.WriteString("On each part's page, Keys lists the keys the user presses on a part, and Reports describes what the part adds to the answers sent back to your session.\n\n")
	out.WriteString("When the user sends, attn writes the answers to `<view>.responses.json` beside the view and types a one-line summary into your conversation naming that file. In the file, `path` names the view, and `answers` holds top-level answers (outside `::::each` and `::::one-by-one`) keyed by question name. `rows` holds each item's answers keyed by its `id`, or by its 1-based position if it has no `id`. Choice answers store the label, `question-multi` answers store a list of labels, and text answers store the text. A `question-file` answer stores a list with one entry per file, each telling you to save it with `attn agent attachment <id> --out <path>`. A `one-by-one` item also has a `verdict`: `kept`, `changed` (when the user edited a `Value:` text), or `skipped`. Unreached items are omitted. If the user sends again, the file holds all answers so far.\n\n")
	out.WriteString("## Parts\n\n| Part | Written | Draws |\n|---|---|---|\n")
	for _, part := range Parts {
		fmt.Fprintf(&out, "| %s | `%s` | %s |\n", part.Name, written(part), strings.ReplaceAll(part.Summary, "|", "\\|"))
	}
	out.WriteString("\n## Example\n\n")
	whole, err := example(examples, "check-transcripts.md")
	if err != nil {
		return "", err
	}
	out.WriteString(whole)
	out.WriteString("\n## Views on Home\n\n")
	out.WriteString("Home's tiles are views. attn ships three built-in views: `attn` (brand and what's new), `sessions`, and `pull-requests`. A kept view is stored by attn in the profile under a name, with all its versions. Only attn writes a built-in or kept view. When the user asks you to change a view on Home, edit a copy and hand it back:\n\n")
	out.WriteString("1. Run `attn view export <view>` to get a copy of its latest version. Keep the export stamp on the view file's first line.\n")
	out.WriteString("2. Edit the copy. Run `attn open <file.md>` to show it beside your session, and check it as the start of this guide says.\n")
	out.WriteString("3. Run `attn view edit <view> --from <dir> -m \"<what changed>\"` to save the copy as the next view version. Every tile showing that view updates at once. attn refuses copies with problems or stale exports, saving nothing.\n\n")
	out.WriteString("`attn view restore <view>` undoes an edit, and `attn view fork <view> --name <name>` duplicates a view under a new name. `attn view keep <file.md> --name <name>` saves a view you wrote as a kept view. `attn view rename <view> <new-name>` renames a kept view, and its tiles stay where they are. `attn view show <view>` and `attn view hide <view>` add a view to Home or remove it. `attn view --help` lists every `attn view` command.\n\n")
	out.WriteString("A kept view can follow a folder on the home's machine instead: `attn view keep <dir> --name <name> --follow`, or `attn view follow <view> <dir>` for a view already kept. Whenever the view file or a file it names there changes, attn saves the folder as the next version and every tile showing it updates; a folder with problems is not saved, and the tile keeps the last good version with a notice. To change a followed view, edit the files in its folder: `attn view edit` and `attn view restore` refuse it. `attn view list` names the folder each view follows.\n")
	out.WriteString("\n## Where a view's values come from\n\nEach `:::data` part names one source. Without `as=`, a `:::data` part puts its values at the top level of the view's data. With `as=`, it puts them under that field. Two parts cannot use the same field. A store's values appear under the store's name. The `data` part's page lists the arguments.\n\n")
	out.WriteString("Opening a view runs nothing. The tile names each command of `run=` and `:::commands`, and waits until the user presses `r` to start them. When a command line or the script it names changes, attn stops that command and waits for the user again.\n\n")
	bullets(&out, "attn's data sets, for `attn=`", dataSetRows(DataSets))
	bullets(&out, "Store field types", namedRows(StoreTypes))
	bullets(&out, "Formats, written `{field|format}`", namedRows(Formats))
	out.WriteString("## Commands a view can run\n\nA row's `press:`, `controls:`, and `group-controls:` slots, along with `:::controls` and `:::entry`, name view commands (such as `press: open`). One of attn's view commands shows on a row only when the row's `commands` lists it.\n\n")
	bullets(&out, "attn's view commands", commandRows(Commands))
	var store []string
	for _, command := range StoreCommands {
		usage := command.Name
		if command.Field {
			usage += " <field>"
		}
		if command.Value {
			usage += " <value>"
		}
		store = append(store, fmt.Sprintf("`%s`: %s.", usage, command.Doc))
	}
	bullets(&out, "Store commands for a kept view with a store, such as `press: toggle done` and `:::entry add text`", store)
	out.WriteString("A view defines its own commands in `:::commands`. Each command names a program and its arguments, which run on the view's machine in the view's folder without a shell. Fields such as `{id}` in the arguments take values from the pressed row, and each reaches the program as a single argument regardless of its characters. `:::entry` passes the typed text as the last argument. Putting `confirm=\"Rerun {name}?\"` before the program asks the user to confirm first. A command runs only after the user starts the view's commands with `r` on the tile. Its control shows while the command runs, and then whether it succeeded or failed. Each control outside `::::one-by-one` shows a shortcut letter: the first letter of its command name that the tile does not reserve (j, k, r, e, s, f, x) and no earlier command in the view took, so `rerun` gets u. A row control's letter acts on the highlighted row, a `group-controls` letter acts on the highlighted heading, and a `:::controls` letter works from anywhere in the view. A `:::entry` outside `::::each` gets a letter the same way to focus its input line, and Escape leaves the line. A view's own command cannot reuse the name of one of attn's view commands or a store command.\n\n")
	out.WriteString("`attn view guide <part>` returns one part's page: its arguments, slots, keys, what it reports, and an example.\n")
	return out.String(), nil
}

func writePartPage(examples fs.FS, part Part) (string, error) {
	var out strings.Builder
	fmt.Fprintf(&out, "## %s\n\n`%s`\n\n%s\n\n", part.Name, written(part), part.Summary)
	var args []string
	for _, arg := range part.Args {
		need := ""
		if arg.Required {
			need = " Required."
		}
		args = append(args, fmt.Sprintf("`%s`: %s.%s", arg.Form(), arg.Doc, need))
	}
	bullets(&out, "Arguments", args)
	var slots []string
	for _, slot := range part.Slots {
		slots = append(slots, fmt.Sprintf("`%s`: %s.", slot.Name, slot.Doc))
	}
	bullets(&out, "Slots", slots)
	if part.Keys != "" {
		fmt.Fprintf(&out, "Keys: %s.\n\n", part.Keys)
	}
	if part.Reports != "" {
		fmt.Fprintf(&out, "Reports: %s.\n\n", part.Reports)
	}
	if part.TopOnly {
		out.WriteString("Goes at the top level of a view, not inside a four-colon part.\n\n")
	}
	text, err := example(examples, part.Example)
	if err != nil {
		return "", err
	}
	out.WriteString(text)
	if part.Guide != "" {
		out.WriteString("\n" + part.Guide)
	}
	for _, tile := range part.Tiles {
		view, err := fs.ReadFile(examples, "tiles/"+tile.Name+".md")
		if err != nil {
			return "", fmt.Errorf("the reference tile %s: %w", tile.Name, err)
		}
		script, err := fs.ReadFile(examples, "tiles/"+tile.Name+".luau")
		if err != nil {
			return "", fmt.Errorf("the reference tile %s: %w", tile.Name, err)
		}
		fmt.Fprintf(&out, "\n##### %s.md and %s.luau\n\n%s.\n\n%s\n%s", tile.Name, tile.Name, tile.Doc, fenced("markdown", string(view)), fenced("luau", string(script)))
	}
	return out.String(), nil
}

func written(part Part) string {
	if part.Written != "" {
		return part.Written
	}
	words := []string{part.Opener()}
	for _, arg := range part.Args {
		if arg.Required {
			words = append(words, arg.Form())
		}
	}
	return strings.Join(words, " ")
}

func fenced(language, text string) string {
	marker := "```"
	for strings.Contains(text, marker) {
		marker += "`"
	}
	return marker + language + "\n" + strings.TrimRight(text, "\n") + "\n" + marker + "\n"
}

func example(examples fs.FS, name string) (string, error) {
	text, err := fs.ReadFile(examples, "views/"+name)
	if err != nil {
		return "", fmt.Errorf("the example of a part: %w", err)
	}
	return fenced("markdown", string(text)), nil
}

func bullets(out *strings.Builder, heading string, items []string) {
	if len(items) == 0 {
		return
	}
	fmt.Fprintf(out, "%s:\n\n", heading)
	for _, item := range items {
		fmt.Fprintf(out, "- %s\n", item)
	}
	out.WriteString("\n")
}

func commandRows(commands []Command) []string {
	rows := make([]string, 0, len(commands))
	for _, command := range commands {
		rows = append(rows, fmt.Sprintf("`%s`: %s. %s", command.Name, command.Doc, drawn(command)))
	}
	return rows
}

func drawn(command Command) string {
	var said []string
	switch {
	case command.Switch:
		said = append(said, fmt.Sprintf("Draws as a switch labeled %q.", command.Label))
	case command.Glyph == "":
		said = append(said, fmt.Sprintf("Draws as the words %q.", command.Label))
	case command.Reveal == ShowsAlways:
		said = append(said, "Draws as an icon always shown on its row.")
	default:
		said = append(said, "Draws as an icon shown while its row is under the pointer or highlighted.")
	}
	if command.Said != "" {
		said = append(said, fmt.Sprintf("Shows `%s` beside the icon.", command.Said))
	}
	if command.HeaderGlyph {
		said = append(said, "Draws as its icon alone in `:::controls`.")
	}
	if command.Confirm != "" {
		said = append(said, fmt.Sprintf("Asks %q first.", command.Confirm))
	}
	return strings.Join(said, " ")
}

func dataSetRows(sets []DataSet) []string {
	rows := make([]string, 0, len(sets))
	for _, set := range sets {
		rows = append(rows, fmt.Sprintf("`%s`: %s. Its fields: %s.", set.Name, set.Doc, set.Fields))
	}
	return rows
}

func namedRows(items []Named) []string {
	rows := make([]string, 0, len(items))
	for _, item := range items {
		rows = append(rows, fmt.Sprintf("`%s`: %s.", item.Name, item.Doc))
	}
	return rows
}
