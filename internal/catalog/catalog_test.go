package catalog

import (
	"fmt"
	"slices"
	"strings"
	"testing"
	"testing/fstest"
)

const goodTypes = `types:
  seed:
    json: {type: string, minLength: 1}
    placeholder: "<id>"
`

const goodServer = `server:
  name: attn
  description: attn's tools.
  intro: Reach for attn to track work.
  do: {title: Run commands, script: the script, text: Runs a script.}
  record: {title: Record, script: the script, text: Runs a script that records.}
  read: {title: Read, script: the script, text: Runs a read-only script.}
`

const goodNotOffered = `commands:
  - {name: daemon, usage: "[ensure|stop]", summary: run the daemon, offered: false, reason: Stops the process that serves the call.}
`

const goodFamily = `groups:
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

func catalogFS(files map[string]string) fstest.MapFS {
	fsys := fstest.MapFS{
		TypesFile:   {Data: []byte(goodTypes)},
		ServerFile:  {Data: []byte(goodServer)},
		"seed.yaml": {Data: []byte(goodFamily)},
	}
	for name, data := range files {
		fsys[name] = &fstest.MapFile{Data: []byte(data)}
	}
	return fsys
}

func TestABareCommandCarriesItsFamilysMap(t *testing.T) {
	c, err := Load(catalogFS(map[string]string{"list.yaml": "commands:\n  - {name: list, summary: list sessions, runs: home, grant: full, effect: read, doc: Lists sessions., map: {rows: [{need: See every session, tools: [list]}]}}\n"}))
	if err != nil {
		t.Fatal(err)
	}
	if got := c.Instructions(func(string) bool { return true }); !strings.Contains(got, "- See every session: list\n- Read a seed: seed_show") {
		t.Fatalf("instructions do not hold both families' rows in name order:\n%s", got)
	}
}

func TestLeadsReadInTheOrderTheServerNamesThemWhileTheirSettingIsOn(t *testing.T) {
	c, err := Load(catalogFS(map[string]string{
		ServerFile:  strings.Replace(goodServer, "  do:", "  leads: [seed, list]\n  do:", 1),
		"seed.yaml": strings.Replace(goodFamily, "    map:\n", "    map:\n      setting: seeds_on\n      lead: Track work as seeds.\n", 1),
		"list.yaml": "commands:\n  - {name: list, summary: list sessions, runs: home, grant: full, effect: read, doc: Lists sessions., map: {lead: See sessions first., rows: [{need: See every session, tools: [list]}]}}\n",
	}))
	if err != nil {
		t.Fatal(err)
	}
	if got := c.Instructions(func(string) bool { return true }); !strings.HasPrefix(got, "Track work as seeds. See sessions first. Reach for attn to track work.\n") {
		t.Fatalf("leads do not open the instructions in the server's order:\n%s", got)
	}
	if got := c.Instructions(func(string) bool { return false }); !strings.HasPrefix(got, "See sessions first. Reach for attn to track work.\n") {
		t.Fatalf("a lead whose setting is off still opens the instructions:\n%s", got)
	}
}

func TestAFamilyOrAnArgBehindASettingIsOfferedOnlyWhileItIsOn(t *testing.T) {
	c, err := Load(catalogFS(map[string]string{
		"seed.yaml": strings.Replace(goodFamily, "    map:\n", "    setting: seeds_on\n    map:\n", 1),
		"list.yaml": "commands:\n  - {name: list, summary: list sessions, runs: home, grant: full, effect: read, doc: Lists sessions., map: {rows: [{need: See every session, tools: [list]}]}, args: [{name: seed, type: seed, cli: --seed, setting: list_by_seed, doc: the seed}]}\n",
	}))
	if err != nil {
		t.Fatal(err)
	}
	list, _ := c.Command("list")
	show, _ := c.Command("seed show")
	on := func(string) bool { return true }
	off := func(string) bool { return false }
	if c.Setting(show) != "seeds_on" || c.Setting(list) != "" {
		t.Errorf("seed show waits for %q and list for %q, want seeds_on and none", c.Setting(show), c.Setting(list))
	}
	if got := c.Instructions(off); strings.Contains(got, "seed_show") || !strings.Contains(c.Instructions(on), "seed_show") {
		t.Errorf("the instructions with every setting off name the family behind one:\n%s", got)
	}
	if with, without := c.Signature(list.With(on)), c.Signature(list.With(off)); !strings.Contains(with, "seed?") || strings.Contains(without, "seed") {
		t.Errorf("list reads %s with its setting on and %s with it off", with, without)
	}
}

func TestACommandAndItsRowBehindASettingAreOfferedOnlyWhileItIsOn(t *testing.T) {
	c, err := Load(catalogFS(map[string]string{
		"note.yaml": "groups:\n  - name: note\n    usage: place\n    summary: notes\n    map:\n      rows:\n        - {need: Read a note, tools: [note_read]}\n        - {need: Find a note, tools: [note_find], setting: find_on}\ncommands:\n  - {name: note read, summary: read a note, runs: home, grant: own, effect: read, doc: Reads a note.}\n  - {name: note find, summary: find a note, runs: home, grant: own, effect: read, setting: find_on, doc: Finds a note.}\n",
	}))
	if err != nil {
		t.Fatal(err)
	}
	find, _ := c.Command("note find")
	read, _ := c.Command("note read")
	if c.Setting(find) != "find_on" || c.Setting(read) != "" {
		t.Errorf("note find waits for %q and note read for %q, want find_on and none", c.Setting(find), c.Setting(read))
	}
	if !slices.Contains(c.InstructionSettings(), "find_on") {
		t.Errorf("the instructions change with %v, want find_on among them", c.InstructionSettings())
	}
	for _, on := range []bool{true, false} {
		got := c.Instructions(func(string) bool { return on })
		if !strings.Contains(got, "note_read") || strings.Contains(got, "note_find") != on {
			t.Errorf("the instructions with the setting %v:\n%s", on, got)
		}
	}
}

func TestAChatOnlyMapAppearsOnlyInChatInstructions(t *testing.T) {
	c, err := Load(catalogFS(map[string]string{
		"chat.yaml": "groups:\n  - name: chat\n    usage: place\n    summary: chat cards\n    map:\n      setting: modules_enabled\n      chat_only: true\n      rows:\n        - {need: Put a card in your chat, tools: [chat_place]}\ncommands:\n  - {name: chat place, summary: place a card, runs: home, grant: own, effect: read, doc: Places a card.}\n",
	}))
	if err != nil {
		t.Fatal(err)
	}
	on := func(string) bool { return true }
	off := func(string) bool { return false }
	if got := c.Instructions(on); strings.Contains(got, "chat_place") {
		t.Errorf("non-chat instructions include chat_only chat_place:\n%s", got)
	}
	if got := c.InstructionsFor(on, true); !strings.Contains(got, "chat_place") {
		t.Errorf("chat instructions with setting on omit chat_place:\n%s", got)
	}
	if got := c.InstructionsFor(off, true); strings.Contains(got, "chat_place") {
		t.Errorf("chat instructions with setting off include chat_place:\n%s", got)
	}
}

func TestAnIntentMapOfAnySizeLoadsWithEveryRowAndItsClosingNote(t *testing.T) {
	const closing = "Read the newest entry first."
	for _, entries := range []int{100, 1_000} {
		var rows, commands strings.Builder
		var want []string
		for i := range entries {
			want = append(want, fmt.Sprintf("- Read archived entry %d of the shop: zarchive_entry_%d", i, i))
			fmt.Fprintf(&rows, "        - {need: Read archived entry %d of the shop, tools: [zarchive_entry_%d]}\n", i, i)
			fmt.Fprintf(&commands, "  - {name: zarchive entry-%d, summary: one entry, runs: home, grant: full, effect: read, doc: Reads one entry.}\n", i)
		}
		c, err := Load(catalogFS(map[string]string{"zarchive.yaml": "groups:\n  - name: zarchive\n    usage: \"<command>\"\n    summary: archived entries\n    map:\n      notes: " + closing + "\n      rows:\n" + rows.String() + "commands:\n" + commands.String()}))
		if err != nil {
			t.Fatalf("a family of %d entries was refused: %v", entries, err)
		}
		if got := c.Instructions(func(string) bool { return true }); !strings.HasSuffix(got, "- Read a seed: seed_show\n"+strings.Join(want, "\n")+"\n\n"+closing) {
			t.Errorf("the instructions of a family of %d entries do not end with every row and the closing note:\n%s", entries, got)
		}
	}
}

func TestLoadRefusesWhatWouldBreakAHarnessOrAnUnmarkedCommand(t *testing.T) {
	for _, tc := range []struct {
		name  string
		files map[string]string
		want  []string
	}{
		{
			name:  "an arg the CLI fills that a tool caller would have to pass",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "cli: pos}", "cli: internal}", 1)},
			want:  []string{"seed.yaml: seed show", `arg "seed"`, "cli internal on an arg that is required"},
		},
		{
			name:  "a null schema keyword",
			files: map[string]string{TypesFile: strings.Replace(goodTypes, "minLength: 1}", "minLength: 1, required: null}", 1)},
			want:  []string{"types.yaml", `type "seed", used by seed show`, `schema keyword "required" is null`},
		},
		{
			name: "an empty-object union",
			files: map[string]string{TypesFile: goodTypes + `  either:
    json: {anyOf: [{type: string}, {}]}
