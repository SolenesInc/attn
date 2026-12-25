package catalog_test

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"math"
	"reflect"
	"slices"
	"strconv"
	"strings"
	"testing"
	"testing/fstest"
	"time"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/catalog"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/rustvalues"
)

const catalogValues = "../../../rust/attn-modules/testdata/catalog_"

func list[T any](items []T) []T {
	if items == nil {
		return []T{}
	}
	return items
}

func catalogPlain(value reflect.Value) any {
	switch value.Kind() {
	case reflect.Pointer, reflect.Interface:
		if value.IsNil() {
			return nil
		}
		return catalogPlain(value.Elem())
	case reflect.Struct:
		if at, ok := value.Interface().(time.Time); ok {
			return at
		}
		fields := map[string]any{}
		for i := range value.NumField() {
			field := value.Type().Field(i)
			if !field.IsExported() {
				continue
			}
			name, _, _ := strings.Cut(field.Tag.Get("yaml"), ",")
			if name == "" || name == "-" {
				name = strings.ToLower(field.Name)
			}
			fields[name] = catalogPlain(value.Field(i))
		}
		return fields
	case reflect.Slice:
		items := make([]any, value.Len())
		for i := range items {
			items[i] = catalogPlain(value.Index(i))
		}
		return items
	case reflect.Map:
		if value.IsNil() {
			return nil
		}
		entries := map[string]any{}
		for _, key := range value.MapKeys() {
			entries[fmt.Sprint(key)] = catalogPlain(value.MapIndex(key))
		}
		return entries
	}
	return value.Interface()
}

func catalogDumped(value any) any { return catalogPlain(reflect.ValueOf(value)) }

func catalogEverySetting(string) bool { return true }

func catalogNoSetting(string) bool { return false }

func catalogNames(commands []*catalog.Command) []string {
	names := []string{}
	for _, command := range commands {
		names = append(names, command.Name)
	}
	return names
}

func catalogSpellings(command *catalog.Command) []string {
	head := "attn " + command.Name
	lines := []string{
		head, head + " alpha", head + " alpha beta", head + " s-abc123 x", head + " x s-abc123",
		head + " <seed> \"two words\" <the rest of it>", head + " --json", head + " --nope", head + " [--json] <id>...",
		head + " 'unclosed", head + " <unclosed", head + " 12", head + " $(cat notes.md) -", head + " a b c d e < in.md",
	}
	everything := head
	for _, arg := range command.Args {
		switch arg.CLI {
		case "pos", "rest", "words":
			everything += " <" + arg.Name + ">"
			continue
		}
		cli := strings.TrimSuffix(arg.CLI, "...")
		if cli == "-m+" {
			cli = "-m"
		}
		if !strings.HasPrefix(cli, "-") {
			continue
		}
		for _, flag := range strings.Split(cli, "|") {
			one := head + " " + flag
			lines = append(lines, one, one+" value", one+" 5", one+" $(cat f)", one+" - < notes.md", one+" -",
				one+" a b "+flag+" c", head+" first "+flag+" <value> last")
			everything += " " + flag + " <" + arg.Name + ">"
		}
	}
	return append(lines, everything, everything+" --json")
}

func catalogGuide(commands []*catalog.Command, family string) string {
	var guide strings.Builder
	guide.WriteString("## " + family + "\n\nRun `attn " + family + "`, `attn " + family + " --help` and `attn " + family + " <command> --help`.\n\n")
	for _, command := range commands {
		spellings := catalogSpellings(command)
		last := spellings[len(spellings)-1]
		everything := spellings[len(spellings)-2]
		verb := strings.TrimPrefix(command.Name, family+" ")
		fmt.Fprintf(&guide, "- `attn %s`: one. `attn %s --help` and `%s` or `%s x` then `say attn %s`.\n", command.Name, command.Name, everything, verb, command.Name)
		fmt.Fprintf(&guide, "Read `%s`, or `attn %s|nothing`.\n", last, command.Name)
		for _, arg := range command.Args {
			if strings.HasPrefix(arg.CLI, "-") {
				flag, _, _ := strings.Cut(strings.TrimSuffix(arg.CLI, "..."), "|")
				flag = strings.TrimSuffix(flag, "+")
				fmt.Fprintf(&guide, "Pass `%s`, `%s <%s>` or `%s value`.\n", flag, flag, arg.Name, flag)
			}
		}
		fmt.Fprintf(&guide, "\n    %s  does it with --json and attn %s now\n      %s goes on: --nope, attn %s x\n\n", everything, command.Name, strings.Repeat(" ", len(everything)), command.Name)
		fmt.Fprintf(&guide, "```sh\nattn %s \\\n  <id> \\\n  --json\n```\n", command.Name)
	}
	for _, flag := range []string{"--json", "--session", "--profile", "--help", "--reason", "-m"} {
		fmt.Fprintf(&guide, "Alone: `%s`.\n", flag)
	}
	return guide.String()
}

func catalogTexts(c *catalog.Catalog) []string {
	var texts []string
	add := func(more ...string) { texts = append(texts, more...) }
	server := c.Server
	add(server.Name, server.Description, server.Intro, server.Do.Title, server.Do.Text, server.Do.Script, server.Record.Title, server.Record.Text, server.Record.Script)
	for _, group := range c.Groups {
		add(group.Summary, group.Usage, group.Doc)
		for _, flag := range group.Flags {
			add(flag.Doc)
		}
		for _, section := range group.Sections {
			add(section.Title, section.Text)
		}
		if group.Reference != nil {
			add(group.Reference.Title, group.Reference.Intro)
		}
		if group.Map != nil {
			add(group.Map.Lead, group.Map.Notes)
		}
	}
	for _, command := range c.Commands {
		add(command.Summary, command.Doc, command.Reason, command.Usage, command.Returns, command.Picture)
		for _, arg := range command.Args {
			add(arg.Doc)
		}
		for _, problem := range command.Errors {
			add(problem.Fix)
		}
	}
	for _, name := range catalogSorted(c.Types) {
		add(c.Types[name].Doc)
	}
	return texts
}

func catalogSorted[V any](entries map[string]V) []string {
	names := []string{}
	for name := range entries {
		names = append(names, name)
	}
	slices.Sort(names)
	return names
}

