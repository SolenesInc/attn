package rustvalues

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/modules"
)

const moduleValues = "../../rust/attn-modules/testdata/"

func list[T any](items []T) []T {
	if items == nil {
		return []T{}
	}
	return items
}

func refusal(err error) any {
	if err == nil {
		return nil
	}
	if refused, ok := modules.AsRefusal(err); ok {
		return map[string]any{"code": refused.Code, "message": refused.Message, "problems": list(refused.Problems)}
	}
	return map[string]any{"error": err.Error()}
}

func byteList(text string) []int {
	bytes := []int{}
	for _, b := range []byte(text) {
		bytes = append(bytes, int(b))
	}
	return bytes
}

func dumpManifest(m modules.Manifest) any {
	screens, data, programs, commands, events := []any{}, []any{}, []any{}, []any{}, []any{}
	for _, s := range m.Screens {
		screens = append(screens, map[string]any{"name": s.Name, "title": s.Title, "script": s.Script, "surface": s.Surface, "place": s.Place, "at": s.At, "opens": list(s.Opens)})
	}
	for _, d := range m.Data {
		data = append(data, map[string]any{"name": d.Name, "in": d.In, "saved": d.Saved, "allow": list(d.Allow)})
	}
	for _, p := range m.Programs {
		programs = append(programs, map[string]any{"name": p.Name, "run": list(p.Run), "when": p.When, "every": p.Every.Nanoseconds()})
	}
	for _, c := range m.Commands {
		command := map[string]any{"name": c.Name, "title": c.Title, "effect": c.Effect, "allow": list(c.Allow), "program": c.Program, "args": nil, "result": nil}
		if c.Args != nil {
			command["args"] = c.Args.Declared()
		}
		if c.Result != nil {
			command["result"] = c.Result.Declared()
		}
		commands = append(commands, command)
	}
	for _, e := range m.Events {
		event := map[string]any{"name": e.Name, "value": nil}
		if e.Value != nil {
			event["value"] = e.Value.Declared()
		}
		events = append(events, event)
	}
	forPerson := []string{}
	for _, c := range m.CommandsForPerson() {
		forPerson = append(forPerson, c.Name)
	}
	return map[string]any{"name": m.Name, "title": m.Title, "screens": screens, "data": data, "programs": programs, "commands": commands, "events": events, "forPerson": forPerson}
}

