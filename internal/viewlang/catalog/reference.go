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
// view files the reference shows, by the names the catalog gives them.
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
	out.WriteString("A view is a markdown file that attn draws in a tile. Write one when the user should check, compare or choose things, answer about each of many items, or watch something that changes, such as a CI run. Open it beside you with `attn open <file.md>`, and when the user sends, their answers come back to you as one message.\n\n")
	out.WriteString("A view holds prose and parts. A part opens with `:::name` and its arguments on a line of their own, and closes with a line that holds only `:::`. A part that holds other parts opens with four colons and closes with `::::`. Put an argument's value in quotes when it holds a space, as in `run=\"scripts/weather.sh Stockholm\"`.\n\n")
	out.WriteString("A view's data is what its `:::data` parts provide. In a part, `{field}` is a value from that data, a field inside a field is written `{ci.state}`, and `{field|format}` draws the value in a format. In a list, a table or a four-colon part, `{field}` is a field of each item.\n\n")
	fmt.Fprintf(&out, "This is language version %d. When attn keeps a view, it writes `<!-- attn-view %d -->` on the view's first line. Do not write that line in a view for one task: a view without it is read as the current version.\n\n", Language, Language)
	out.WriteString("Below, Keys are the keys the user presses on a part, and Reports is what the part adds to the answers the user sends back to the agent that opened the view.\n\n")
	out.WriteString("When the user sends, attn writes the answers to `<view>.responses.json` beside the view and types one line into your conversation that sums them up and names the file. In the file, `path` names the view, `answers` holds the answers outside `::::each` and `::::one-by-one` by the question's name, and `rows` holds each item's answers by the item's `id`, or by its place from 1 when it has none. A choice is its label, a `question-multi` answer is a list of labels, a written answer is its text, and a `question-file` answer is a list with one entry per file, each telling you to save the file with `attn agent attachment <id> --out <path>`. A `one-by-one` item also has a `verdict`: `kept`, `changed` when the user rewrote a `Value:` text, or `skipped`. Items the user never reached are left out. The user can send again, and the file then holds every answer so far.\n\n")
	out.WriteString("## Parts\n\n| Part | Written | Draws |\n|---|---|---|\n")
	for _, part := range Parts {
		fmt.Fprintf(&out, "| %s | `%s` | %s |\n", part.Name, written(part), strings.ReplaceAll(part.Summary, "|", "\\|"))
	}
	out.WriteString("\nDo not name a part `script`: attn reserves the name and refuses it.\n\n## Example\n\n")
	whole, err := example(examples, "check-transcripts.md")
	if err != nil {
		return "", err
	}
	out.WriteString(whole)
	out.WriteString("\n## Views on Home\n\n")
	out.WriteString("Home's tiles are views. attn ships three: `attn`, which holds the brand and what's new, `sessions` and `pull-requests`. A kept view is one that attn stores in the profile under a name, with every version. Only attn writes a kept view or one of its own, so when the user asks you to change what a view on Home shows, edit a copy and hand it back:\n\n")
	out.WriteString("1. `attn view export <view>` gives you a copy of its newest version. The view file's first line is the export's stamp: keep it.\n")
	out.WriteString("2. Edit the copy. `attn open <file.md>` shows it beside you, and `attn view read --path <file.md>` gives its problems and the values it shows now, because you cannot see the tile.\n")
	out.WriteString("3. `attn view edit <view> --from <dir> -m \"<what changed>\"` saves the copy as the view's next version, and every tile that shows the view draws it. attn refuses a copy with problems, or one exported before the newest version, and then saves nothing.\n\n")
	out.WriteString("`attn view restore <view>` undoes an edit, and `attn view fork <view> --name <name>` makes a copy with a name of its own. `attn view keep <file.md> --name <name>` keeps a view you wrote. `attn view show <view>` and `attn view hide <view>` put a view on Home or take it off. `attn view --help` lists every view command.\n")
	out.WriteString("\n## Where a view's values come from\n\nEach `:::data` part names one source. A `:::data` part without `as=` puts its values at the top of the view's data, and with `as=` they appear under that field. Two parts cannot use the same field. A store's values appear under the store's name. The `data` part's page lists the arguments.\n\n")
	out.WriteString("Opening a view runs nothing. The tile names each command of `run=` and `:::commands`, and waits until the user presses `r` to start them. When a command line or the script it names changes, attn stops that command and waits for the user again.\n\n")
	bullets(&out, "attn's data sets, for `attn=`", dataSetRows(DataSets))
	bullets(&out, "The types of a store's fields", namedRows(StoreTypes))
	bullets(&out, "The formats, written `{field|format}`", namedRows(Formats))
	out.WriteString("## Commands a view can run\n\nA row's `press:`, `controls:` and `group-controls:` slots, `:::controls` and `:::entry` name commands, such as `press: open`. One of attn's commands shows on a row only where the row's `commands` lists it.\n\n")
	bullets(&out, "attn's commands", commandRows(Commands))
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
	bullets(&out, "The commands of a view with a store, such as `press: toggle done` and `:::entry add text`", store)
	out.WriteString("A view defines its own commands in `:::commands`. Each is a program and its arguments, run on the view's machine in the view's folder and never through a shell. Fields such as `{id}` in its arguments take the values of the row whose control the user pressed, and each reaches the program as one argument, whatever characters it holds. `:::entry` gives it the typed text as its last argument. `confirm=\"Rerun {name}?\"` before the program asks the user first. The command runs only once the user starts the view's commands with `r` on its tile, and its control shows while it runs, and whether it finished or failed. Each control outside a `::::one-by-one` shows the letter that runs it: the first letter of its command's name that the tile does not already use (j, k, r, e, s, f, x) and no command before it in the view took, so `rerun` is u. A row's control runs on the highlighted row, and a `:::controls` control from anywhere in the view. A `:::entry` outside `::::each` shows its letter the same way, and the letter puts the keyboard in its line, which Escape leaves. A view's own command cannot take the name of one of attn's commands or of a store's commands.\n\n")
	out.WriteString("`attn view guide <part>` gives one part's page: its arguments, slots, keys, what it reports and an example.\n")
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
		out.WriteString("It goes at the top level of a view, not inside a four-colon part.\n\n")
	}
	text, err := example(examples, part.Example)
	if err != nil {
		return "", err
	}
	out.WriteString(text)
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

func fence(text string) string {
	marker := "```"
	for strings.Contains(text, marker) {
		marker += "`"
	}
	return marker + "markdown\n" + strings.TrimRight(text, "\n") + "\n" + marker + "\n"
}

func example(examples fs.FS, name string) (string, error) {
	text, err := fs.ReadFile(examples, name)
	if err != nil {
		return "", fmt.Errorf("the example of a part: %w", err)
	}
	return fence(string(text)), nil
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
		said = append(said, fmt.Sprintf("It draws as a switch, %q.", command.Label))
	case command.Glyph == "":
		said = append(said, fmt.Sprintf("It draws as the words %q.", command.Label))
	case command.Reveal == ShowsAlways:
		said = append(said, "It draws as an icon that always shows on its row.")
	default:
		said = append(said, "It draws as an icon that shows while its row is under the pointer or highlighted.")
	}
	if command.Said != "" {
		said = append(said, fmt.Sprintf("Beside the icon it says `%s`.", command.Said))
	}
	if command.HeaderGlyph {
		said = append(said, "In `:::controls` it draws as its icon alone.")
	}
	if command.Confirm != "" {
		said = append(said, fmt.Sprintf("It asks %q first.", command.Confirm))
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