var catalogRefusals = []string{
	"no session: {attn session list} names them",
	"pass `{attn seed show <seed-id>}` first, then {attn seed note <seed> -m \"\"}",
	"{attn seed show|note <seed>} and {attn daemon stop} and {attn nothing here}",
	"a half mention `{attn seed show s-1} and {attn seed show s-1}`",
	"attn seed note s-1 names it in plain words, as does attn review check",
	"{attn seed} alone, {attn} alone, {attn seed show <unclosed} and {attn seed show 'unclosed}",
	"{attn seed show s-1 --nope} or {attn seed show s-1 s-2 s-3}",
	"an {argument_name} and {Another} stay as they read",
	"{attn delegate --brief-file notes.md --name x}",
	"{attn agent msg <session> \"hello <there>\"}",
	"separators \U00002028 and \U00002029, <html> & such: {attn seed note s-1 -m \"a\U00002028b\t<c>&\"}",
}

func catalogAnswersOfTheBuiltin(c *catalog.Catalog) map[string]any {
	commands := []any{}
	for i := range c.Commands {
		command := &c.Commands[i]
		shared := []any{}
		for _, arg := range command.Args {
			if partner, prefix, ok := c.SharedPositional(command, arg); ok {
				shared = append(shared, []string{arg.Name, partner, prefix})
			}
		}
		mentions := map[string]any{}
		for _, line := range catalogSpellings(command) {
			mention, err := c.ToolMention(line)
			if err != nil {
				mentions[line] = map[string]any{"refused": err.Error()}
			} else {
				mentions[line] = mention
			}
		}
		commands = append(commands, map[string]any{
			"name": command.Name, "tool_name": command.ToolName(), "offered": command.IsOffered(),
			"through_layer": command.ThroughLayer(), "tool": command.IsTool(), "setting": c.Setting(command),
			"signature": c.Signature(command), "signature_with_none": c.Signature(command.With(catalogNoSetting)),
			"shared_positional": shared, "mentions": mentions,
		})
	}
	topLevel := []any{}
	families := map[string]any{}
	for _, top := range c.TopLevel() {
		topLevel = append(topLevel, map[string]any{"name": top.Name, "summary": top.Summary, "hidden": top.Hidden, "file": top.File(), "map": top.Map() != nil})
		families[top.Name] = map[string]any{
			"commands": catalogNames(c.FamilyCommands(top.Name)), "group_commands": catalogNames(c.GroupCommands(top.Name)),
			"tools": catalogNames(c.Tools(top.Name)), "offers": c.Offers(top.Name),
		}
	}
	teaching := map[string]any{}
	for _, top := range c.TopLevel() {
		guide := catalogGuide(c.FamilyCommands(top.Name), top.Name)
		teaching[top.Name] = map[string]any{"guide": guide, "tool": c.TeachingToolText(guide)}
	}
	settings := c.InstructionSettings()
	on := map[string]func(string) bool{"all": catalogEverySetting, "none": catalogNoSetting}
	for _, setting := range settings {
		on["only "+setting] = func(key string) bool { return key == setting }
	}
	intents := map[string]any{}
	for name, is := range on {
		intents[name] = map[string]any{"map": catalogDumped(c.IntentMap(is)), "instructions": c.Instructions(is)}
	}
	rows := []any{}
	for _, row := range c.IntentMap(catalogEverySetting).Rows {
		rows = append(rows, map[string]any{"shell_only": row.ShellOnly(), "tool_line": row.ToolLine(), "shell_line": c.ShellLine(row)})
	}
	leads := []string{}
	for _, lead := range c.IntentMap(catalogEverySetting).Leads {
		leads = append(leads, c.ShellLead(lead))
	}
	gated := []string{}
	for _, command := range c.WithoutGatedArgs().Commands {
		gated = append(gated, c.Signature(&command))
	}
	texts := map[string]any{}
	for _, text := range append(catalogTexts(c), catalogRefusals...) {
		tool, taught, problems := c.ToolText(text), c.TeachingToolText(text), c.MentionProblems(text)
		plain, _ := c.PlainCommand(text)
		if tool != text || taught != text || len(problems) > 0 || plain != "" || protocol.CLIText(text) != text {
			texts[text] = map[string]any{"tool": tool, "teaching": taught, "problems": list(problems), "plain": plain}
		}
	}
	return map[string]any{
		"commands": commands, "top_level": topLevel, "families": families, "family_teaching": teaching,
		"layer_families": list(c.LayerFamilies()), "tool_settings": list(c.ToolSettings()), "instruction_settings": list(settings),
		"intents": intents, "rows": rows, "leads": leads, "without_gated_args": gated,
		"do_description": c.DoDescription(), "record_description": c.RecordDescription(), "read_description": c.ReadDescription(),
		"texts": catalogDigest(texts),
	}
}

func catalogSearchDocs(c *catalog.Catalog) []catalog.SearchDoc {
	var docs []catalog.SearchDoc
	for i := range c.Commands {
		command := &c.Commands[i]
		if !command.IsTool() {
			continue
		}
		var args []catalog.SearchArg
		for _, arg := range command.Args {
			args = append(args, catalog.SearchArg{Name: arg.Name, Type: arg.Type, Required: arg.Required, Values: arg.Values, Doc: arg.Doc})
		}
		family, _, _ := strings.Cut(command.Name, " ")
		docs = append(docs, catalog.SearchDoc{
			Name: command.ToolName(), Family: family, Effect: command.Effect, Signature: c.Signature(command),
			Summary: command.Summary, Description: command.Doc, Args: args,
		})
	}
	return docs
}

var catalogQueries = []string{
	"", " ", "seed", "seeds", "seed note", "seed_note", "seed-note", "seedNote", "SEED NOTE", "note", "notes", "show", "list", "close",
	"ask the user a question", "open a terminal", "send message to another agent", "watch pull request", "queries", "statuses", "watches",
	"delegate work", "term", "ter", "sess", "session_list", "mod", "module guide", "browser screenshot", "review", "check report",
	"wait until deadline", "guide", "vent", "tell", "ask", "skill", "a", "the", "to the of", "zzzzqqqqxxxx", "İSTANBUL ÉCOLE ready",
	"ＳＥＥＤ", "PRStatus", "getHTTPServer2Go", "x2Y", "harvest seed", "settings get", "addresses boxes pushes uses buses status analysis",
}

var catalogFamilies = []string{"", "seed", "agent", "seed check", "seed_check", "session", "pr", "no_such_family", "Seed", "-seed-"}