func manifestCases() []string {
	const head = "name = \"board\"\ntitle = \"Board\"\n"
	program := head + "[program.p]\nrun = [\"x\"]\nwhen = \"always\"\n"
	command := head + "[command.go]\neffect = \"read\"\nallow = [\"agent\"]\n"
	screen := head + "[screen.a]\nscript = \"board.luau\"\n"
	return []string{
		"", head, "name = \"other\"\ntitle = \"Board\"\n", "name = \"board\"\n", "name = \"attn\"\ntitle = \"Board\"\n",
		"name = \"  board \"\ntitle = \" Board \"\n",
		head + "colour = \"red\"\n", head + "[extra]\na = 1\n[extra.more]\nb = 2\n", head + "[[rows]]\na = 1\n",
		head + "[screen.board]\nscript = \"board.luau\"\nplace = \"tile\"\n[screen.view]\nsurface = \"cards\"\nplace = \"sidebar\"\nopens = [\"csv\", \"md\", \"csv\"]\n[data.cards]\nsaved = true\nallow = [\"person\", \"agent\"]\n",
		head + "[program.sync]\nrun = [\"./sync.sh\"]\nwhen = \"always\"\n[program.poll]\nrun = [\"./poll.sh\", \"--quiet\"]\nevery = \"5m\"\n[program.watch]\nrun = [\"./watch.sh\"]\nevery = \"90s\"\nwhen = \"shown\"\n[program.send]\nrun = [\"./send.sh\"]\nwhen = \"on-call\"\n[command.archive]\ntitle = \"Archive\"\neffect = \"act\"\nallow = [\"person\", \"agent\"]\nprogram = \"sync\"\n[command.reply]\neffect = \"record\"\nallow = [\"person\"]\nprogram = \"send\"\n",
		head + "[screen.board]\nplace = \"window\"\n", head + "[screen.board]\n",
		head + "[data.cards]\n[screen.a]\nscript = \"board.luau\"\nsurface = \"cards\"\nplace = \"tile\"\n[screen.b]\nsurface = \"missing\"\nplace = \"chat\"\n",
		head + "[screen.a]\nscript = \"gone.luau\"\nplace = \"tile\"\n[screen.b]\nscript = \"b.lua\"\nplace = \"tile\"\n[screen.c]\nscript = \"./sub/../board.luau\"\nplace = \"tile\"\n",
		head + "[data.Cards]\n[screen.\"a b\"]\nscript = \"board.luau\"\nplace = \"tile\"\n",
		head + "[program.sync]\nrun = [\"x\"]\nwhen = \"always\"\nevery = \"1m\"\n",
		head + "[program.sync]\nrun = [\"x\"]\nwhen = \"shown\"\n", head + "[program.sync]\nrun = [\"x\"]\n",
		head + "[program.sync]\nrun = [\"x\"]\nwhen = \"lazy\"\n", head + "[program.sync]\nevery = \"often\"\n",
		head + "[program.sync]\nrun = [\"  \"]\nevery = \"0s\"\n", head + "[program.sync]\nrun = []\nevery = \"-1m\"\n",
		head + "[program.sync]\nrun = [\"x\"]\nevery = \"1h2m3.5s\"\n",
		head + "[command.go]\neffect = \"write\"\nallow = [\"robot\"]\nprogram = \"none\"\n",
		head + "[program.p]\nwhen = \"always\"\n[command.go]\neffect = \"read\"\nallow = [\"agent\"]\nprogram = \"p\"\n",
		head + "[data.cards]\nallow = [\"robot\"]\n", head + "[data.cards]\nallow = []\n",
		head + "[data.filter]\nin = \"window\"\n[data.folded]\nin = \"machine\"\n", head + "[data.filter]\nin = \"home\"\n",
		head + "[data.filter]\nin = \"window\"\nsaved = true\n[data.folded]\nin = \"machine\"\nallow = [\"person\"]\n",
		head + "[data.cards]\nin = \"window\"\n[screen.a]\nsurface = \"cards\"\nplace = \"tile\"\n",
		command + "args = { path = \"string\", \"limit?\" = \"integer\", at = { x = \"number\" } }\nresult = [{ id = \"string\", tags = [\"string\"], \"done?\" = \"boolean\" }]\n",
		command + "args = { path = \"text\", at = { x = 1 }, id = \"string\", \"id?\" = \"string\" }\nresult = [\"string\", \"integer\"]\n",
		command + "args = \"string\"\n", command + "args = 1.5\n", command + "args = true\n",
		command + "args = {}\nresult = []\n", command + "args = { \"?\" = \"string\", \"\" = \"string\" }\n",
		command + "[command.go.args]\npath = \"string\"\n[command.go.args.at]\nx = \"number\"\n[[command.go.result]]\nid = \"string\"\n",
		head + "[event.selected]\nvalue = { path = \"string\", at = { x = \"number\" } }\n[event.refreshed]\n",
		head + "[event.Selected]\nkind = \"x\"\n[event.moved]\nvalue = { path = \"text\" }\n",
		head + "[command.go]\neffect = \"read\"\n", head + "[data.cards]\nkeep = true\n", head + "[data.cards]\nby = [\"person\"]\n",
		program + "start = \"always\"\n",
		screen + "place = \"tile\"\nat = \"start\"\n[screen.b]\nscript = \"board.luau\"\nplace = \"title-bar\"\nat = \"left\"\n",
		screen + "place = \"shelf\"\n", screen + "place = \"shelf\"\nat = \"middle\"\nopens = [\"csv\"]\n",
		screen + "place = \"title-bar\"\n[screen.b]\nscript = \"board.luau\"\nplace = \"title-bar\"\nat = \"middle\"\n",
		screen + "place = \"chat\"\nopens = [\"csv\"]\n", screen + "place = \"tile\"\nopens = [\"CSV\", \".md\", \"\", \"tar.gz\"]\n",
		"Name = \"board\"\nTITLE = \"Board\"\n[Screen.a]\nScript = \"board.luau\"\nPLACE = \"tile\"\n",
		"name = 1\ntitle = \"Board\"\n", head + "screen = \"x\"\n", head + "[screen]\na = 1\n", head + "data = 1\n",
		head + "[screen.a]\nplace = 1\n", head + "[data.x]\nsaved = \"yes\"\n", head + "[data.x]\nallow = \"person\"\n",
		head + "[program.p]\nrun = \"x\"\n", head + "[program.p]\nrun = [1]\n", screen + "opens = [true]\n",
		screen + "title = [\"a\"]\n", screen + "title = { a = \"b\" }\n", head + "title2 = 1979-05-27T07:32:00Z\n",
		head + "data.cards.saved = true\n", head + "data = { cards = { saved = true } }\n",
		head + "[[screen]]\nscript = \"board.luau\"\n", head + "[[screen.a]]\nscript = \"board.luau\"\n",
		head + "\"a b\".c = 1\n",
		head + "screen.a.title.x = 1\n", head + "[screen.a.title.x]\ny = 1\n", head + "[screen.a]\nopens.x = 1\n",
		head + "[data.cards]\nsaved = \"\"\"\nx\n\"\"\"\n", head + "[screen]\nx = '''\na\n'''\n",
		head + "[[screen.a]]\nscript = \"a\"\n[[screen.a]]\nscript = \"b\"\n",
		head + "[data.cards]\n[Screen.a]\nsurface = \"cards\"\n[screen.a]\nscript = \"board.luau\"\n",
	}
}

