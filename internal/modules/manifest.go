package modules

import (
	"errors"
	"fmt"
	"path"
	"regexp"
	"slices"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/BurntSushi/toml"

	"github.com/victorarias/attn/internal/filetypes"
)

const ManifestName = "module.toml"

type Place string

const (
	PlaceTile     Place = "tile"
	PlaceSidebar  Place = "sidebar"
	PlaceTitleBar Place = "title-bar"
	PlaceShelf    Place = "shelf"
	PlaceChat     Place = "chat"
)

// At is where a title-bar screen stands in the title bar.
type At string

const (
	AtStart  At = "start"
	AtMiddle At = "middle"
	AtEnd    At = "end"
)

type Effect string

const (
	EffectRead   Effect = "read"
	EffectRecord Effect = "record"
	EffectAct    Effect = "act"
)

type Caller string

const (
	CallerPerson Caller = "person"
	CallerAgent  Caller = "agent"
)

// When is when a program runs: kept running, for each call of its commands, or, for a program that
// runs every so often, only while a screen of its module is shown. It is empty for a program that
// gives every alone.
type When string

const (
	WhenAlways When = "always"
	WhenOnCall When = "on-call"
	WhenShown  When = "shown"
)

type Manifest struct {
	Name     string
	Title    string
	Screens  []Screen
	Data     []Data
	Programs []Program
	Commands []Command
	Events   []Event
}

// A Screen draws in a place with its Luau Script, or draws the surface its module keeps under the
// data name Surface.
type Screen struct {
	Name    string
	Title   string
	Script  string
	Surface string
	Place   Place
	At      At
	Opens   []string
}

// OpensInATile says whether a tile may show the screen: a sidebar screen opens in one too.
func (s Screen) OpensInATile() bool { return s.Place == PlaceTile || s.Place == PlaceSidebar }

// DataIn is where a data name lives.
type DataIn string

const (
	DataAtHome    DataIn = ""
	DataInWindow  DataIn = "window"
	DataInMachine DataIn = "machine"
)

type Data struct {
	Name  string
	In    DataIn
	Saved bool
	Allow []Caller
}

type Program struct {
	Name  string
	Run   []string
	When  When
	Every time.Duration
}

type Command struct {
	Name    string
	Title   string
	Effect  Effect
	Allow   []Caller
	Program string
	Args    *Type
	Result  *Type
}

type Event struct {
	Name  string
	Value *Type
}

func (m Manifest) Scripts() []string {
	scripts := make([]string, 0, len(m.Screens))
	for _, screen := range m.Screens {
		if screen.Script != "" {
			scripts = append(scripts, screen.Script)
		}
	}
	return scripts
}

// Surface says whether a screen draws the data name as its surface, which then changes only
// through a program's surface lines.
func (m Manifest) Surface(name string) bool {
	for _, screen := range m.Screens {
		if screen.Surface == name {
			return true
		}
	}
	return false
}

type rawManifest struct {
	Name    string                `toml:"name"`
	Title   string                `toml:"title"`
	Screen  map[string]rawScreen  `toml:"screen"`
	Data    map[string]rawData    `toml:"data"`
	Program map[string]rawProgram `toml:"program"`
	Command map[string]rawCommand `toml:"command"`
	Event   map[string]rawEvent   `toml:"event"`
}

type rawScreen struct {
	Title   string   `toml:"title"`
	Script  string   `toml:"script"`
	Surface string   `toml:"surface"`
	Place   string   `toml:"place"`
	At      string   `toml:"at"`
	Opens   []string `toml:"opens"`
}

type rawData struct {
	In    *string  `toml:"in"`
	Saved bool     `toml:"saved"`
	Allow []string `toml:"allow"`
}

type rawProgram struct {
	Run   []string `toml:"run"`
	When  string   `toml:"when"`
	Every string   `toml:"every"`
}

type rawCommand struct {
	Title   string   `toml:"title"`
	Effect  string   `toml:"effect"`
	Allow   []string `toml:"allow"`
	Program string   `toml:"program"`
	Args    any      `toml:"args"`
	Result  any      `toml:"result"`
}

type rawEvent struct {
	Value any `toml:"value"`
}