var catalogHandDocs = []catalog.SearchDoc{
	{Name: "delta_run", Family: "delta", Effect: catalog.EffectRead, Signature: "delta_run({beacon})", Summary: "run helper", Description: "handles routine work", Args: []catalog.SearchArg{{Name: "beacon", Doc: "beacon target"}}},
	{Name: "gamma_run", Family: "gamma", Effect: catalog.EffectRead, Summary: "inspect beacon status", Description: "reads routine state", Args: []catalog.SearchArg{{Name: "item", Doc: "item id"}}},
	{Name: "beacon_run", Family: "beacon", Effect: catalog.EffectRead, Summary: "run helper", Description: "reads routine state"},
	{Name: "alpha_beacon", Family: "alpha", Effect: catalog.EffectRead, Summary: "run helper", Description: "reads routine state"},
	{Name: "list_users", Family: "iam", Effect: catalog.EffectRead, Summary: "list account users"},
	{Name: "list_user_groups", Family: "iam", Effect: catalog.EffectRead, Summary: "list account user groups"},
	{Name: "term_info", Family: "term", Effect: catalog.EffectRead, Summary: "inspect short term info"},
	{Name: "terminal_open", Family: "terminal", Effect: catalog.EffectAct, Summary: "open a terminal shell"},
	{Name: "cronJobRun", Family: "schedule", Effect: catalog.EffectAct, Summary: "run a cron job"},
	{Name: "getPRStatus", Family: "pr", Effect: catalog.EffectRead, Summary: "read pull request status"},
	{Name: "İndex_Tür", Family: "İndex", Effect: catalog.EffectRead, Summary: "Größe İstanbul"},
	{Name: "seed", Family: "seed", Effect: catalog.EffectRead},
	{Name: "", Family: "", Effect: ""},
}

var catalogHandQueries = []string{
	"", "beacon", "beacon routine", "users", "send-to-chief", "  seed / check, (report)! ", "statuses", "watches", "queries", "setting",
	"cronjob", "pr status", "term", "ter", "term open", "zzzz", "index", "tür", "gr", "İndex_Tür", "seed", "run", "run run run",
}

func catalogHits(index *catalog.SearchIndex, queries, families []string) []any {
	asked := []any{}
	for _, query := range queries {
		for _, family := range families {
			options := catalog.SearchOptions{Query: query, Family: family, Limit: 25}
			result := index.Search(options)
			hits := []string{}
			for _, hit := range result.Items {
				hits = append(hits, hit.Name)
			}
			asked = append(asked, map[string]any{"options": options, "hits": hits, "total": result.Total, "remaining": result.Remaining, "next": result.Next})
		}
	}
	return asked
}

var catalogPageOptions = []catalog.SearchOptions{
	{}, {Limit: -1, Offset: -5}, {Limit: 100}, {Limit: 1, Offset: 3}, {Family: "seed", Limit: 7, Offset: 7}, {Family: "seed", Offset: 1000},
	{Query: "seed", Limit: 3, Offset: 2}, {Query: "open terminal", Family: "terminal"}, {Query: "zzzz"}, {Family: "no_such_family"},
}

var catalogHandFamilies = []string{"", "seed", "iam", "term"}

var catalogNearestQueries = []string{"seed_nots", "seedNotes", "term_open", "harvest_seed", "seed_waits", "seed_harv", "seed_notes", "zzzz_unrelated_xyz", "", "_", "seed"}

var catalogSmallNames = []string{"seed_show", "seed_note", "seed_harvest", "guide", "seed_note", "İndex_Tür", "a_b_c"}

var catalogSmallQueries = []string{"seed_notes", "guide", "index", "b"}

func catalogPages(index *catalog.SearchIndex) []any {
	pages := []any{}
	for _, options := range catalogPageOptions {
		pages = append(pages, map[string]any{"options": options, "result": index.Search(options)})
	}
	return pages
}

func catalogNearest(queries, names []string) []any {
	asked := []any{}
	for _, query := range queries {
		asked = append(asked, map[string]any{"query": query, "three": list(catalog.NearestNames(query, names, 3)), "ten": list(catalog.NearestNames(query, names, 10))})
	}
	return asked
}

func catalogNearestOfTools(c *catalog.Catalog) []any {
	tools := []string{}
	for _, command := range c.Commands {
		if command.IsTool() {
			tools = append(tools, command.ToolName())
		}
	}
	queries := slices.Clone(catalogNearestQueries)
	for _, name := range tools {
		queries = append(queries, name+"s", name[:len(name)*2/3], strings.ReplaceAll(name, "_", ""))
	}
	return catalogNearest(queries, tools)
}

func catalogReceipts() []any {
	result := `{"a":1,"b":{"c":2,"d":3,"e":[{"c":4,"f":5},{"g":6},7,null]},"h":[[{"a":1,"z":2}]],"i":null,"j":"text"}`
	asked := []any{}
	for _, paths := range [][]string{
		nil, {}, {""}, {"a"}, {"b"}, {"b.c"}, {"b.c", "b.d"}, {"b", "b.c"}, {"b.e.c"}, {"b.e.f", "h.a"}, {"missing"}, {"a.deeper"}, {"i.x", "j.x"},
		{"b..c"}, {"z", "a", "m.n.o"},
	} {
		receipt := catalog.ReceiptOf(paths)
		asked = append(asked, map[string]any{
			"paths": paths, "names": list(receipt.Names()), "whole": receipt.Whole(), "receipt": receipt, "result": result,
			"cut":  receipt.Of(catalogJSON(result)),
			"list": receipt.Of([]any{catalogJSON(result), "x", nil}),
		})
	}
	return asked
}

func catalogJSON(text string) any {
	var value any
	if err := json.Unmarshal([]byte(text), &value); err != nil {
		panic(err)
	}
	return value
}

const catalogTypes = `types:
  seed:
    json: {type: string, minLength: 1}
    placeholder: "<id>"
  flag:
    json: {type: boolean}
`

const catalogServer = `server:
  name: attn
  description: attn's tools.
  intro: Reach for attn to track work.
  do: {title: Run commands, script: the script, text: Runs a script.}
  record: {title: Record, script: the script, text: Runs a script that records.}
  read: {title: Read, script: the script, text: Reads.}
`

const catalogNotOffered = `commands:
  - {name: daemon, usage: "[ensure|stop]", summary: run the daemon, offered: false, reason: Stops the process that serves the call.}
`

const catalogFamily = `groups:
  - name: seed
    usage: "<command>"
    summary: track work
    map:
      rows:
        - {need: Read a seed, tools: [seed_show]}
commands:
  - name: seed show
    summary: one seed
    runs: home
    grant: own
    effect: read
    doc: Reads one seed.
    args:
      - {name: seed, type: seed, required: true, cli: pos}
`

type catalogCase struct {
	Name    string            `json:"name"`
	Files   map[string]string `json:"-"`
	Changes map[string]any    `json:"changes,omitempty"`
	Bytes   map[string][]byte `json:"bytes,omitempty"`
	Error   string            `json:"error,omitempty"`
	Catalog string            `json:"catalog,omitempty"`
}

func catalogBase() map[string]string {
	return map[string]string{catalog.TypesFile: catalogTypes, catalog.ServerFile: catalogServer, "seed.yaml": catalogFamily}
}