// deepManifest nests tables levels times, each by a key of that many parts.
func deepManifest(levels, parts int) string {
	key := strings.TrimSuffix(strings.Repeat("a.", parts), ".")
	return "name = \"board\"\ntitle = \"Board\"\n[event.e]\nvalue = " + strings.Repeat("{ "+key+" = ", levels) + "\"string\"" + strings.Repeat(" }", levels) + "\n"
}

func syntaxCases() []string {
	const head = "name = \"board\"\ntitle = \"Board\"\n"
	return []string{
		head + "x = \"open\n", head + "title = \"again\"\n", head + "[data.a]\n[data.a]\n", head + "x = \n",
		head + "\n\nx = 01\n", head + "x = \"\xff\"\n",
	}
}

func TestModuleManifests(t *testing.T) {
	parse := func(manifest string) any {
		files := modules.Files{"module.toml": []byte(manifest), "board.luau": []byte("return {}"), "b.lua": []byte("")}
		m, err := modules.ParseManifest("board", files)
		if err != nil {
			return map[string]any{"manifest": manifest, "refusal": refusal(err)}
		}
		return map[string]any{"manifest": manifest, "read": dumpManifest(m)}
	}
	cases := []any{}
	for _, manifest := range manifestCases() {
		cases = append(cases, parse(manifest))
	}
	syntax := []any{}
	for _, manifest := range syntaxCases() {
		_, err := modules.ParseManifest("board", modules.Files{"module.toml": []byte(manifest)})
		refused, ok := modules.AsRefusal(err)
		if !ok || len(refused.Problems) != 1 {
			t.Fatalf("%q: %v", manifest, err)
		}
		syntax = append(syntax, map[string]any{"manifest": byteList(manifest), "code": refused.Code, "line": refused.Problems[0].Line})
	}
	nested := deepManifest(40, 79)
	m, err := modules.ParseManifest("board", modules.Files{"module.toml": []byte(nested)})
	if err != nil {
		t.Fatal(err)
	}
	declared, err := json.Marshal(m.Events[0].Value.Declared())
	if err != nil {
		t.Fatal(err)
	}
	deep := map[string]any{"manifest": nested, "declared": shortened(declared)}
	Matches(t, moduleValues+"manifests.json", map[string]any{"cases": cases, "syntax": syntax, "deep": deep})
}

func TestModuleTypes(t *testing.T) {
	declared := []string{
		`"string"`, `"integer"`, `"number"`, `"boolean"`, `["string"]`, `[["integer"]]`, `{ a = "string", "b?" = ["number"] }`,
		`[{ id = "string" }]`, `{}`, `{ at = { x = "number" } }`,
	}
	values := []string{
		`"x"`, `1`, `1.0`, `1.5`, `-0`, `1e2`, `100000000000000000000`, `1e400`, `1234567.5`, `0.00001`, `true`, `null`, `[]`, `{}`,
		`["a"]`, `["a",1]`, `[[1,2],[]]`, `{"a":"x"}`, `{"a":"x","b":[1]}`, `{"a":"x","b":{}}`, `{"a":1}`, `{"a":"x","c":1,"d":2}`, `{"b":[1]}`,
		`[{"id":"1"}]`, `[{"id":1}]`, `[{}]`, `{"at":{"x":1}}`, `{"at":{}}`, `{"at":{"x":{}}}`,
	}
	cases := []any{}
	for _, form := range declared {
		manifest := "name = \"board\"\ntitle = \"Board\"\n[event.e]\nvalue = " + form + "\n"
		m, err := modules.ParseManifest("board", modules.Files{"module.toml": []byte(manifest)})
		if err != nil {
			t.Fatal(err)
		}
		wanted, _ := m.EventNamed("e")
		checks := []any{}
		for _, value := range values {
			decoded, err := modules.DecodeValue([]byte(value))
			check := map[string]any{"value": value, "checked": refusal(wanted.Value.CheckJSON("value", []byte(value))), "event": refusal(wanted.CheckValue([]byte(value)))}
			if err == nil {
				with, _ := json.Marshal(wanted.Value.WithLuauEmptyLists(decoded))
				check["luau"] = string(with)
			}
			checks = append(checks, check)
		}
		cases = append(cases, map[string]any{"declared": form, "absent": refusal(wanted.CheckValue(nil)), "checks": checks})
	}
	nothing := modules.Event{Name: "e"}
	Matches(t, moduleValues+"types.json", map[string]any{"cases": cases, "undeclared": refusal(nothing.CheckValue([]byte("1")))})
}