var namePattern = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[a-z][a-z0-9-]{0,63}$`) })

func ValidName(name string) bool { return namePattern().MatchString(name) }

// ReservedName is the root of attn's own data in every screen's store, beside each module's
// own data under the module's name, so no module takes it.
const ReservedName = "attn"

// ParseManifest reads module.toml for the module named name, whose folder holds files.
func ParseManifest(name string, files Files) (Manifest, error) {
	content, ok := files[ManifestName]
	if !ok {
		return Manifest{}, badManifest(inManifest([]string{"the module's folder has none"}))
	}
	var raw rawManifest
	meta, err := toml.Decode(string(content), &raw)
	if err != nil {
		return Manifest{}, badManifest([]Problem{badTOML(err)})
	}
	var problems []string
	for _, key := range meta.Undecoded() {
		if insideType(key) {
			continue
		}
		problems = append(problems, fmt.Sprintf("%s is not a key module.toml takes", key))
	}
	m := Manifest{Name: strings.TrimSpace(raw.Name), Title: strings.TrimSpace(raw.Title)}
	switch {
	case m.Name == "":
		problems = append(problems, "name is required")
	case m.Name == ReservedName:
		problems = append(problems, fmt.Sprintf("name %q is where screens read attn's own data; name the module otherwise", ReservedName))
	case m.Name != name:
		problems = append(problems, fmt.Sprintf("name is %q, but the folder is %q", m.Name, name))
	}
	if m.Title == "" {
		problems = append(problems, "title is required")
	}
	for _, key := range sortedKeys(raw.Screen) {
		screen, at := raw.Screen[key], "screen."+key
		problems = append(problems, badKey(at, key)...)
		parsed := Screen{Name: key, Title: strings.TrimSpace(screen.Title), Surface: strings.TrimSpace(screen.Surface), Place: Place(strings.TrimSpace(screen.Place))}
		if strings.TrimSpace(screen.Script) != "" {
			parsed.Script = path.Clean(strings.TrimSpace(screen.Script))
		}
		switch {
		case parsed.Surface != "" && parsed.Script != "":
			problems = append(problems, at+": give script or surface, not both")
		case parsed.Surface != "":
			if data, declared := raw.Data[parsed.Surface]; !declared {
				problems = append(problems, fmt.Sprintf("%s: surface %q is not a [data] the module declares", at, parsed.Surface))
			} else if data.In != nil {
				problems = append(problems, fmt.Sprintf("%s: surface %q is data with in = %q, and a program draws a surface only in data at the home", at, parsed.Surface, *data.In))
			}
		case parsed.Script == "":
			problems = append(problems, at+": script or surface is required: a .luau file, or the [data] a program draws")
		case !strings.HasSuffix(parsed.Script, ".luau"):
			problems = append(problems, fmt.Sprintf("%s: script %q is not a .luau file", at, screen.Script))
		case !files.Has(parsed.Script):
			problems = append(problems, fmt.Sprintf("%s: script %q is not in the module's folder", at, screen.Script))
		}
		switch parsed.Place {
		case PlaceTile, PlaceSidebar, PlaceTitleBar, PlaceShelf, PlaceChat:
		default:
			problems = append(problems, fmt.Sprintf("%s: place %q is not tile, sidebar, title-bar, shelf or chat", at, screen.Place))
		}
		switch spot := At(strings.TrimSpace(screen.At)); {
		case parsed.Place != PlaceTitleBar && spot != "":
			problems = append(problems, fmt.Sprintf("%s: at is for a title-bar screen, not a %s one", at, parsed.Place))
		case parsed.Place != PlaceTitleBar:
		case spot == "":
			parsed.At = AtEnd
		case spot == AtStart || spot == AtMiddle || spot == AtEnd:
			parsed.At = spot
		default:
			problems = append(problems, fmt.Sprintf("%s: at %q is not start, middle or end", at, screen.At))
		}
		opens, bad := parseOpens(at, parsed.Place, screen.Opens)
		parsed.Opens, problems = opens, append(problems, bad...)
		m.Screens = append(m.Screens, parsed)
	}
	for _, key := range sortedKeys(raw.Data) {
		data, at := raw.Data[key], "data."+key
		problems = append(problems, badKey(at, key)...)
		if data.In != nil {
			in := DataIn(strings.TrimSpace(*data.In))
			if in != DataInWindow && in != DataInMachine {
				problems = append(problems, fmt.Sprintf("%s: in %q is not window or machine; leave in out for data at the home", at, *data.In))
			}
			for _, homeOnly := range []string{"saved", "allow"} {
				if meta.IsDefined("data", key, homeOnly) {
					problems = append(problems, fmt.Sprintf("%s: %s is for data at the home; leave it out with in = %q", at, homeOnly, *data.In))
				}
			}
			m.Data = append(m.Data, Data{Name: key, In: in})
			continue
		}
		parsed := Data{Name: key, Saved: data.Saved, Allow: []Caller{CallerPerson}}
		if data.Allow != nil {
			allow, bad := parseCallers(at, data.Allow)
			parsed.Allow, problems = allow, append(problems, bad...)
		}
		m.Data = append(m.Data, parsed)
	}
	for _, key := range sortedKeys(raw.Program) {
		program, at := raw.Program[key], "program."+key
		problems = append(problems, badKey(at, key)...)
		parsed := Program{Name: key, Run: program.Run}
		if len(program.Run) == 0 || strings.TrimSpace(program.Run[0]) == "" {
			problems = append(problems, at+": run is required, as the command and its arguments")
		}
		when, every := When(strings.TrimSpace(program.When)), strings.TrimSpace(program.Every)
		switch when {
		case "", WhenAlways, WhenOnCall, WhenShown:
			parsed.When = when
		default:
			problems = append(problems, fmt.Sprintf("%s: when %q is not always, on-call or shown", at, program.When))
		}
		switch {
		case every != "" && (when == WhenAlways || when == WhenOnCall):
			problems = append(problems, fmt.Sprintf("%s: give when = %q or every, not both", at, when))
		case every != "":
			interval, err := time.ParseDuration(every)
			if err != nil || interval <= 0 {
				problems = append(problems, fmt.Sprintf("%s: every %q is not a duration such as 1m", at, program.Every))
			}
			parsed.Every = interval
		case when == "":
			problems = append(problems, at+": give when = \"always\", when = \"on-call\" or every, such as every = \"1m\"")
		case when == WhenShown:
			problems = append(problems, at+": when = \"shown\" needs every, such as every = \"1m\"")
		}
		m.Programs = append(m.Programs, parsed)
	}
	for _, key := range sortedKeys(raw.Command) {
		command, at := raw.Command[key], "command."+key
		problems = append(problems, badKey(at, key)...)
		parsed := Command{Name: key, Title: strings.TrimSpace(command.Title), Effect: Effect(strings.TrimSpace(command.Effect)), Program: strings.TrimSpace(command.Program)}
		switch parsed.Effect {
		case EffectRead, EffectRecord, EffectAct:
		default:
			problems = append(problems, fmt.Sprintf("%s: effect %q is not read, record or act", at, command.Effect))
		}
		if len(command.Allow) == 0 {
			problems = append(problems, at+": allow is required, such as allow = [\"person\"]")
		}
		allow, bad := parseCallers(at, command.Allow)
		parsed.Allow, problems = allow, append(problems, bad...)
		if parsed.Program != "" && raw.Program[parsed.Program].Run == nil {
			problems = append(problems, fmt.Sprintf("%s: program %q is not declared", at, parsed.Program))
		}
		if command.Args != nil {
			args, bad := parseType(at+": args", command.Args)
			if len(bad) == 0 && args.Kind != TypeTable {
				bad = []string{at + ": args is a table of names to types, such as args = { path = \"string\" }"}
			}
			parsed.Args, problems = &args, append(problems, bad...)
		}
		if command.Result != nil {
			result, bad := parseType(at+": result", command.Result)
			parsed.Result, problems = &result, append(problems, bad...)
		}
		m.Commands = append(m.Commands, parsed)
	}
	events, bad := parseEvents(raw.Event)
	m.Events, problems = events, append(problems, bad...)
	if len(problems) > 0 {
		return Manifest{}, badManifest(inManifest(problems))
	}
	return m, nil
}

func insideType(key toml.Key) bool {
	if len(key) <= 3 {
		return false
	}
	return key[0] == "command" && (key[2] == "args" || key[2] == "result") || key[0] == "event" && key[2] == "value"
}

func parseEvents(raw map[string]rawEvent) (events []Event, problems []string) {
	for _, key := range sortedKeys(raw) {
		at := "event." + key
		problems = append(problems, badKey(at, key)...)
		event := Event{Name: key}
		if declared := raw[key].Value; declared != nil {
			value, bad := parseType(at+": value", declared)
			event.Value, problems = &value, append(problems, bad...)
		}
		events = append(events, event)
	}
	return events, problems
}

// badTOML places the parser's error by the "toml: line 3" it begins with: only a syntax error
// carries the line as a field, and a value of the wrong type names it in the text alone.
func badTOML(err error) Problem {
	problem := Problem{File: ManifestName, Text: strings.TrimPrefix(err.Error(), "toml: ")}
	if _, err := fmt.Sscanf(problem.Text, "line %d", &problem.Line); err == nil {
		problem.Text = strings.TrimLeft(strings.TrimPrefix(problem.Text, fmt.Sprintf("line %d", problem.Line)), ": ")
	}
	return problem
}

func parseOpens(at string, place Place, raw []string) (fileTypes, problems []string) {
	if len(raw) > 0 && place != PlaceTile && place != PlaceSidebar {
		return nil, []string{at + ": opens is only for a tile or sidebar screen"}
	}
	for _, fileType := range raw {
		if fileType == "" || filetypes.Of("file."+fileType) != fileType {
			problems = append(problems, fmt.Sprintf("%s: opens %q is not a lower-case extension without its dot, such as csv", at, fileType))
			continue
		}
		if !slices.Contains(fileTypes, fileType) {
			fileTypes = append(fileTypes, fileType)
		}
	}
	return fileTypes, problems
}

func parseCallers(at string, raw []string) (callers []Caller, problems []string) {
	for _, allow := range raw {
		switch caller := Caller(strings.TrimSpace(allow)); caller {
		case CallerPerson, CallerAgent:
			callers = append(callers, caller)
		default:
			problems = append(problems, fmt.Sprintf("%s: allow %q is not person or agent", at, allow))
		}
	}
	return callers, problems
}

func (m Manifest) DataNamed(name string) (Data, bool) {
	for _, data := range m.Data {
		if data.Name == name {
			return data, true
		}
	}
	return Data{}, false
}

// HomeData is the data name when the home holds it.
func (m Manifest) HomeData(name string) (Data, bool) {
	data, ok := m.DataNamed(name)
	return data, ok && data.In == DataAtHome
}

func (m Manifest) ProgramNamed(name string) (Program, bool) {
	for _, program := range m.Programs {
		if program.Name == name {
			return program, true
		}
	}
	return Program{}, false
}

func (m Manifest) CommandsForPerson() []Command {
	var offered []Command
	for _, command := range m.Commands {
		if command.Title != "" && command.Program != "" && slices.Contains(command.Allow, CallerPerson) && command.runsWithoutArgs() {
			offered = append(offered, command)
		}
	}
	return offered
}

func (c Command) runsWithoutArgs() bool {
	return c.Args == nil || !slices.ContainsFunc(c.Args.Fields, func(field Field) bool { return !field.Optional })
}

func (m Manifest) CommandNamed(name string) (Command, bool) {
	for _, command := range m.Commands {
		if command.Name == name {
			return command, true
		}
	}
	return Command{}, false
}

func (m Manifest) EventNamed(name string) (Event, bool) {
	at := slices.IndexFunc(m.Events, func(event Event) bool { return event.Name == name })
	if at < 0 {
		return Event{}, false
	}
	return m.Events[at], true
}

func (e Event) CheckValue(value []byte) error {
	switch {
	case e.Value == nil && value == nil:
		return nil
	case e.Value == nil:
		return refused(CodeBadValue, "module.toml declares no value for it")
	case value == nil:
		return refused(CodeBadValue, "value is missing; it must be %s", e.Value.noun())
	}
	return e.Value.CheckJSON("value", value)
}

func (m Manifest) refuseCallsToTimedPrograms() error {
	var problems []string
	for _, command := range m.Commands {
		if program, ok := m.ProgramNamed(command.Program); ok && program.Every > 0 {
			problems = append(problems, fmt.Sprintf("command.%s: program %q runs every %s and takes no calls; give it when = \"on-call\" to start it for each call, or when = \"always\"", command.Name, program.Name, program.Every))
		}
	}
	if len(problems) > 0 {
		return badManifest(inManifest(problems))
	}
	return nil
}

func badKey(at, key string) []string {
	if ValidName(key) {
		return nil
	}
	return []string{fmt.Sprintf("%s: %q is not a name of lowercase letters, digits and dashes", at, key)}
}

func sortedKeys[V any](m map[string]V) []string {
	keys := make([]string, 0, len(m))
	for key := range m {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

const (
	CodeNotFound      = "not_found"
	CodeBadName       = "bad_name"
	CodeBadManifest   = "bad_manifest"
	CodeBadScript     = "bad_script"
	CodeBadFolder     = "bad_folder"
	CodeExists        = "exists"
	CodeNothingToUndo = "nothing_to_undo"
	CodeNotBuiltIn    = "not_built_in"
	CodeBuiltIn       = "built_in"
	CodeNoChecker     = "no_checker"
	CodeNotDeclared   = "not_declared"
	CodeBadPath       = "bad_path"
	CodeBadValue      = "bad_value"
	CodeNotAllowed    = "not_allowed"
	CodeNotRunning    = "not_running"
	CodeTooLarge      = "too_large"
	CodeStalePull     = "stale_pull"
	CodeNotSaved      = "not_saved"
)

type Refusal struct {
	Code     string
	Message  string
	Problems []Problem
}

func (r *Refusal) Error() string { return r.Message }

func refused(code, format string, args ...any) *Refusal {
	return &Refusal{Code: code, Message: fmt.Sprintf(format, args...)}
}

func AsRefusal(err error) (*Refusal, bool) {
	var r *Refusal
	ok := errors.As(err, &r)
	return r, ok
}
