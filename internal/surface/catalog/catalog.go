package catalog

// Version moves when a kind is added or a prop changes meaning.
const Version = 2

type Type int

const (
	Text Type = iota + 1
	Flag
	Choice
	Date
	Action
	Keys
	TextList
	Rows
)

type Prop struct {
	Name     string
	Type     Type
	Required bool
	Choices  []string
	Doc      string
}

type Event struct {
	Name   string
	Fields string
	Doc    string
}

type Kind struct {
	Name     string
	Summary  string
	Children bool
	Props    []Prop
	Events   []Event
	Plain    string
	// Rune means a Luau screen already calls ui.<name> as Rune or attn defines it, with its own
	// props; the surface draws the kind with the same parts.
	Rune bool
}

var Tones = []string{"normal", "muted", "accent", "success", "warning", "error"}

var Gaps = []string{"none", "small", "normal", "large"}

var tone = Prop{Name: "tone", Type: Choice, Choices: Tones, Doc: "what the text means, which sets its colour in both themes"}

var gap = Prop{Name: "gap", Type: Choice, Choices: Gaps, Doc: "the room between its children"}

// Common props every kind takes.
var Common = []Prop{
	{Name: "drag", Type: Flag, Doc: "the person may drag the node onto a node that takes a drop. attn draws the drag"},
	{Name: "file", Type: Text, Doc: "the full path of a file on the home's machine: the person drags the node into another app as a copy of that file, and on a phone a press opens it. Not on a node with `drag`"},
	{Name: "drop", Type: Action, Doc: "the action a drop on the node runs"},
	{Name: "keys", Type: Keys, Doc: "maps a key, such as `Backspace`, `Space`, `Enter`, `Left` or `e`, to the action it runs while the node has the keyboard; the node takes the keyboard when the person presses it or tabs to it. A phone has no such keys, so give each key's action a button too"},
}

// KeyFields is what a key's action hears.
const KeyFields = "`key`, the key's name as `keys` gives it"

// DropFields is what a drop's action hears.
const DropFields = "`dragged`, the dropped node's id, and `before`, the id of the child it landed before, absent at the end"