type treeChange struct {
	Path  []string        `json:"path"`
	Value json.RawMessage `json:"value,omitempty"`
	Moved bool            `json:"moved"`
	After json.RawMessage `json:"after"`
}

type treeCase struct {
	Name    string          `json:"name"`
	Start   json.RawMessage `json:"start"`
	Changes []treeChange    `json:"changes"`
}

func TestModuleTreeApply(t *testing.T) {
	put := func(value string, path ...string) treeChange {
		return treeChange{Path: path, Value: json.RawMessage(value)}
	}
	remove := func(path ...string) treeChange { return treeChange{Path: list(path)} }
	cases := []treeCase{
		{Name: "a put of a new name", Changes: []treeChange{put(`{"a":1}`, "cards")}},
		{Name: "a put of the value already there", Changes: []treeChange{put(`{"a":[1,"x",true]}`, "cards"), put(`{"a":[1,"x",true]}`, "cards")}},
		{Name: "keys in another order are the same value", Changes: []treeChange{put(`{"a":1,"b":2}`, "cards"), put(`{"b":2,"a":1}`, "cards")}},
		{Name: "a put below what is missing makes the tables", Changes: []treeChange{put(`"x"`, "cards", "7", "title")}},
		{Name: "a put below what is no table replaces it", Changes: []treeChange{put(`[1,2]`, "cards"), put(`"x"`, "cards", "0")}},
		{Name: "a removal", Changes: []treeChange{put(`{"a":1,"b":2}`, "cards"), remove("cards", "a"), remove("cards", "a")}},
		{Name: "a removal of a whole name", Changes: []treeChange{put(`1`, "cards"), remove("cards")}},
		{Name: "a removal below what is missing makes nothing", Changes: []treeChange{remove("cards", "a", "b")}},
		{Name: "a removal below what is no table", Changes: []treeChange{put(`1`, "cards"), remove("cards", "a")}},
		{Name: "an empty path moves nothing", Changes: []treeChange{put(`1`), remove()}},
		{Name: "a list and a table are not the same", Changes: []treeChange{put(`[]`, "cards"), put(`{}`, "cards")}},
		{Name: "a text and a number are not the same", Changes: []treeChange{put(`1`, "cards"), put(`"1"`, "cards")}},
		{Name: "a null inside a value is kept", Changes: []treeChange{put(`{"a":null}`, "cards"), put(`{}`, "cards")}},
		{Name: "one number written two ways", Changes: []treeChange{put(`1`, "cards"), put(`1.0`, "cards"), put(`1.00`, "cards")}},
		{Name: "an exponent and a fraction", Changes: []treeChange{put(`100.0`, "cards"), put(`1e2`, "cards")}},
		{Name: "integers that a double does not tell apart", Changes: []treeChange{put(`9007199254740993`, "cards"), put(`9007199254740992`, "cards")}},
		{Name: "integers past 64 bits", Changes: []treeChange{put(`18446744073709551617`, "cards"), put(`18446744073709551616`, "cards")}},
		{Name: "a negative zero", Changes: []treeChange{put(`0`, "cards"), put(`-0`, "cards")}},
	}
	for i, c := range cases {
		tree := modules.Tree{}
		if c.Start == nil {
			cases[i].Start = json.RawMessage(`{}`)
		}
		for j, change := range c.Changes {
			applied := modules.Change{Path: change.Path}
			if change.Value != nil {
				value, err := modules.DecodeValue(change.Value)
				if err != nil {
					t.Fatal(err)
				}
				applied.Value = value
			}
			moved := tree.Apply(applied)
			after, err := json.Marshal(tree)
			if err != nil {
				t.Fatal(err)
			}
			cases[i].Changes[j].Moved, cases[i].Changes[j].After = moved, after
		}
	}
	encoded, err := json.Marshal(cases)
	if err != nil {
		t.Fatal(err)
	}
	var texts []map[string]any
	if err := json.Unmarshal(encoded, &texts); err != nil {
		t.Fatal(err)
	}
	for i, c := range cases {
		changes := []any{}
		for _, change := range c.Changes {
			written := map[string]any{"path": list(change.Path), "moved": change.Moved, "after": string(change.After)}
			if change.Value != nil {
				written["value"] = string(change.Value)
			}
			changes = append(changes, written)
		}
		texts[i] = map[string]any{"name": c.Name, "changes": changes}
	}
	Matches(t, "../modules/testdata/tree_apply.json", texts)
}

