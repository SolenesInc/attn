package catalog

// Version moves when a kind is added or a prop changes meaning.
const Version = 1

type Type int

const (
	Text Type = iota + 1
	Flag
	Choice
	Date
	Action
	Keys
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
	{Name: "drop", Type: Action, Doc: "the action a drop on the node runs"},
	{Name: "keys", Type: Keys, Doc: "maps a key, such as `Backspace`, `Space`, `Enter`, `Left` or `e`, to the action it runs while the node has the keyboard; the node takes the keyboard when the person presses it or tabs to it"},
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
		{Name: "placeholder", Type: Text, Doc: "the hint shown while it is empty"},
		{Name: "value", Type: Text, Doc: "its text, while the person is not in the field and has not typed in it"},
		{Name: "clears", Type: Flag, Doc: "a submit empties it once the action's outcome is ok"},
	}, Events: []Event{
		{Name: "submit", Fields: "text: what the person typed", Doc: "the person pressed Return"},
	}, Plain: "> then its text, or its placeholder", Rune: true},
	{Name: "button", Summary: "A labelled button.", Props: []Prop{
		{Name: "label", Type: Text, Required: true, Doc: "the button's text"},
		{Name: "look", Type: Choice, Choices: []string{"plain", "primary", "quiet", "danger"}, Doc: "how strongly it draws"},
	}, Events: []Event{
		{Name: "press", Doc: "the person pressed it"},
	}, Plain: "the label in parentheses", Rune: true},
}

func Named(name string) (Kind, bool) {
	for _, kind := range Kinds {
		if kind.Name == name {
			return kind, true
		}
	}
	return Kind{}, false
}