func catalogCases() []catalogCase {
	var cases []catalogCase
	add := func(name string, files map[string]string) {
		all := catalogBase()
		for file, text := range files {
			if text == "absent" {
				delete(all, file)
			} else {
				all[file] = text
			}
		}
		cases = append(cases, catalogCase{Name: name, Files: all})
	}
	family := func(name, old, new string) {
		if !strings.Contains(catalogFamily, old) {
			panic(name + ": the family holds no " + old)
		}
		add(name, map[string]string{"seed.yaml": strings.Replace(catalogFamily, old, new, 1)})
	}
	server := func(name, old, new string) {
		if !strings.Contains(catalogServer, old) {
			panic(name + ": the server holds no " + old)
		}
		add(name, map[string]string{catalog.ServerFile: strings.Replace(catalogServer, old, new, 1)})
	}
	types := func(name, more string) {
		add(name, map[string]string{catalog.TypesFile: catalogTypes + more})
	}
	other := func(name, text string) { add(name, map[string]string{"other.yaml": text}) }

	add("the good catalog", nil)
	add("with a command not offered", map[string]string{"not-offered.yaml": catalogNotOffered})

	for i, value := range []string{
		"true", "True", "TRUE", "false", "False", "FALSE", "yes", "Yes", "YES", "on", "On", "ON", "y", "Y", "n", "N", "no", "off", "OFF",
		"\"yes\"", "\"true\"", "'off'", "tRue", "1", "0", "1.0", "~", "null", "", "maybe", "[]", "{}", "!!bool true", "!!bool yes", "!!str true",
		"!!str yes", "!!int 1", "!flag true", "!flag yes", "2020-01-01", "!!null null", "|\n      true", "> \n      yes",
	} {
		family(fmt.Sprintf("bool %d %q", i, value), "required: true", "required: "+value)
	}
	for i, value := range []string{
		"5", "0", "-3", "+5", "007", "0x10", "0X1f", "0o17", "0O17", "017", "09", "0b11", "-0b11", "0b-11", "0o+7", "1_000", "_1", "1.5", "-1.5",
		"1e3", ".5", "1.", "1e400", ".inf", "-.inf", ".nan", "\"5\"", "99999999999999999999", "9223372036854775807", "-9223372036854775808",
		"9223372036854775808", "18446744073709551615", "true", "text", "~", "[1]", "{a: 1}", "!!int 5", "!!int \"5\"", "!!int abc", "!!float 5",
		"!!str 5", "1:30", "0x", "+", "-", "2020-01-02", "!count 5", "!!float abc", "!!timestamp abc", "!!null 5", "abcdefghijklmnop", "ééééééé",
	} {
		family(fmt.Sprintf("int %d %q", i, value), "cli: pos}", "cli: pos, maxLength: "+value+"}")
	}
	for i, value := range []string{
		"true", "No", "0x10", "1.50", "-0", "1_000", "2020-01-01", "2001-12-14t21:59:43.10-05:00", "~", "null", "Null", "\"null\"", "''", "",
		"'it''s'", "\"tab\\there \\xe9\"", "plain: no", "a # comment", "\"#\"", "- x", "[a]", "{a: b}", "!!str 12", "!!int 12", "!!int x",
		"!!binary aGVsbG8=", "!!binary |\n      aGVs\n      bG8=", "!!binary ???", "!local text", "!!map text", "<<", "!!merge <<",
		".NaN", "+.INF", "=", "@at", "`tick", "%percent", "|\n      one\n      two\n\n", "|-\n      one\n      two", "|+\n      one\n\n",
		"|2\n        indented", ">\n      one\n      two\n\n      three", ">-\n      one\n       kept\n      two", "two\n      lines", "\"two\n      lines\"",
	} {
		family(fmt.Sprintf("string %d %q", i, value), "doc: Reads one seed.", "doc: "+value)
	}

	family("anchors and aliases", "summary: track work", "summary: &s track work\n    doc: *s")
	family("an alias of a whole list", "args:\n", "may_need: &needs [steer]\n    receipt: *needs\n    result: R\n    args:\n")
	family("a later anchor of one name wins", "summary: track work", "summary: &s first\n    usage: &s second\n    doc: *s")
	family("an unknown anchor", "summary: track work", "summary: *nothing")
	family("an anchor that holds itself", "args:\n", "may_need: &self [*self]\n    args:\n")
	family("a mapping that holds itself", "args:\n", "examples: [&self {seed: *self}]\n    args:\n")
	arg := "      - {name: seed, type: seed, required: true, cli: pos}\n"
	family("a merge", arg, "      - &first {name: seed, type: seed, required: true, cli: pos}\n      - {<<: *first, name: other, required: false}\n")
	family("a merge after the keys", arg, "      - &first {name: seed, type: seed, required: true, cli: pos}\n      - {name: other, required: false, <<: *first}\n")
	family("a merge of two", arg, "      - &first {name: seed, type: seed, cli: pos, doc: first}\n      - &second {name: two, type: seed, cli: --two, doc: second, placeholder: p}\n      - {<<: [*first, *second], name: third, cli: --three}\n")
	family("a merge within a merge", arg, "      - &a {name: seed, type: seed, cli: pos, doc: a}\n      - &b {<<: *a, name: b, cli: --b, placeholder: b}\n      - {<<: *b, name: c, cli: --c}\n")
	family("a merge written in place", "doc: Reads one seed.", "<<: {doc: Merged, grant: full}")
	family("a merge of a scalar", "doc: Reads one seed.", "<<: 5")
	family("a merge of a list of scalars", "doc: Reads one seed.", "<<: [5]")
	family("a merge of an alias to a list", "doc: Reads one seed.", "may_need: &needs [steer]\n    <<: *needs")
	family("a quoted merge key", "doc: Reads one seed.", "doc: d\n    \"<<\": {grant: full}")
	family("an unknown field through a merge", "doc: Reads one seed.", "doc: d\n    <<: {colour: red}")
	types("a merge in a schema", "  merged:\n    json: {<<: &base {type: string, minLength: 2}, minLength: 3, anyOf: [*base]}\n")

	family("an unknown field of a command", "doc: Reads one seed.", "doc: Reads one seed.\n    colour: red")
	family("an unknown field of a group", "summary: track work", "summary: track work\n    colour: red\n    file: seed.yaml")
	family("an unknown field of a row", "tools: [seed_show]", "tools: [seed_show], family: seed, setting: x")
	family("an unknown field of an arg", "cli: pos}", "cli: pos, colour: red}")
	family("an unknown field of a map", "    map:\n", "    map:\n      colour: red\n")
	family("an unknown field of the file", "groups:\n", "colours: []\ngroups:\n")
	server("an unknown field of the server", "  name: attn\n", "  name: attn\n  colour: red\n")
	server("an unknown field of a script tool", "title: Record,", "title: Record, colour: red,")
	server("an unknown field beside the server", "server:\n", "other: 1\nserver:\n")
	types("an unknown field of a type", "  other:\n    json: {type: string}\n    colour: red\n")
	types("a type twice", "  seed:\n    json: {type: string}\n")
	family("a field twice", "doc: Reads one seed.", "doc: Reads one seed.\n    doc: again")
	family("a key twice three times", "doc: Reads one seed.", "doc: a\n    doc: b\n    doc: c")
	family("an unknown key twice", "doc: Reads one seed.", "doc: a\n    zz: 1\n    zz: 2")
	family("a null key", "doc: Reads one seed.", "doc: a\n    ~: 1")
	family("a number key", "doc: Reads one seed.", "doc: a\n    12: 1")
	family("a list key", "doc: Reads one seed.", "doc: a\n    ? [a, b]\n    : 1")
	family("two map keys", "doc: Reads one seed.", "doc: a\n    ? {a: 1}\n    : 1\n    ? {b: 2}\n    : 2")
	family("an alias key twice", "summary: one seed", "summary: &k doc\n    *k : a\n    *k : b")
	family("a binary key", "doc: Reads one seed.", "!!binary ZG9j: Reads one seed.")

	family("a map for a string", "doc: Reads one seed.", "doc: {a: b}")
	family("a list for a string", "doc: Reads one seed.", "doc: [a]")
	family("a tagged map for a string", "doc: Reads one seed.", "doc: !thing {a: b}")
	family("a scalar for a list", "tools: [seed_show]", "tools: seed_show")
	family("a map for a list", "tools: [seed_show]", "tools: {a: 1}")
	family("a map in a list of strings", "tools: [seed_show]", "tools: [seed_show, {a: 1}, ~, [x]]")
	rows := "    map:\n      rows:\n        - {need: Read a seed, tools: [seed_show]}\n"
	family("a scalar for a struct", rows, "    map: everything\n")
	family("a list for a struct", rows, "    map: [a]\n")
	family("a null for a struct", rows, "    map: ~\n")
	family("an empty struct", rows, "    map: {}\n    reference: {}\n    flags: []\n")
	family("a scalar in a list of structs", "args:\n", "args:\n      - seed\n      - ~\n")
	family("a map for a list of structs", "args:\n"+arg, "args: {name: seed}\n")
	family("a null list", "args:\n"+arg, "args: ~\n")
	family("a list for effect", "effect: read", "effect: [read]")
	family("a map for runs", "runs: home", "runs: {home: true}")
	family("a bool that is a list", "required: true", "required: [true]")
	family("several mistakes", "doc: Reads one seed.\n", "doc: [a]\n    colour: red\n    tool: maybe\n    anyone: {}\n")

	types("values of every kind", `  every:
    json:
      type: object
      int: 5
      negative: -5
      big: 18446744073709551615
      float: 1.5
      whole: 2.0
      exponent: 1.0e+22
      small: 1.0e-9
      hex: 0x1F
      yes: yes
      truth: true
      quoted: "5"
      nothing: ''
      date: 2020-01-02
      instant: 2001-12-14t21:59:43.10-05:00
      spaced: 2001-12-14 21:59:43.000000001
      zulu: 2001-1-2T3:4:5Z
      twospaces: 2001-12-14  21:59:43
      sixtieth: 2001-12-14T21:59:43+05:60
      notadate: 2020-13-40
      yearly: 2020-02-30
      offset: 2020-01-01T00:00:00+00:00
      list: [1, a, ~, [2, {b: ~}]]
      nested: {deeper: {deepest: [{}]}}
      tagged: !thing x
      binary: !!binary aGVsbG8=
      "quoted key": 1
      7: seven
      true: yes
`)
	family("examples", "args:\n", "examples: [{seed: s-1}, ~, {}, {seed: [1, 2.5, {a: b}], colour: red}]\n    args:\n")
	family("an example that is no map", "args:\n", "examples: [seed, [1]]\n    args:\n")
	family("examples that are no list", "args:\n", "examples: {seed: s-1}\n    args:\n")
	types("a schema that is no map", "  other:\n    json: string\n")
	types("a null schema", "  other:\n    json: ~\n    doc: d\n  another: {}\n  third: ~\n")
	types("an empty schema", "  other:\n    json: {}\n")

	other("an empty file", "")
	other("a file of comments", "# nothing\n\n")
	other("a file of one null", "~\n")
	other("a file of an empty map", "{}\n")
	other("a document start alone", "---\n")
	other("a file of a scalar", "a word\n")
	other("a file of a list", "- a\n")
	other("a second document", "commands: []\n---\ncommands: 5\n")
	other("a second document that does not parse", "commands: []\n---\n\"unclosed\n")
	other("a document end then rubbish", "commands: []\n...\n@@@\n")
	other("an unclosed quote", "commands:\n  - name: \"open\n")
	other("an unclosed flow list", "commands: [a, b\n")
	other("an unclosed flow map", "commands: {a: 1\n")
	other("a tab for indentation", "commands:\n\t- name: x\n")
	other("a bad indent", "commands:\n    - name: x\n  summary: y\n")
	other("a key without its colon", "commands:\n  - name: x\n    summary\n    doc: y\n")
	other("a map inside a plain scalar", "commands: a: b\n")
	other("a stray bracket", "]\n")
	other("a stray brace after a map", "commands: []\n}\n")
	other("a reserved character", "commands: @x\n")
	other("a bad escape", "commands: \"\\q\"\n")
	other("a bad directive", "%YAML 9.9\n---\ncommands: []\n")
	other("an undefined tag handle", "commands: !no!such x\n")
	other("a scalar after a quoted one", "commands: \"a\" b\n")
	other("a block entry out of place", "commands: - a\n")
	other("a control character", "commands: \x01\n")
	other("a byte order mark", "\xef\xbb\xbfcommands: []\n")
	other("windows line ends", "commands:\r\n  - {name: daemon, summary: s, offered: false, reason: r}\r\n")

	family("a scalar tagged a list", "cli: pos}", "cli: pos, maxLength: !!seq a}")
	other("a parse error before a bad character", "commands:\n  - {name: daemon}\n- one two\n  three: four\n")
	bomb := "  bomb:\n    json:\n      a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n"
	for i := 1; i < 7; i++ {
		bomb += fmt.Sprintf("      a%d: &a%d [%s]\n", i, i, strings.TrimSuffix(strings.Repeat(fmt.Sprintf("*a%d, ", i-1), 10), ", "))
	}
	types("aliases that multiply", bomb)

	add("no server file", map[string]string{catalog.ServerFile: "absent"})
	add("no types file", map[string]string{catalog.TypesFile: "absent"})
	add("an empty server file", map[string]string{catalog.ServerFile: "\n"})
	add("a server file of a map", map[string]string{catalog.ServerFile: "{}\n"})
	add("a types file of a map", map[string]string{catalog.TypesFile: "{}\n"})
	add("no family", map[string]string{"seed.yaml": "absent"})
	add("a file that is not yaml is left alone", map[string]string{"notes.md": "[", "deeper/x.yaml": "["})
	add("families in the order of their names", map[string]string{"a.yaml": catalogNotOffered, "z.yaml": strings.ReplaceAll(catalogNotOffered, "daemon", "later")})

	catalogBroken(add, family, server, types, other)

	broken := catalogCase{Name: "invalid utf-8", Files: map[string]string{catalog.TypesFile: catalogTypes, catalog.ServerFile: catalogServer}, Bytes: map[string][]byte{"other.yaml": []byte("commands: [\xff]\n")}}
	cases = append(cases, broken)
	for i := range cases {
		catalogLoad(&cases[i])
		cases[i].Changes = catalogChanges(catalogBase(), cases[i].Files)
	}
	return cases
}