var Kinds = []Kind{
	{Name: "row", Summary: "Its children side by side, along their tops.", Children: true, Props: []Prop{gap}, Plain: "its children on one line, two spaces apart", Rune: true},
	{Name: "col", Summary: "Its children one below the other, under an optional heading.", Children: true, Props: []Prop{
		{Name: "head", Type: Text, Doc: "the heading above its children"},
		gap,
		{Name: "list", Type: Flag, Doc: "its children are a long list: attn draws only those near the view"},
		{Name: "well", Type: Flag, Doc: "draws its heading and children in attn's tonal well, as a board's lane"},
		{Name: "grow", Type: Flag, Doc: "takes an equal share of the width its row has left, as each lane of a board does"},
	}, Plain: "its heading, then each child on its own line", Rune: true},
	{Name: "card", Summary: "Its children on attn's raised card.", Children: true, Events: []Event{
		{Name: "press", Doc: "the person pressed the card"},
	}, Plain: "its children, indented under a line of dashes"},
	{Name: "text", Summary: "Text that wraps.", Props: []Prop{
		{Name: "text", Type: Text, Required: true, Doc: "the text"},
		tone,
	}, Plain: "the text", Rune: true},
	{Name: "md", Summary: "Markdown: prose, lists, links and code. Keep it short: a long text that grows, such as a log, goes in a col of text nodes, one a line, which attn draws as fast at any length.", Props: []Prop{
		{Name: "text", Type: Text, Required: true, Doc: "the markdown"},
	}, Plain: "the markdown as written"},
	{Name: "badge", Summary: "A short label in a pill, such as a tag.", Props: []Prop{
		{Name: "text", Type: Text, Required: true, Doc: "the label"},
		tone,
	}, Plain: "the label in brackets"},
	{Name: "date", Summary: "A day, drawn short, such as Mar 1.", Props: []Prop{
		{Name: "value", Type: Date, Required: true, Doc: "the day, as YYYY-MM-DD"},
		tone,
	}, Plain: "the day as YYYY-MM-DD"},
	{Name: "check", Summary: "A mark the person checks and unchecks.", Props: []Prop{
		{Name: "checked", Type: Flag, Doc: "the mark is checked"},
		{Name: "label", Type: Text, Doc: "the text beside the mark"},
	}, Events: []Event{
		{Name: "change", Fields: "checked: the mark the person set", Doc: "the person checked or unchecked it"},
	}, Plain: "[x] or [ ], then its label"},
	{Name: "field", Summary: "One line the person types in.", Props: []Prop{
		{Name: "label", Type: Text, Doc: "the heading above the field"},
		{Name: "placeholder", Type: Text, Doc: "the hint shown while it is empty"},
		{Name: "value", Type: Text, Doc: "its text, while the person is not in the field and has not typed in it"},
		{Name: "clears", Type: Flag, Doc: "a submit empties it once the action's outcome is ok"},
	}, Events: []Event{
		{Name: "submit", Fields: "text: what the person typed", Doc: "the person pressed Return"},
	}, Plain: "its label, then > and its text or placeholder", Rune: true},
	{Name: "button", Summary: "A labelled button.", Props: []Prop{
		{Name: "label", Type: Text, Required: true, Doc: "the button's text"},
		{Name: "look", Type: Choice, Choices: []string{"plain", "primary", "quiet", "danger"}, Doc: "how strongly it draws"},
	}, Events: []Event{
		{Name: "press", Doc: "the person pressed it"},
	}, Plain: "the label in parentheses", Rune: true},
	{Name: "form", Summary: "Groups fields, checks and choices into one submit.", Children: true, Props: []Prop{
		gap,
		{Name: "submit", Type: Text, Doc: "the label of the form's submit button; leave out when a button inside submits the form"},
	}, Events: []Event{
		{Name: "submit", Fields: "values: each input node's value under the form, by its id", Doc: "the person submitted the form"},
	}, Plain: "its children, each on its own line"},
	{Name: "choice", Summary: "A question where the person picks one choice, or several with multiple.", Props: []Prop{
		{Name: "label", Type: Text, Doc: "the question above the choices"},
		{Name: "options", Type: TextList, Required: true, Doc: "the choices the person picks from"},
		{Name: "multiple", Type: Flag, Doc: "the person may pick any number of choices instead of one"},
		{Name: "value", Type: Text, Doc: "the choice picked at first"},
		{Name: "recommended", Type: Text, Doc: "the choice marked as recommended"},
	}, Events: []Event{
		{Name: "change", Fields: "value: the picked choice, or values when multiple is true", Doc: "the person changed their pick"},
	}, Plain: "its label, then numbered choices with (*) or [x] on picked ones"},
	{Name: "steps", Summary: "Shows its children one item at a time, with progress, Keep/Skip keys (Enter, s, Left, Right), and a summary before sending.", Children: true, Props: []Prop{
		{Name: "submit", Type: Text, Doc: "the label of the send button on the summary step (Send answers by default)"},
	}, Events: []Event{
		{Name: "submit", Fields: "items: each child's verdict (kept, skipped or unseen) and answers by child id; values: all input values by node id", Doc: "the person sent their answers from the summary step"},
	}, Plain: "each child under a numbered 1/N..N/N header"},
	{Name: "facts", Summary: "Label and value pairs, aligned in two columns.", Props: []Prop{
		{Name: "rows", Type: Rows, Required: true, Doc: "pairs of [label, value] text"},
	}, Plain: "each label: value on its own line"},
	{Name: "table", Summary: "Rows of cells under column headings.", Props: []Prop{
		{Name: "caption", Type: Text, Doc: "an optional heading above the table"},
		{Name: "head", Type: TextList, Required: true, Doc: "the column headings"},
		{Name: "rows", Type: Rows, Required: true, Doc: "the rows, each a list of cell strings"},
	}, Plain: "an aligned table of its headings and rows"},
	{Name: "media", Summary: "A picture or an audio clip from a file path.", Props: []Prop{
		{Name: "src", Type: Text, Required: true, Doc: "the path to a picture (PNG, JPEG, GIF, WebP, BMP, TIFF, SVG) or audio clip (MP3, WAV, OGG, FLAC, M4A, AAC)"},
		{Name: "alt", Type: Text, Doc: "what the media shows, drawn when the file cannot be shown and in the plain form"},
		{Name: "caption", Type: Text, Doc: "a caption below the media"},
	}, Plain: "[media: alt or src] and its caption"},
}

func Named(name string) (Kind, bool) {
	for _, kind := range Kinds {
		if kind.Name == name {
			return kind, true
		}
	}
	return Kind{}, false
}