func TestModuleDecodedValues(t *testing.T) {
	cases := []any{}
	for _, raw := range []string{`1`, ` {"a": 1.50} `, `1 2`, `1]`, `1}`, `{} x`, `null`, ``, `{`, `[1,]`, `"<&>"`, "1\n", `01`} {
		value, err := modules.DecodeValue([]byte(raw))
		c := map[string]any{"raw": raw}
		if err != nil {
			refused, _ := modules.AsRefusal(err)
			c["refused"] = refused.Message
		} else {
			encoded, _ := json.Marshal(value)
			c["value"] = string(encoded)
		}
		cases = append(cases, c)
	}
	Matches(t, moduleValues+"values.json", cases)
}

func shortened(content []byte) string {
	if len(content) <= 300 && utf8.Valid(content) {
		return string(content)
	}
	sum := sha256.Sum256(content)
	return fmt.Sprintf("%d bytes, sha256 %x", len(content), sum)
}

type storeStep struct {
	Do       string            `json:"do"`
	Name     string            `json:"name,omitempty"`
	Files    map[string]string `json:"files,omitempty"`
	To       *int              `json:"to,omitempty"`
	Value    string            `json:"value,omitempty"`
	Expected any               `json:"expected"`
}

type storeRun struct {
	t     *testing.T
	root  string
	store *modules.Store
	copy  modules.Copy
	now   time.Time
}

func (r *storeRun) clean(value any) any {
	encoded, err := json.Marshal(value)
	if err != nil {
		r.t.Fatal(err)
	}
	var out any
	if err := json.Unmarshal([]byte(strings.ReplaceAll(string(encoded), r.root, "<root>")), &out); err != nil {
		r.t.Fatal(err)
	}
	return out
}

func (r *storeRun) tree(dir string) map[string]string {
	files := map[string]string{}
	err := filepath.WalkDir(dir, func(at string, entry os.DirEntry, err error) error {
		if os.IsNotExist(err) {
			return nil
		}
		if err != nil || entry.IsDir() {
			return err
		}
		content, err := os.ReadFile(at)
		name, _ := filepath.Rel(dir, at)
		info, _ := entry.Info()
		if info.Mode()&0o111 != 0 {
			name += " (executable)"
		}
		files[name] = shortened(content)
		return err
	})
	if err != nil {
		r.t.Fatal(err)
	}
	return files
}

func (r *storeRun) module(m modules.Module) any {
	versions := []any{}
	for _, v := range m.Versions {
		versions = append(versions, map[string]any{"version": v.Number, "hash": v.Hash, "made_by": v.MadeBy, "not_run": v.NotRun})
	}
	return map[string]any{"name": m.Name, "builtIn": m.BuiltIn, "plugin": m.Plugin, "folder": m.Folder, "running": m.Running, "versions": versions, "storedBytes": m.StoredBytes, "changed": m.Changed, "problems": list(m.Problems)}
}

func (r *storeRun) taken(taken modules.Taken, err error) any {
	return map[string]any{"module": r.module(taken.Module), "ran": taken.Ran, "made": taken.Made, "problemsChanged": taken.ProblemsChanged, "kept": taken.Kept, "refusal": refusal(err)}
}

func checkBad(dir string, manifest modules.Manifest) ([]modules.Problem, error) {
	problems := []modules.Problem{}
	for _, script := range slices.Sorted(slices.Values(manifest.Scripts())) {
		content, err := os.ReadFile(filepath.Join(dir, script))
		if err != nil {
			return nil, err
		}
		if strings.Contains(string(content), "BAD") {
			problems = append(problems, modules.Problem{File: script, Line: 1, Text: "it is bad"})
		}
	}
	return problems, nil
}

func summaryOfBuiltIns(value any) any {
	switch v := value.(type) {
	case []any:
		for i := range v {
			v[i] = summaryOfBuiltIns(v[i])
		}
	case map[string]any:
		if builtIn, _ := v["builtIn"].(bool); builtIn {
			versions, _ := v["versions"].([]any)
			return map[string]any{"name": v["name"], "builtIn": true, "folder": v["folder"], "running": v["running"], "versions": len(versions), "changed": v["changed"], "problems": v["problems"]}
		}
		for key := range v {
			v[key] = summaryOfBuiltIns(v[key])
		}
	}
	return value
}

