package catalog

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
	Bound
	Count
)

type Prop struct {
	Name     string
	Type     Type
	Required bool
	Choices  []string
}

type Event struct {
	Name string
}

type Kind struct {
	Name     string
	Children bool
	Props    []Prop
	Events   []Event
}

func Named(name string) (Kind, bool) {
	for _, kind := range Kinds {
		if kind.Name == name {
			return kind, true
		}
	}
	return Kind{}, false
}