func catalogLoad(c *catalogCase) {
	files := fstest.MapFS{}
	for name, text := range c.Files {
		files[name] = &fstest.MapFile{Data: []byte(text)}
	}
	for name, data := range c.Bytes {
		files[name] = &fstest.MapFile{Data: data}
	}
	loaded, err := catalog.Load(files)
	if err != nil {
		c.Error = err.Error()
		return
	}
	c.Catalog = catalogDigest(catalogDumped(loaded))
}

func catalogChanges(base, files map[string]string) map[string]any {
	changes := map[string]any{}
	for name, was := range base {
		text, kept := files[name]
		switch {
		case !kept:
			changes[name] = nil
		case text != was:
			changes[name] = catalogSplice(was, text)
		}
	}
	for name, text := range files {
		if _, known := base[name]; !known {
			changes[name] = text
		}
	}
	return changes
}

func catalogSplice(was, text string) []any {
	start := 0
	for start < min(len(was), len(text)) && was[start] == text[start] {
		start++
	}
	for start > 0 && start < len(was) && !utf8.RuneStart(was[start]) {
		start--
	}
	kept := 0
	for kept < min(len(was), len(text))-start && was[len(was)-1-kept] == text[len(text)-1-kept] {
		kept++
	}
	for kept > 0 && !utf8.RuneStart(was[len(was)-kept]) {
		kept--
	}
	return []any{start, len(was) - kept, text[start : len(text)-kept]}
}