func (r *storeRun) do(step storeStep) any {
	const profile = "work"
	s, name := r.store, step.Name
	folder := s.Folder(profile, name)
	r.now = r.now.Add(time.Second + 1500*time.Nanosecond)
	by := modules.Maker{Kind: modules.MadeByAgent, Session: "s-1"}
	outcome := func() any {
		switch step.Do {
		case "create":
			files := modules.Files{}
			for file, content := range step.Files {
				files[file] = []byte(content)
			}
			m, err := s.New(profile, name, files)
			return map[string]any{"module": r.module(m), "refusal": refusal(err)}
		case "write":
			for file, content := range step.Files {
				target := filepath.Join(folder, strings.TrimSuffix(file, " (executable)"))
				if content == "" {
					os.Remove(target)
					continue
				}
				if err := os.MkdirAll(filepath.Dir(target), 0o755); err != nil {
					r.t.Fatal(err)
				}
				mode := os.FileMode(0o644)
				if strings.HasSuffix(file, " (executable)") {
					mode = 0o755
				}
				os.Remove(target)
				if err := os.WriteFile(target, []byte(content), mode); err != nil {
					r.t.Fatal(err)
				}
			}
			return nil
		case "plant":
			for file, content := range step.Files {
				target := filepath.Join(r.root, profile, file)
				if err := os.MkdirAll(filepath.Dir(target), 0o755); err != nil {
					r.t.Fatal(err)
				}
				if err := os.WriteFile(target, []byte(content), 0o644); err != nil {
					r.t.Fatal(err)
				}
			}
			return nil
		case "stored":
			stored := map[string]any{}
			for _, kept := range []string{name, ".next-" + name, ".last-" + name} {
				stored[kept] = r.tree(filepath.Join(r.root, profile, ".versions", kept))
			}
			return stored
		case "take":
			return r.taken(s.Take(profile, name, by, checkBad, r.now))
		case "undo":
			return r.taken(s.Undo(profile, name, step.To, checkBad, r.now))
		case "pull":
			c, err := s.Pull(profile, name)
			if err == nil {
				r.copy = c
			}
			return map[string]any{"pulled": c.Pulled, "refusal": refusal(err)}
		case "edit":
			for file, content := range step.Files {
				if content == "" {
					delete(r.copy.Files, file)
				} else {
					r.copy.Files[file] = []byte(content)
				}
			}
			return nil
		case "push":
			return r.taken(s.Push(profile, name, r.copy, by, checkBad, r.now))
		case "pushFails":
			taken, err := s.Push(profile, name, r.copy, by, checkBad, r.now)
			outcome := r.taken(taken, nil).(map[string]any)
			outcome["refusal"] = err != nil
			return outcome
		case "remove":
			return refusal(s.Remove(profile, name))
		case "removeProfile":
			return refusal(s.RemoveProfile(profile))
		case "setUp":
			return refusal(s.SetUp(profile, name, r.now))
		case "get":
			m, err := s.Get(profile, name)
			return map[string]any{"module": r.module(m), "refusal": refusal(err)}
		case "list":
			listed, err := s.List(profile)
			out := []any{}
			for _, m := range listed {
				out = append(out, r.module(m))
			}
			return map[string]any{"modules": out, "refusal": refusal(err)}
		case "start":
			source, err := s.Running(profile, name)
			if err != nil {
				return refusal(err)
			}
			starts := []any{}
			for _, program := range source.Manifest.Programs {
				start := source.StartOf(program)
				if err := s.SetStart(profile, name, program.Name, &start); err != nil {
					return refusal(err)
				}
				starts = append(starts, map[string]any{"program": program.Name, "hash": start.Hash, "keeps": source.Keeps(program, start)})
			}
			return starts
		case "stop":
			return refusal(s.SetStart(profile, name, step.Value, nil))
		case "starts":
			starts, err := s.Starts(profile, name)
			return map[string]any{"starts": starts, "refusal": refusal(err)}
		case "save":
			value, err := modules.DecodeValue([]byte(step.Value))
			if err != nil {
				r.t.Fatal(err)
			}
			tree := modules.Tree{"cards": value}
			if step.Value == "{}" {
				tree = modules.Tree{}
			}
			return refusal(s.Save(profile, name, tree, "cards"))
		case "saveDeep":
			tree := modules.Tree{}
			path := append([]string{"cards"}, slices.Repeat([]string{"a"}, *step.To)...)
			tree.Apply(modules.Change{Path: path, Value: true})
			return refusal(s.Save(profile, name, tree, "cards"))
		case "load":
			source, err := s.Running(profile, name)
			if err != nil {
				return refusal(err)
			}
			tree, err := s.LoadSaved(profile, source.Manifest)
			encoded, _ := json.Marshal(tree)
			return map[string]any{"tree": string(encoded), "refusal": refusal(err)}
		}
		r.t.Fatalf("no step %s", step.Do)
		return nil
	}()
	expected := map[string]any{"outcome": summaryOfBuiltIns(r.clean(outcome))}
	if name != "" && !modules.BuiltIn(name) {
		versions, _ := os.ReadFile(filepath.Join(r.root, profile, ".versions", name, "versions.json"))
		starts, _ := os.ReadFile(filepath.Join(r.root, profile, ".programs", name+".json"))
		expected["folder"] = r.tree(folder)
		expected["versions"] = string(versions)
		expected["starts"] = string(starts)
		expected["data"] = r.tree(s.DataFolder(profile, name))
	}
	return r.clean(expected)
}