`},
			want: []string{"types.yaml", `type "either"`, `"anyOf" holds an empty object at 1`},
		},
		{
			name:  "a family whose map has no rows",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "      rows:\n        - {need: Read a seed, tools: [seed_show]}\n", "      rows: []\n", 1)},
			want:  []string{"seed.yaml: family \"seed\"", "map has no rows"},
		},
		{
			name: "an attn_record description over Claude Code's cut once its signatures are in it",
			files: map[string]string{
				ServerFile:  strings.Replace(goodServer, "text: Runs a script that records.}", "text: "+strings.Repeat("x", 4080)+"}", 1),
				"seed.yaml": strings.Replace(goodFamily, "effect: read", "effect: read\n    upfront: true", 1),
			},
			want: []string{"server.yaml", "the description of attn_record is 4098 characters, over the limit of 4096"},
		},
		{
			name:  "a command that records which attn_record's description does not name",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "effect: read", "effect: record", 1)},
			want:  []string{"seed.yaml: seed show", "seed_show records, so server.yaml's record.text must name it"},
		},
		{
			name:  "an attn_record description over Claude Code's cut",
			files: map[string]string{ServerFile: strings.Replace(goodServer, "text: Runs a script that records.}", "text: "+strings.Repeat("x", 4097)+"}", 1)},
			want:  []string{"server.yaml", "the description of attn_record is 4097 characters, over the limit of 4096"},
		},
		{
			name:  "an arg only a script can pass that the CLI would need",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "cli: pos}", "cli: none}", 1)},
			want:  []string{"seed.yaml: seed show", `arg "seed"`, "cli none on an arg that is required"},
		},
		{
			name:  "a lead the server does not place",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "    map:\n", "    map:\n      lead: Track work as seeds.\n", 1)},
			want:  []string{"seed.yaml: family \"seed\"", "it has a lead that server.yaml's leads does not name"},
		},
		{
			name:  "a family that offers tools without a map",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "    map:\n      rows:\n        - {need: Read a seed, tools: [seed_show]}\n", "", 1)},
			want:  []string{"seed.yaml: family \"seed\"", "offers tools but has no map"},
		},
		{
			name:  "a map row that names a tool the family does not offer",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "tools: [seed_show]", "tools: [seed_show, ask]", 1)},
			want:  []string{"seed.yaml: family \"seed\"", `names "ask", which is not a tool of this family`},
		},
		{
			name:  "a map row that names no command",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "tools: [seed_show]", "tools: []", 1)},
			want:  []string{"seed.yaml: family \"seed\"", "names no command"},
		},
		{
			name: "a shell command of another family in a map row",
			files: map[string]string{
				"seed.yaml":        strings.Replace(goodFamily, "tools: [seed_show]", "tools: [seed_show], cli_extra: [daemon]", 1),
				"not-offered.yaml": goodNotOffered,
			},
			want: []string{"seed.yaml: family \"seed\"", `cli_extra names "daemon", which is not a command of this family`},
		},
		{
			name: "a hidden shell command in a map row",
			files: map[string]string{
				"seed.yaml":        strings.Replace(goodFamily, "tools: [seed_show]", "tools: [seed_show], cli_extra: [seed old]", 1),
				"not-offered.yaml": strings.Replace(goodNotOffered, "name: daemon,", "name: seed old, hidden: true,", 1),
			},
			want: []string{`cli_extra names "seed old", which is hidden`},
		},
		{
			name:  "a shell command a map row already names as a tool",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "tools: [seed_show]", "tools: [seed_show], cli_extra: [seed show]", 1)},
			want:  []string{`cli_extra names "seed show", which tools already names`},
		},
		{
			name:  "a map on a command that is not its whole family",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "    doc: Reads one seed.\n", "    doc: Reads one seed.\n    map: {rows: [{need: Read a seed, tools: [seed_show]}]}\n", 1)},
			want:  []string{"seed.yaml: seed show", "map belongs to the family"},
		},
		{
			name:  "a bare command that offers a tool without a map",
			files: map[string]string{"list.yaml": "commands:\n  - {name: list, summary: list sessions, runs: home, grant: full, effect: read, doc: Lists sessions.}\n"},
			want:  []string{"list.yaml: family \"list\"", "offers tools but has no map"},
		},
		{
			name:  "a command without runs",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "    runs: home\n", "", 1)},
			want:  []string{"seed.yaml: seed show: runs is missing", "home or here"},
		},
		{
			name:  "a command that runs nowhere attn knows",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "runs: home", "runs: outpost", 1)},
			want:  []string{"seed.yaml: seed show", `runs is "outpost"`, "home and here"},
		},
		{
			name:  "a command without a grant",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "    grant: own\n", "", 1)},
			want:  []string{"seed.yaml: seed show: grant is missing", "any, own, full, read_repo"},
		},
		{
			name:  "a grant that is no gate and no grant name",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "grant: own", "grant: seed", 1)},
			want:  []string{"seed.yaml: seed show", `grant is "seed"`, "push_default_branch"},
		},
		{
			name:  "an offered command without an effect",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "    effect: read\n", "", 1)},
			want:  []string{"seed.yaml: seed show: effect is missing", "read, record or act"},
		},
		{
			name:  "an effect attn does not know",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "effect: read", "effect: write", 1)},
			want:  []string{"seed.yaml: seed show", `effect is "write"`, "read, record and act"},
		},
		{
			name:  "a requirement waived by an arg the command lacks",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "cli: pos}", "cli: pos, unless: clear}", 1)},
			want:  []string{"seed.yaml: seed show", `arg "seed": unless names "clear"`},
		},
		{
			name:  "an error code without its fix",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "grant: own", "grant: own\n    errors: [{code: no_such_check}]", 1)},
			want:  []string{"seed.yaml: seed show", `error "no_such_check" has no fix`},
		},
		{
			name:  "a may_need that is no grant name",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "grant: own", "grant: own\n    may_need: [full]", 1)},
			want:  []string{"seed.yaml: seed show", `may_need names "full"`},
		},
		{
			name:  "a command whose family has no group",
			files: map[string]string{"seed.yaml": "commands:" + strings.SplitN(goodFamily, "commands:", 2)[1]},
			want:  []string{"seed.yaml: seed show", `no group is named "seed"`},
		},
		{
			name:  "a group summary of more than one line",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "summary: track work\n", "summary: \"track\\nwork\"\n", 1)},
			want:  []string{"seed.yaml", `group "seed": summary is more than one line`},
		},
		{
			name:  "a command not offered without its reason",
			files: map[string]string{"not-offered.yaml": strings.Replace(goodNotOffered, ", reason: Stops the process that serves the call.", "", 1)},
			want:  []string{"not-offered.yaml: daemon: offered is false without a reason"},
		},
		{
			name:  "an offered command outside the command layer",
			files: map[string]string{"not-offered.yaml": strings.Replace(goodNotOffered, "offered: false, ", "", 1)},
			want:  []string{"not-offered.yaml: daemon: runs is missing"},
		},
		{
			name:  "a command outside the command layer that names a grant",
			files: map[string]string{"not-offered.yaml": strings.Replace(goodNotOffered, "offered: false,", "offered: false, grant: own,", 1)},
			want:  []string{"not-offered.yaml: daemon", "belong to a command the command layer runs"},
		},
		{
			name:  "a written usage on a command the layer runs",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "grant: own", "grant: own\n    usage: \"<id>\"", 1)},
			want:  []string{"seed.yaml: seed show", "usage is generated from the args"},
		},
		{
			name:  "a receipt on a command that only reads",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "grant: own", "grant: own\n    result: SeedShowResult\n    receipt: [seed.id]", 1)},
			want:  []string{"seed.yaml: seed show", "a read answers whole"},
		},
		{
			name:  "a hidden command that is offered",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "grant: own", "grant: own\n    hidden: true", 1)},
			want:  []string{"seed.yaml: seed show", "hidden is for a command that is not offered"},
		},
		{
			name: "an upfront command whose arg type needs its doc read first",
			files: map[string]string{
				TypesFile:   goodTypes + "  patch_ops:\n    json: {type: string, minLength: 1}\n    needs_doc: true\n",
				"seed.yaml": strings.Replace(strings.Replace(goodFamily, "effect: read", "effect: read\n    upfront: true", 1), "type: seed", "type: patch_ops", 1),
			},
			want: []string{"seed.yaml: seed show", `arg "seed" uses type "patch_ops" which needs its doc read first`},
		},
		{
			name:  "a group doc over the concise tripwire",
			files: map[string]string{"seed.yaml": strings.Replace(goodFamily, "    summary: track work\n", "    summary: track work\n    doc: "+strings.Repeat("x", MaxGroupDocChars+1)+"\n", 1)},
			want:  []string{"seed.yaml", `group "seed": doc is 1301 characters, over the limit of 1300`},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			_, err := Load(catalogFS(tc.files))
			if err == nil {
				t.Fatalf("Load accepted the catalog")
			}
			for _, want := range tc.want {
				if !strings.Contains(err.Error(), want) {
					t.Errorf("error %q does not name %q", err, want)
				}
			}
		})
	}
}