func catalogBroken(add func(string, map[string]string), family, server func(name, old, new string), types, other func(string, string)) {
	seed := func(name, text string) { add(name, map[string]string{"seed.yaml": text}) }
	replaced := func(pairs ...string) string {
		text := catalogFamily
		for i := 0; i < len(pairs); i += 2 {
			if !strings.Contains(text, pairs[i]) {
				panic("the family holds no " + pairs[i])
			}
			text = strings.Replace(text, pairs[i], pairs[i+1], 1)
		}
		return text
	}
	list := "commands:\n  - {name: list, summary: list sessions, runs: home, grant: full, effect: read, doc: Lists sessions., map: {rows: [{need: See every session, tools: [list]}]}}\n"

	family("internal on a required arg", "cli: pos}", "cli: internal}")
	family("internal on a cli_only arg", "required: true, cli: pos}", "cli: internal, cli_only: true}")
	types("a null schema keyword", "  other:\n    json: {type: string, required: ~, properties: {b: ~, a: {items: [{c: ~}, 1, [~]]}}, anyOf: [{}, {type: ~}], oneOf: [1, {}], allOf: [{}], 'a/../b': ~, '': ~, '..': ~, '.': {x: ~}}\n")
	family("a null schema keyword used by a command", "type: seed, required", "type: nulled, required")
	add("a null schema keyword with its command", map[string]string{catalog.TypesFile: strings.Replace(catalogTypes, "minLength: 1}", "minLength: 1, required: null}", 1)})
	types("an empty-object union", "  either:\n    json: {anyOf: [{type: string}, {}]}\n")
	family("a map without rows", "      rows:\n        - {need: Read a seed, tools: [seed_show]}\n", "      rows: []\n")
	add("a record description over the cut with its signatures", map[string]string{
		catalog.ServerFile: strings.Replace(catalogServer, "text: Runs a script that records.}", "text: "+strings.Repeat("x", 4080)+"}", 1),
		"seed.yaml":        replaced("effect: read", "effect: read\n    upfront: true"),
	})
	server("a record description over the cut", "text: Runs a script that records.}", "text: "+strings.Repeat("é", 4097)+"}")
	server("a record description at the cut", "text: Runs a script that records.}", "text: "+strings.Repeat("é", 4096)+"}")
	server("a do description over the cut", "text: Runs a script.}", "text: "+strings.Repeat("x", 4097)+"}")
	family("a command that records and is not named", "effect: read", "effect: record")
	add("a command that records and is named", map[string]string{catalog.ServerFile: strings.Replace(catalogServer, "that records.", "that records: (seed_show).", 1), "seed.yaml": replaced("effect: read", "effect: record")})
	add("a command named only inside a word", map[string]string{catalog.ServerFile: strings.Replace(catalogServer, "that records.", "that records: seed_shows, xseed_show, seed_show_.", 1), "seed.yaml": replaced("effect: read", "effect: record")})
	family("none on a required arg", "cli: pos}", "cli: none}")
	family("a lead the server does not place", "    map:\n", "    map:\n      lead: Track work as seeds.\n")
	add("a lead the server places", map[string]string{catalog.ServerFile: strings.Replace(catalogServer, "  do:", "  leads: [list, seed, nothing]\n  do:", 1), "seed.yaml": replaced("    map:\n", "    setting: seeds_on\n    map:\n      lead: \" Track work with attn's `seed_show`, `seed_show()` and `other`. \"\n      notes: \" A note. \"\n"), "list.yaml": "commands:\n  - {name: list, summary: list sessions, runs: home, grant: full, effect: read, doc: Lists sessions., map: {lead: See sessions first., rows: [{need: \" See every session \", tools: [list], references: [a, b], guides: [c], cli_note: \" or ask \"}]}}\n"})
	family("a family that offers tools without a map", "    map:\n      rows:\n        - {need: Read a seed, tools: [seed_show]}\n", "")
	family("a map row that names a tool the family does not offer", "tools: [seed_show]", "tools: [seed_show, ask]")
	family("a map row that names no command", "tools: [seed_show]", "tools: []")
	family("a need of two lines", "need: Read a seed", "need: \"Read\\na seed\"")
	family("a need with a bar", "need: Read a seed", "need: a|b")
	family("an empty need and a note of two lines", "need: Read a seed", "need: \" \", cli_note: \"a\\nb\"")
	add("another family's shell command in a row", map[string]string{"seed.yaml": replaced("tools: [seed_show]", "tools: [seed_show], cli_extra: [daemon, nothing]"), "not-offered.yaml": catalogNotOffered})
	add("a hidden shell command in a row", map[string]string{"seed.yaml": replaced("tools: [seed_show]", "tools: [seed_show], cli_extra: [seed old]"), "not-offered.yaml": strings.Replace(catalogNotOffered, "name: daemon,", "name: seed old, hidden: true,", 1)})
	add("a shell command of the family in a row", map[string]string{"seed.yaml": replaced("tools: [seed_show]", "tools: [seed_show], cli_extra: [seed old, seed older, seed check a, seed check b]"), "not-offered.yaml": "commands:\n  - {name: seed old, summary: s, offered: false, reason: r}\n  - {name: seed older, summary: s, offered: false, reason: r}\n  - {name: seed check a, summary: s, offered: false, reason: r}\n  - {name: seed check b, summary: s, offered: false, reason: r}\n"})
	family("a shell command a row already names as a tool", "tools: [seed_show]", "tools: [seed_show], cli_extra: [seed show]")
	family("a map on a command that is not its family", "    doc: Reads one seed.\n", "    doc: Reads one seed.\n    map: {rows: [{need: Read a seed, tools: [seed_show]}]}\n")
	add("a map on a bare command that has a group", map[string]string{"seed.yaml": catalogFamily + "  - {name: seed, summary: s, offered: false, reason: r, map: {rows: []}}\n"})
	other("a bare command that offers a tool without a map", "commands:\n  - {name: list, summary: list sessions, runs: home, grant: full, effect: read, doc: Lists sessions.}\n")
	add("a bare command with its map", map[string]string{"list.yaml": list})
	family("a command without runs", "    runs: home\n", "")
	family("a command that runs nowhere", "runs: home", "runs: \"out\\tpost\"")
	family("a command without a grant", "    grant: own\n", "")
	family("a grant that is none", "grant: own", "grant: seed")
	family("a command without an effect", "    effect: read\n", "")
	family("an effect attn does not know", "effect: read", "effect: write")
	family("unless without its arg", "cli: pos}", "cli: pos, unless: clear}")
	family("unless naming an arg of another type", "cli: pos}", "cli: pos, unless: seed}")
	family("unless naming a bool arg", "cli: pos}", "cli: pos, unless: clear}\n      - {name: clear, type: flag, cli: --clear}")
	family("an error without its fix", "grant: own", "grant: own\n    errors: [{code: no_such_check}]")
	family("errors listed badly", "grant: own", "grant: own\n    errors: [{code: Bad-One}, {code: a, fix: f}, {code: a}, {code: \"\", fix: x}, {code: b, fix: \" \"}, {code: c, fix: run attn seed show}, {code: d, fix: \"{attn nothing}\"}, {code: e, fix: \"{attn seed show a b c}\"}]")
	family("a may_need that is no grant", "grant: own", "grant: own\n    may_need: [full, steer]")
	seed("a command whose family has no group", "commands:"+strings.SplitN(catalogFamily, "commands:", 2)[1])
	family("a group summary of two lines", "summary: track work\n", "summary: \"track\\nwork\"\n")
	family("a group without a summary", "summary: track work\n", "summary: \"  \"\n")
	add("not offered without its reason", map[string]string{"not-offered.yaml": strings.Replace(catalogNotOffered, ", reason: Stops the process that serves the call.", "", 1)})
	add("an offered command outside the command layer", map[string]string{"not-offered.yaml": strings.Replace(catalogNotOffered, "offered: false, ", "", 1)})
	add("outside the layer with a grant", map[string]string{"not-offered.yaml": strings.Replace(catalogNotOffered, "offered: false,", "offered: false, grant: own,", 1)})
	family("a written usage on a command the layer runs", "grant: own", "grant: own\n    usage: \"<id>\"")
	family("a receipt on a command that reads", "grant: own", "grant: own\n    result: SeedShowResult\n    receipt: [seed.id]")
	family("a receipt without a result", "effect: read", "effect: act\n    receipt: [seed.id]")
	family("a hidden command that is offered", "grant: own", "grant: own\n    hidden: true")
	family("a clients-only command", "grant: own", "grant: own\n    external: true\n    clients_only: true")
	family("a clients-only command that is not external", "grant: own", "grant: own\n    clients_only: true")
	add("upfront with a type that needs its doc", map[string]string{catalog.TypesFile: catalogTypes + "  patch_ops:\n    json: {type: string, minLength: 1}\n    needs_doc: true\n", "seed.yaml": replaced("effect: read", "effect: read\n    upfront: true", "type: seed", "type: patch_ops")})
	family("a group doc over the limit", "    summary: track work\n", "    summary: track work\n    doc: "+strings.Repeat("é", catalog.MaxGroupDocChars+1)+"\n")
	family("a group doc at the limit", "    summary: track work\n", "    summary: track work\n    doc: \"  "+strings.Repeat("é", catalog.MaxGroupDocChars)+"  \"\n")
	family("a command without a name", "name: seed show", "name: \"\"")
	seed("a command twice", catalogFamily+"  - {name: seed show, summary: again, runs: here, grant: any, effect: act, doc: d}\n")
	family("an arg twice", "cli: pos}", "cli: pos}\n      - {name: seed, type: nothing}")
	family("a type that is not there and no cli", "type: seed, required: true, cli: pos", "type: nothing")
	family("words of a string", "cli: pos}", "cli: words}")
	types("words of objects", "  items:\n    json: {type: array, items: {type: object, required: [a]}}\n  loose:\n    json: {type: array, items: {type: object, required: ~}}\n")
	add("words of an array without required", map[string]string{catalog.TypesFile: catalogTypes + "  items:\n    json: {type: array, items: {type: object}}\n", "seed.yaml": replaced("type: seed, required: true, cli: pos", "type: items, cli: words")})
	add("words of an array with required", map[string]string{catalog.TypesFile: catalogTypes + "  items:\n    json: {type: array, items: {type: object, required: [a]}}\n", "seed.yaml": replaced("type: seed, required: true, cli: pos", "type: items, cli: words")})
	family("dashes without a list", "cli: pos}", "cli: --}")
	family("flag words without a list", "cli: pos}", "cli: --x...}")
	family("short flag words", "cli: pos}", "cli: -x...}")
	family("flags without values", "cli: pos}", "cli: --a|--b}")
	family("cli_only on a required arg", "cli: pos}", "cli: --a, cli_only: true}")
	family("a setting on a required arg", "cli: pos}", "cli: pos, setting: s}")
	add("positionals that share a word badly", map[string]string{catalog.TypesFile: catalogTypes + "  id:\n    json: {type: string, pattern: \"^s-\"}\n  word:\n    json: {type: string}\n", "seed.yaml": replaced("      - {name: seed, type: seed, required: true, cli: pos}\n", "      - {name: a, type: word, cli: pos, one_of: t}\n      - {name: b, type: word, cli: pos, one_of: t}\n")})
	add("positionals that share a word well", map[string]string{catalog.TypesFile: catalogTypes + "  id:\n    json: {type: string, pattern: \"^s-\"}\n  word:\n    json: {type: string}\n  anchored:\n    json: {type: string, pattern: \"^s-.\"}\n", "seed.yaml": replaced("      - {name: seed, type: seed, required: true, cli: pos}\n", "      - {name: a, type: word, cli: pos, one_of: t}\n      - {name: b, type: id, cli: pos, one_of: t}\n      - {name: c, type: anchored, cli: pos, one_of: u}\n      - {name: d, type: id, cli: --d, one_of: u}\n")})
	family("an example that names no arg", "args:\n", "examples: [{colour: red}]\n    args:\n")
	add("sections", map[string]string{"seed.yaml": replaced("    map:\n", "    sections:\n      - {title: One, commands: [seed show, seed nothing, seed show]}\n      - {title: Two, commands: [seed show]}\n    map:\n") + "  - {name: seed note, summary: s, offered: false, reason: r}\n"})
	add("usage on a group under a group", map[string]string{"seed.yaml": replaced("commands:\n", "  - {name: seed check, summary: s, usage: u}\ncommands:\n")})
	server("a server tool without its text", "text: Runs a script.}", "text: \"  \"}")
	server("a server without an intro", "intro: Reach for attn to track work.", "intro: \" \"")
	server("a description of two lines", "description: attn's tools.", "description: \"a\\nb\"")
	server("no description", "  description: attn's tools.\n", "")
}