const extraManifest = "name = \"extra\"\ntitle = \"Extra\"\n[screen.a]\nscript = \"main.luau\"\nplace = \"tile\"\n"

func undoOf(name string, to int) storeStep { return storeStep{Do: "undo", Name: name, To: &to} }

func storeSteps() []storeStep {
	manifest := "name = \"board\"\ntitle = \"Board\"\n[screen.a]\nscript = \"board.luau\"\nplace = \"tile\"\n[data.cards]\nsaved = true\n[program.sync]\nrun = [\"./sync.sh\"]\nwhen = \"always\"\n[command.go]\neffect = \"act\"\nallow = [\"person\"]\nprogram = \"sync\"\n"
	files := map[string]string{"module.toml": manifest, "board.luau": "return 1", "sync.sh": "#!/bin/sh\necho 1\n", "lib/util.luau": "return {}"}
	step := func(do, name string) storeStep { return storeStep{Do: do, Name: name} }
	write := func(files map[string]string) storeStep { return storeStep{Do: "write", Name: "board", Files: files} }
	edit := func(files map[string]string) storeStep { return storeStep{Do: "edit", Name: "board", Files: files} }
	undo := func(to int) storeStep { return storeStep{Do: "undo", Name: "board", To: &to} }
	value := func(do, value string) storeStep { return storeStep{Do: do, Name: "board", Value: value} }
	plant := func(name string, files map[string]string) storeStep {
		return storeStep{Do: "plant", Name: name, Files: files}
	}
	full := func(do string, files map[string]string) storeStep {
		return storeStep{Do: do, Name: "full", Files: files}
	}
	deep := func(levels int) storeStep { return storeStep{Do: "saveDeep", Name: "full", To: &levels} }
	screen := func(name string) string {
		return "name = \"" + name + "\"\ntitle = \"T\"\n[screen.a]\nscript = \"a.luau\"\nplace = \"tile\"\n"
	}
	blocked := fmt.Sprintf(".versions/full/files/%x/x", sha256.Sum256([]byte("return 3")))
	return []storeStep{
		step("get", "board"), step("take", "board"), step("take", "Bad"), step("create", "Bad"), step("create", "attn"), step("create", "about"),
		{Do: "create", Name: "board", Files: files}, {Do: "create", Name: "board", Files: files},
		step("undo", "board"), step("take", "board"), step("take", "board"), step("undo", "board"),
		value("save", `{"b":"<&>","a":[1.50,[],{},{"x":null}]}`), step("load", "board"),
		step("start", "board"), step("starts", "board"),
		write(map[string]string{"board.luau": "return BAD"}), step("take", "board"), step("take", "board"), step("get", "board"),
		write(map[string]string{"board.luau": "return 2", "sync.sh (executable)": "#!/bin/sh\necho 1\n", ".hidden": "kept", "notes~": "kept"}), step("take", "board"),
		write(map[string]string{"board.luau": "return 1", "sync.sh": "#!/bin/sh\necho 1\n"}), step("take", "board"),
		undo(2), undo(9), undo(0), step("undo", "board"), step("undo", "board"), step("undo", "board"),
		write(map[string]string{"board.luau": "return 3"}), undo(2), step("get", "board"),
		step("pull", "board"), edit(map[string]string{"board.luau": "return 4", "lib/util.luau": ""}), step("push", "board"),
		step("push", "board"), edit(map[string]string{"board.luau": "return 5"}), step("push", "board"), step("pull", "board"),
		write(map[string]string{"board.luau": "return 6"}), edit(map[string]string{"board.luau": "return 7"}), step("push", "board"),
		step("pull", "board"), edit(map[string]string{"board.luau": "return BAD"}), step("push", "board"),
		edit(map[string]string{"board.luau": "return 1", "module.toml": "name = \"board\"\n"}), step("push", "board"),
		write(map[string]string{"module.toml": "name = \"board\"\ntitle = \"Board\"\n[program.sync]\nrun = [\"x\"]\nevery = \"1m\"\n[command.go]\neffect = \"act\"\nallow = [\"person\"]\nprogram = \"sync\"\n"}), step("take", "board"),
		value("stop", "sync"), step("starts", "board"), value("save", "{}"), step("load", "board"),
		step("list", ""), step("remove", "board"), step("remove", "board"), step("get", "board"), step("remove", "about"),
		step("get", "extra"), step("create", "extra"), step("remove", "extra"), step("setUp", "extra"), step("take", "extra"),
		{Do: "write", Name: "extra", Files: map[string]string{"module.toml": extraManifest, "main.luau": "return 2"}}, step("take", "extra"), step("setUp", "extra"), step("pull", "extra"), step("undo", "extra"), step("setUp", "extra"), step("undo", "extra"), undoOf("extra", 0), step("remove", "extra"),
		step("setUp", "about"), step("get", "about"), step("take", "about"),
		{Do: "write", Name: "about", Files: map[string]string{"extra.luau": "return 1"}}, step("take", "about"), step("undo", "about"), step("undo", "about"),
		step("setUp", "sessions"), step("setUp", "pull-requests"), step("setUp", "bots"), step("list", ""),
		plant("old", map[string]string{
			".versions/old/versions.json": `{"running":2,"versions":[{"version":1,"previous":0,"applied_at":"2026-01-02T03:04:05Z"},{"version":2,"previous":1,"applied_at":"2026-01-02T03:04:06.5Z"}]}`,
			".versions/old/1/module.toml": screen("old"), ".versions/old/1/a.luau": "return 1",
			".versions/old/2/module.toml": screen("old"), ".versions/old/2/a.luau": "return 2",
			".versions/.next-old/a.luau": "return 3", ".versions/.last-old/.env": "kept",
		}),
		step("get", "old"), step("stored", "old"), step("get", "old"), step("setUp", "old"), step("stored", "old"), undoOf("old", 1), step("take", "old"), step("undo", "old"),
		plant("odd", map[string]string{
			".versions/odd/versions.json": `{"running":1,"versions":[{"version":1,"applied_at":"2026-01-02T03:04:05Z","made_by":{"kind":"robot","session":"s-2"},"hash":"x"}],"shipped":"y"}`,
			".versions/odd/1/module.toml": screen("odd"), ".versions/odd/1/a.luau": "return 1",
		}),
		step("get", "odd"), step("list", ""),
		plant("gone", map[string]string{".versions/gone/versions.json": `{"running":3,"versions":[{"version":3,"applied_at":"2026-01-02T03:04:05Z"}]}`}),
		step("get", "gone"),
		full("create", map[string]string{"module.toml": screen("full"), "a.luau": "return 1"}), step("take", "full"),
		deep(20), deep(10001), {Do: "save", Name: "full", Value: "{}"},
		plant("full", map[string]string{".data/full/cards.json/x": "kept"}), {Do: "save", Name: "full", Value: "{}"},
		full("write", map[string]string{"a.luau": "return 2"}), step("pull", "full"), full("edit", map[string]string{"a.luau": "return 3"}),
		plant("full", map[string]string{blocked: "in the way"}), step("pushFails", "full"), step("get", "full"),
		step("removeProfile", ""), step("setUp", "about"), step("list", ""),
	}
}

func TestModuleStore(t *testing.T) {
	root := t.TempDir()
	store := modules.NewStore(root)
	store.SetPluginModules(map[string]modules.PluginModule{"extra": {Plugin: "maker", Files: modules.Files{"module.toml": []byte(extraManifest), "main.luau": []byte("return 1"), "run.sh": []byte("#!/bin/sh\n")}, Executables: map[string]bool{"run.sh": true}}})
	run := &storeRun{t: t, root: root, store: store, now: time.Date(2026, 12, 24, 8, 0, 0, 0, time.UTC)}
	steps := storeSteps()
	for i, step := range steps {
		steps[i].Expected = run.do(step)
	}
	Matches(t, moduleValues+"store.json", steps)
}