func catalogDigest(value any) string {
	var canonical strings.Builder
	catalogCanonical(&canonical, catalogRead(value))
	sum := sha256.Sum256([]byte(canonical.String()))
	return hex.EncodeToString(sum[:8])
}

func catalogRead(value any) any {
	printed, err := json.Marshal(value)
	if err != nil {
		panic(err)
	}
	decoder := json.NewDecoder(bytes.NewReader(printed))
	decoder.UseNumber()
	var read any
	if err := decoder.Decode(&read); err != nil {
		panic(err)
	}
	return read
}

func catalogCanonical(out *strings.Builder, value any) {
	switch value := value.(type) {
	case nil:
		out.WriteString("n")
	case bool:
		fmt.Fprintf(out, "%t;", value)
	case json.Number:
		_, signed := strconv.ParseInt(value.String(), 10, 64)
		_, unsigned := strconv.ParseUint(value.String(), 10, 64)
		if signed == nil || unsigned == nil {
			fmt.Fprintf(out, "#%s;", value)
			return
		}
		float, err := value.Float64()
		if err != nil {
			panic(err)
		}
		fmt.Fprintf(out, "f%016x;", math.Float64bits(float))
	case string:
		fmt.Fprintf(out, "s%d:%s", len(value), value)
	case []any:
		out.WriteString("[")
		for _, item := range value {
			catalogCanonical(out, item)
		}
		out.WriteString("]")
	case map[string]any:
		out.WriteString("{")
		for _, key := range catalogSorted(value) {
			catalogCanonical(out, key)
			catalogCanonical(out, value[key])
		}
		out.WriteString("}")
	}
}

func catalogShapes(sections any) map[string]any {
	shapes := map[string]any{}
	for name, section := range catalogRead(sections).(map[string]any) {
		shapes[name] = catalogShape(section)
	}
	return shapes
}

func catalogShape(section any) any {
	switch section := section.(type) {
	case map[string]any:
		entries := map[string]string{}
		for name, entry := range section {
			entries[name] = catalogDigest(entry)
		}
		return entries
	case []any:
		lines := []string{}
		for i, item := range section {
			fields, ok := item.(map[string]any)
			if !ok {
				return catalogDigest(section)
			}
			label, named := fields["name"].(string)
			if !named {
				label = strconv.Itoa(i)
			}
			lines = append(lines, label+" "+catalogDigest(item))
		}
		return lines
	}
	return catalogDigest(section)
}

// TestTheRustBuiltinCatalogIsGos holds digests of what internal/catalog/content says. make generate-types prints them again.
func TestTheRustBuiltinCatalogIsGos(t *testing.T) {
	builtin, err := catalog.Builtin()
	if err != nil {
		t.Fatal(err)
	}
	index := catalog.NewSearchIndex(catalogSearchDocs(builtin))
	searches := map[string]string{}
	for _, query := range catalogQueries {
		searches[query] = catalogDigest(catalogHits(index, []string{query}, catalogFamilies))
	}
	rustvalues.Matches(t, catalogValues+"builtin.json", map[string]any{
		"parsed":  catalogShapes(catalogDumped(builtin)),
		"answers": catalogShapes(catalogAnswersOfTheBuiltin(builtin)),
		"search":  searches,
		"pages":   catalogDigest(catalogPages(index)),
		"nearest": catalogDigest(catalogNearestOfTools(builtin)),
	})
}

func TestTheRustCatalogIsGos(t *testing.T) {
	rustvalues.Matches(t, catalogValues+"fixed.json", map[string]any{
		"refusals": catalogRefusals, "queries": catalogQueries, "families": catalogFamilies, "page_options": catalogPageOptions,
		"nearest_queries": catalogNearestQueries,
		"small_names":     catalogSmallNames,
		"small_nearest":   catalogNearest(catalogSmallQueries, catalogSmallNames),
		"hand_docs":       catalogDumped(catalogHandDocs),
		"hand":            catalogHits(catalog.NewSearchIndex(catalogHandDocs), catalogHandQueries, catalogHandFamilies),
		"receipts":        catalogReceipts(),
	})
	rustvalues.Matches(t, catalogValues+"cases.json", map[string]any{"base": catalogBase(), "cases": catalogCases()})
}
