package catalog

import (
	"bytes"
	"embed"
	"errors"
	"fmt"
	"io/fs"
	"path"
	"regexp"
	"slices"
	"sort"
	"strings"
	"sync"
	"unicode/utf8"

	"gopkg.in/yaml.v3"
)

//go:embed content
var content embed.FS

const (
	TypesFile  = "types.yaml"
	ServerFile = "server.yaml"

	// Claude Code 2.1.353 cuts the description of a tool in every request at 4,096 characters.
	MaxUpfrontChars = 4096

	// Measured max group doc across 32 catalog groups after trimming module.yaml: 1,245 chars (vent, 2026-12-21).
	// 1,300 catches multi-paragraph group essays without cramping focused overviews.
	MaxGroupDocChars = 1300
)

type Runs string

const (
	RunsHome Runs = "home"
	RunsHere Runs = "here"
)

type Effect string

const (
	EffectRead   Effect = "read"
	EffectRecord Effect = "record"
	EffectAct    Effect = "act"
)

var gates = []string{"any", "own", "full"}

var errorCodePattern = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[a-z][a-z0-9_]*$`) })

var grantNames = []string{"read_repo", "push_repo", "push_workflows", "push_default_branch", "use_host", "net_read", "net_write", "steer", "approve"}

type Catalog struct {
	Server   Server
	Types    map[string]Type
	Groups   []Group
	Commands []Command
}

type Server struct {
	Name        string     `yaml:"name"`
	Description string     `yaml:"description"`
	Intro       string     `yaml:"intro"`
	Leads       []string   `yaml:"leads"`
	Do          ScriptTool `yaml:"do"`
	Record      ScriptTool `yaml:"record"`
	Read        ScriptTool `yaml:"read"`
	Errors      []Error    `yaml:"errors"`
}

type ScriptTool struct {
	Title  string `yaml:"title"`
	Text   string `yaml:"text"`
	Script string `yaml:"script"`
}

type Type struct {
	Schema      map[string]any `yaml:"json"`
	Doc         string         `yaml:"doc"`
	Placeholder string         `yaml:"placeholder"`
	Clears      bool           `yaml:"clears"`
	NeedsDoc    bool           `yaml:"needs_doc"`
}

type Group struct {
	Name      string     `yaml:"name"`
	Summary   string     `yaml:"summary"`
	Usage     string     `yaml:"usage"`
	Doc       string     `yaml:"doc"`
	Flags     []Flag     `yaml:"flags"`
	Sections  []Section  `yaml:"sections"`
	Reference *Reference `yaml:"reference"`
	Map       *FamilyMap `yaml:"map"`
	Setting   string     `yaml:"setting"`
	File      string     `yaml:"-"`
}

type FamilyMap struct {
	Setting  string   `yaml:"setting"`
	ChatOnly bool     `yaml:"chat_only"`
	Lead     string   `yaml:"lead"`
	Rows     []MapRow `yaml:"rows"`
	Notes    string   `yaml:"notes"`
}

type MapRow struct {
	Need       string   `yaml:"need"`
	Tools      []string `yaml:"tools"`
	References []string `yaml:"references"`
	Guides     []string `yaml:"guides"`
	CLIExtra   []string `yaml:"cli_extra"`
	CLINote    string   `yaml:"cli_note"`
	Family     string   `yaml:"-"`
	Setting    string   `yaml:"setting"`
}

func (r MapRow) reading() string {
	names := slices.Clone(r.References)
	for _, topic := range r.Guides {
		names = append(names, "guide "+topic)
	}
	return strings.Join(names, ", ")
}

type Flag struct {
	Name        string `yaml:"name"`
	Placeholder string `yaml:"placeholder"`
	Doc         string `yaml:"doc"`
	Target      bool   `yaml:"target"`
}

type Section struct {
	Title    string   `yaml:"title"`
	Text     string   `yaml:"text"`
	Commands []string `yaml:"commands"`
}

type Reference struct {
	Folder string `yaml:"folder"`
	Name   string `yaml:"name"`
	Title  string `yaml:"title"`
	Intro  string `yaml:"intro"`
}

type Command struct {
	Name              string           `yaml:"name"`
	Summary           string           `yaml:"summary"`
	Tool              bool             `yaml:"tool"`
	Upfront           bool             `yaml:"upfront"`
	Runs              Runs             `yaml:"runs"`
	Grant             string           `yaml:"grant"`
	MayNeed           []string         `yaml:"may_need"`
	Doc               string           `yaml:"doc"`
	Args              []Arg            `yaml:"args"`
	Effect            Effect           `yaml:"effect"`
	External          bool             `yaml:"external"`
	ClientsOnly       bool             `yaml:"clients_only"`
	NeedsSession      bool             `yaml:"needs_session"`
	Anyone            bool             `yaml:"anyone"`
	Caller            string           `yaml:"caller"`
	RunsWithoutDaemon bool             `yaml:"runs_without_daemon"`
	Result            string           `yaml:"result"`
	Returns           string           `yaml:"returns"`
	Receipt           []string         `yaml:"receipt"`
	Picture           string           `yaml:"picture"`
	Errors            []Error          `yaml:"errors"`
	Examples          []map[string]any `yaml:"examples"`
	Offered           *bool            `yaml:"offered"`
	Reason            string           `yaml:"reason"`
	Usage             string           `yaml:"usage"`
	Hidden            bool             `yaml:"hidden"`
	Map               *FamilyMap       `yaml:"map"`
	Setting           string           `yaml:"setting"`
	File              string           `yaml:"-"`

	// BotsOnly offers the command only to the agents of a bot's chats, as a tool of its own: to its own chat, and all but
	// say and bot_msg to its routines' chats. No script, map or CLI has such a command.
	BotsOnly bool `yaml:"bots_only"`
}

type Error struct {
	Code  string `yaml:"code"`
	Fix   string `yaml:"fix"`
	Usage bool   `yaml:"usage"`
}

type Arg struct {
	Name        string   `yaml:"name"`
	Type        string   `yaml:"type"`
	Required    bool     `yaml:"required"`
	List        bool     `yaml:"list"`
	CLI         string   `yaml:"cli"`
	CLIName     string   `yaml:"cli_name"`
	Stdin       bool     `yaml:"stdin"`
	File        bool     `yaml:"file"`
	Piped       bool     `yaml:"piped"`
	CLIOnly     bool     `yaml:"cli_only"`
	Values      []string `yaml:"values"`
	OneOf       string   `yaml:"one_of"`
	Unless      string   `yaml:"unless"`
	MaxLength   int      `yaml:"maxLength"`
	Placeholder string   `yaml:"placeholder"`
	Doc         string   `yaml:"doc"`
	Setting     string   `yaml:"setting"`
}

const CLIInternal = "internal"

func (a Arg) Internal() bool { return a.CLI == CLIInternal }

const cliNone = "none"

func (a Arg) ToolOnly() bool { return a.CLI == cliNone }

func (a Arg) takenByTool() bool { return !a.CLIOnly && !a.Internal() }

func (a Arg) requiredByTool() bool { return a.Required && a.Unless == "" }

func (a Arg) AfterDashes() bool { return a.CLI == "--" }

func (a Arg) FlagWords() string {
	if name, ok := strings.CutSuffix(a.CLI, "..."); ok && strings.HasPrefix(name, "--") && len(name) > 2 {
		return strings.TrimPrefix(name, "--")
	}
	return ""
}

type familyFile struct {
	Groups   []Group   `yaml:"groups"`
	Commands []Command `yaml:"commands"`
}

type typesFile struct {
	Types map[string]Type `yaml:"types"`
}

type serverFile struct {
	Server Server `yaml:"server"`
}

func Builtin() (*Catalog, error) {
	sub, err := fs.Sub(content, "content")
	if err != nil {
		return nil, err
	}
	return Load(sub)
}

func Load(fsys fs.FS) (*Catalog, error) {
	c := &Catalog{}
	var server serverFile
	if err := decode(fsys, ServerFile, &server); err != nil {
		return nil, err
	}
	c.Server = server.Server
	var types typesFile
	if err := decode(fsys, TypesFile, &types); err != nil {
		return nil, err
	}
	c.Types = types.Types
	names, err := fs.Glob(fsys, "*.yaml")
	if err != nil {
		return nil, err
	}
	for _, name := range names {
		if name == TypesFile || name == ServerFile {
			continue
		}
		var family familyFile
		if err := decode(fsys, name, &family); err != nil {
			return nil, err
		}
		for i := range family.Groups {
			group := &family.Groups[i]
			group.File = name
			if group.Setting != "" && group.Map != nil {
				group.Map.Setting = group.Setting
			}
		}
		for i := range family.Commands {
			family.Commands[i].File = name
		}
		c.Groups = append(c.Groups, family.Groups...)
		c.Commands = append(c.Commands, family.Commands...)
	}
	if problems := c.check(); len(problems) > 0 {
		return nil, errors.New(strings.Join(problems, "\n"))
	}
	return c, nil
}

func decode(fsys fs.FS, name string, into any) error {
	data, err := fs.ReadFile(fsys, name)
	if err != nil {
		return err
	}
	decoder := yaml.NewDecoder(bytes.NewReader(data))
	decoder.KnownFields(true)
	if err := decoder.Decode(into); err != nil {
		return fmt.Errorf("%s: %w", name, err)
	}
	return nil
}

func (c *Catalog) Command(name string) (*Command, bool) {
	for i := range c.Commands {
		if c.Commands[i].Name == name {
			return &c.Commands[i], true
		}
	}
	return nil, false
}

func (c *Catalog) Group(name string) (*Group, bool) {
	for i := range c.Groups {
		if c.Groups[i].Name == name {
			return &c.Groups[i], true
		}
	}
	return nil, false
}

func (c *Catalog) LayerFamilies() []string {
	var out []string
	for _, top := range c.TopLevel() {
		if slices.ContainsFunc(c.FamilyCommands(top.Name), (*Command).ThroughLayer) {
			out = append(out, top.Name)
		}
	}
	return out
}

func (c *Catalog) FamilyCommands(family string) []*Command {
	var out []*Command
	if bare, ok := c.Command(family); ok {
		out = append(out, bare)
	}
	return append(out, c.GroupCommands(family)...)
}

func (c *Catalog) GroupCommands(group string) []*Command {
	var out []*Command
	for i := range c.Commands {
		if strings.HasPrefix(c.Commands[i].Name, group+" ") && !c.Commands[i].ClientsOnly {
			out = append(out, &c.Commands[i])
		}
	}
	return out
}

func (c *Catalog) Setting(cmd *Command) string {
	if cmd.Setting != "" {
		return cmd.Setting
	}
	family, _, _ := strings.Cut(cmd.Name, " ")
	if group, ok := c.Group(family); ok {
		return group.Setting
	}
	return ""
}

func (c *Command) With(on func(setting string) bool) *Command {
	offered := *c
	offered.Args = nil
	for _, a := range c.Args {
		if a.Setting == "" || on(a.Setting) {
			offered.Args = append(offered.Args, a)
		}
	}
	return &offered
}

func (c *Catalog) WithoutGatedArgs() *Catalog {
	always := *c
	always.Commands = make([]Command, len(c.Commands))
	for i := range c.Commands {
		always.Commands[i] = *c.Commands[i].With(func(string) bool { return false })
	}
	return &always
}

func (c *Command) ToolName() string {
	return strings.NewReplacer(" ", "_", "-", "_").Replace(c.Name)
}

func (c *Command) IsOffered() bool { return c.Offered == nil || *c.Offered }

func (c *Command) ThroughLayer() bool { return c.Runs != "" }

// IsTool holds for a command that every session's agent is offered.
func (c *Command) IsTool() bool { return c.ThroughLayer() && c.IsOffered() && !c.IsLaunchTool() }

func (c *Command) IsLaunchTool() bool { return c.BotsOnly }

type TopLevel struct {
	Name    string
	Summary string
	Hidden  bool
	Group   *Group
	Command *Command
}

func (c *Catalog) TopLevel() []TopLevel {
	var out []TopLevel
	for i := range c.Groups {
		if g := &c.Groups[i]; !strings.Contains(g.Name, " ") {
			out = append(out, TopLevel{Name: g.Name, Summary: g.Summary, Hidden: g.Setting != "", Group: g})
		}
	}
	for i := range c.Commands {
		cmd := &c.Commands[i]
		if strings.Contains(cmd.Name, " ") || cmd.IsLaunchTool() {
			continue
		}
		if _, grouped := c.Group(cmd.Name); grouped {
			continue
		}
		out = append(out, TopLevel{Name: cmd.Name, Summary: cmd.Summary, Hidden: cmd.Hidden, Command: cmd})
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out
}

func (c *Catalog) ArgType(a Arg) Type { return c.Types[a.Type] }

func (c *Catalog) check() []string {
	var problems []string
	add := func(format string, args ...any) { problems = append(problems, fmt.Sprintf(format, args...)) }

	for _, upfront := range []struct{ name, text, cut string }{
		{"attn_do", c.DoDescription(), "cut do.text or a command's upfront: true"},
		{"attn_record", c.RecordDescription(), "cut record.text or a command's upfront: true"},
	} {
		if n := utf8.RuneCountInString(upfront.text); n > MaxUpfrontChars {
			add("%s: the description of %s is %d characters, over the limit of %d that Claude Code keeps; %s", ServerFile, upfront.name, n, MaxUpfrontChars, upfront.cut)
		}
	}
	for _, tool := range []struct {
		name string
		ScriptTool
	}{{"do", c.Server.Do}, {"record", c.Server.Record}, {"read", c.Server.Read}} {
		if tool.Title == "" || strings.TrimSpace(tool.Text) == "" || tool.Script == "" {
			add("%s: server %s needs a title, a text and a script", ServerFile, tool.name)
		}
	}
	if n := utf8.RuneCountInString(c.ReadDescription()); n > MaxUpfrontChars {
		add("%s: the description of attn_read is %d characters, over the limit of %d that Claude Code keeps; cut read.text", ServerFile, n, MaxUpfrontChars)
	}
	if strings.TrimSpace(c.Server.Intro) == "" {
		add("%s: server intro is empty", ServerFile)
	}
	if strings.TrimSpace(c.Server.Description) == "" || strings.Contains(strings.TrimSpace(c.Server.Description), "\n") {
		add("%s: server description must be one line", ServerFile)
	}
	checkErrors := func(where string, list []Error) {
		codes := map[string]bool{}
		for _, e := range list {
			switch {
			case !errorCodePattern().MatchString(e.Code):
				add("%s: error code %q is not a lower_snake_case name", where, e.Code)
			case codes[e.Code]:
				add("%s: error %q is listed twice", where, e.Code)
			case strings.TrimSpace(e.Fix) == "":
				add("%s: error %q has no fix", where, e.Code)
			}
			for _, problem := range c.MentionProblems(e.Fix) {
				add("%s: error %q: %s", where, e.Code, problem)
			}
			codes[e.Code] = true
		}
	}
	checkErrors(ServerFile, c.Server.Errors)

	typeNames := make([]string, 0, len(c.Types))
	for name := range c.Types {
		typeNames = append(typeNames, name)
	}
	sort.Strings(typeNames)
	for _, name := range typeNames {
		t := c.Types[name]
		if t.Schema == nil {
			add("%s: type %q has no json schema", TypesFile, name)
			continue
		}
		for _, problem := range schemaProblems(t.Schema, "") {
			add("%s: type %q, used by %s: %s", TypesFile, name, c.commandsUsing(name), problem)
		}
	}

	seen := map[string]bool{}
	for i := range c.Commands {
		cmd := &c.Commands[i]
		where := fmt.Sprintf("%s: %s", cmd.File, cmd.Name)
		if cmd.Name == "" {
			add("%s: a command has no name", cmd.File)
			continue
		}
		if seen[cmd.Name] {
			add("%s: defined twice", where)
		}
		seen[cmd.Name] = true
		top := !strings.Contains(cmd.Name, " ")
		if family, _, multiword := strings.Cut(cmd.Name, " "); multiword {
			if _, ok := c.Group(family); !ok {
				add("%s: no group is named %q; add the group for the family", where, family)
			}
		}
		switch cmd.Runs {
		case RunsHome, RunsHere:
		case "":
			if cmd.IsOffered() {
				add("%s: runs is missing; name where the command runs: home or here", where)
			}
			if len(cmd.Args) > 0 || cmd.Result != "" || len(cmd.Errors) > 0 || cmd.Grant != "" {
				add("%s: args, result, errors and grant belong to a command the command layer runs; name where it runs", where)
			}
		default:
			add("%s: runs is %q; accepted values are home and here", where, cmd.Runs)
		}
		switch cmd.Effect {
		case EffectRead, EffectRecord, EffectAct:
		case "":
			if cmd.IsOffered() {
				add("%s: effect is missing; name what the command changes: read, record or act", where)
			}
		default:
			add("%s: effect is %q; accepted values are read, record and act", where, cmd.Effect)
		}
		if cmd.Usage != "" && cmd.ThroughLayer() {
			add("%s: usage is generated from the args of a command the command layer runs; remove it", where)
		}
		if _, grouped := c.Group(cmd.Name); cmd.Map != nil && (!top || grouped) {
			add("%s: map belongs to the family: put it on the group, or on the command only when the command is the whole family", where)
		}
		if cmd.IsLaunchTool() && (!top || !cmd.Tool || !cmd.ThroughLayer() || !cmd.IsOffered() || cmd.Map != nil) {
			add("%s: bots_only is for an offered command of one word with tool: true and no map", where)
		}
		if (cmd.Tool || cmd.Upfront) && !cmd.IsTool() && !cmd.IsLaunchTool() {
			add("%s: tool and upfront are for an offered command", where)
		}
		if cmd.Returns != "" && !cmd.IsTool() {
			add("%s: returns shows the result's shape in a tool's signature, so it is for an offered command", where)
		}
		if cmd.Tool && cmd.Upfront {
			add("%s: upfront lists a command in attn_do's or attn_record's description, and a command served as a tool has a description of its own", where)
		}
		if cmd.IsTool() && cmd.Effect == EffectRecord && !namesWord(c.Server.Record.Text, cmd.ToolName()) {
			add("%s: %s records, so %s's record.text must name it among the commands that record", where, cmd.ToolName(), ServerFile)
		}
		if cmd.ClientsOnly && (!cmd.External || !cmd.IsTool()) {
			add("%s: clients_only is for an offered command with external: true", where)
		}
		if cmd.Hidden && cmd.IsOffered() {
			add("%s: hidden is for a command that is not offered", where)
		}
		switch {
		case !cmd.ThroughLayer():
		case cmd.Grant == "":
			add("%s: grant is missing; name the grant the command needs: %s", where, strings.Join(slices.Concat(gates, grantNames), ", "))
		case !slices.Contains(gates, cmd.Grant) && !slices.Contains(grantNames, cmd.Grant):
			add("%s: grant is %q; accepted values are %s", where, cmd.Grant, strings.Join(slices.Concat(gates, grantNames), ", "))
		}
		for _, need := range cmd.MayNeed {
			if !slices.Contains(grantNames, need) {
				add("%s: may_need names %q; accepted values are %s", where, need, strings.Join(grantNames, ", "))
			}
		}
		if cmd.RunsWithoutDaemon && cmd.Runs != RunsHere {
			add("%s: runs_without_daemon needs runs: here; a command that answers with no daemon runs on the caller's machine", where)
		}
		if !cmd.IsOffered() {
			if strings.TrimSpace(cmd.Reason) == "" {
				add("%s: offered is false without a reason", where)
			}
		}
		if strings.TrimSpace(cmd.Summary) == "" {
			add("%s: summary is missing", where)
		}
		if strings.Contains(strings.TrimSpace(cmd.Summary), "\n") {
			add("%s: summary is more than one line", where)
		}
		if strings.TrimSpace(cmd.Doc) == "" && cmd.ThroughLayer() {
			add("%s: doc is missing", where)
		}
		if len(cmd.Receipt) > 0 && (cmd.Result == "" || cmd.Effect == EffectRead) {
			add("%s: receipt cuts the result of a command that changes something; a read answers whole", where)
		}
		checkErrors(where, cmd.Errors)
		args := map[string]bool{}
		for _, a := range cmd.Args {
			argWhere := fmt.Sprintf("%s: arg %q", where, a.Name)
			if args[a.Name] {
				add("%s: defined twice", argWhere)
			}
			args[a.Name] = true
			if _, ok := c.Types[a.Type]; !ok {
				add("%s: type %q is not in %s", argWhere, a.Type, TypesFile)
			} else if cmd.Upfront && c.Types[a.Type].NeedsDoc {
				add("%s: upfront lists commands callers can invoke from their signature alone, but arg %q uses type %q which needs its doc read first", where, a.Name, a.Type)
			}
			if a.CLI == "" {
				add("%s: cli is missing; name the mapping: pos, rest, words, a flag, --a|--b, -m+, internal or none", argWhere)
			}
			if items, _ := c.Types[a.Type].Schema["items"].(map[string]any); a.CLI == "words" && (c.Types[a.Type].Schema["type"] != "array" || items["required"] == nil) {
				add("%s: cli words takes an array of objects whose required fields are the words of each item", argWhere)
			}
			if (a.AfterDashes() || a.FlagWords() != "") && !a.List {
				add("%s: cli %q takes several words, so the arg is a list", argWhere, a.CLI)
			}
			if a.CLI == "pos" && a.OneOf != "" {
				if problem := c.sharedPositionalProblem(cmd, a); problem != "" {
					add("%s: %s", argWhere, problem)
				}
			}
			if a.Unless != "" && !slices.ContainsFunc(cmd.Args, func(other Arg) bool { return other.Name == a.Unless && other.Type == "bool" }) {
				add("%s: unless names %q, which is not a bool arg of this command", argWhere, a.Unless)
			}
			if strings.Contains(a.CLI, "|") && len(a.Values) == 0 {
				add("%s: cli %q maps values to flags, but the arg has no values", argWhere, a.CLI)
			}
			if a.Internal() && (a.Required || a.CLIOnly) {
				add("%s: cli internal on an arg that is required or cli_only; the CLI fills it alone, and a tool call leaves it out", argWhere)
			}
			if a.ToolOnly() && (a.Required || a.CLIOnly) {
				add("%s: cli none on an arg that is required or cli_only; the CLI must be able to make the call without it", argWhere)
			}
			if a.CLIOnly && a.Required {
				add("%s: cli_only on an arg that is required; a tool must be able to make the call without it", argWhere)
			}
			if a.Setting != "" && (a.Required || cmd.Upfront || cmd.Tool) {
				add("%s: setting on an arg of a command that needs it, or that is served whatever the setting says; an agent must be able to make the call without it", argWhere)
			}
		}
		for _, example := range cmd.Examples {
			for key := range example {
				if !args[key] {
					add("%s: example names %q, which is not an arg", where, key)
				}
			}
		}
	}

	for gi := range c.Groups {
		g := &c.Groups[gi]
		switch summary := strings.TrimSpace(g.Summary); {
		case summary == "":
			add("%s: group %q: summary is missing", g.File, g.Name)
		case strings.Contains(summary, "\n"):
			add("%s: group %q: summary is more than one line; put the paragraph in doc", g.File, g.Name)
		}
		if g.Usage != "" && strings.Contains(g.Name, " ") {
			add("%s: group %q: usage is for a top-level group", g.File, g.Name)
		}
		if n := utf8.RuneCountInString(strings.TrimSpace(g.Doc)); n > MaxGroupDocChars {
			add("%s: group %q: doc is %d characters, over the limit of %d; keep group docs concise and point to a guide or reference", g.File, g.Name, n, MaxGroupDocChars)
		}
		listed := map[string]bool{}
		for _, section := range g.Sections {
			for _, name := range section.Commands {
				if _, ok := c.Command(name); !ok {
					add("%s: group %q: section %q names %q, which is not a command", g.File, g.Name, section.Title, name)
				}
				if listed[name] {
					add("%s: group %q: %q is in two sections", g.File, g.Name, name)
				}
				listed[name] = true
			}
		}
		if len(g.Sections) == 0 {
			continue
		}
		for _, cmd := range c.GroupCommands(g.Name) {
			if !listed[cmd.Name] {
				add("%s: group %q: %q is in no section", g.File, g.Name, cmd.Name)
			}
		}
	}
	return append(problems, c.mapProblems()...)
}

func (c *Catalog) Tools(family string) []*Command {
	var tools []*Command
	for _, cmd := range c.FamilyCommands(family) {
		if cmd.IsTool() {
			tools = append(tools, cmd)
		}
	}
	return tools
}

func (c *Catalog) Offers(family string) bool { return len(c.Tools(family)) > 0 }

func (t TopLevel) Map() *FamilyMap {
	if t.Group != nil {
		return t.Group.Map
	}
	return t.Command.Map
}

func (t TopLevel) File() string {
	if t.Group != nil {
		return t.Group.File
	}
	return t.Command.File
}

type IntentLead struct {
	Family  string
	Setting string
	Text    string
}

type IntentMap struct {
	Opening string
	Leads   []IntentLead
	Rows    []MapRow
	Notes   []string
}

func (c *Catalog) IntentMap(on func(setting string) bool) IntentMap {
	return c.IntentMapFor(on, true)
}

func (c *Catalog) IntentMapFor(on func(setting string) bool, isChat bool) IntentMap {
	var m IntentMap
	leadOf := map[string]IntentLead{}
	for _, top := range c.TopLevel() {
		family := top.Map()
		if family == nil || family.Setting != "" && !on(family.Setting) || family.ChatOnly && !isChat {
			continue
		}
		if lead := strings.TrimSpace(family.Lead); lead != "" {
			leadOf[top.Name] = IntentLead{Family: top.Name, Setting: family.Setting, Text: lead}
		}
		for _, row := range family.Rows {
			row.Family = top.Name
			if row.Setting == "" {
				row.Setting = family.Setting
			} else if !on(row.Setting) {
				continue
			}
			m.Rows = append(m.Rows, row)
		}
		if text := strings.TrimSpace(family.Notes); text != "" {
			m.Notes = append(m.Notes, text)
		}
	}
	var opening []string
	for _, family := range c.Server.Leads {
		if lead, on := leadOf[family]; on {
			m.Leads = append(m.Leads, lead)
			opening = append(opening, lead.Text)
		}
	}
	m.Opening = strings.Join(append(opening, strings.TrimSpace(c.Server.Intro)), " ")
	return m
}

func (r MapRow) line(commands string) string {
	line := "- " + strings.TrimSpace(r.Need) + ": " + commands
	if reading := r.reading(); reading != "" {
		line += " (" + reading + ")"
	}
	return line
}

func (r MapRow) ShellOnly() bool { return len(r.Tools) == 0 }

func (r MapRow) ToolLine() string { return r.line(strings.Join(r.Tools, ", ")) }

func (c *Catalog) ShellLine(r MapRow) string {
	var names []string
	for _, tool := range r.Tools {
		if cmd, ok := c.toolNamed(tool); ok {
			names = append(names, cmd.Name)
		}
	}
	line := r.line(shellCommands(append(names, r.CLIExtra...)))
	if note := strings.TrimSpace(r.CLINote); note != "" {
		line += ". " + note
	}
	return line
}

func shellCommands(names []string) string {
	var commands []string
	for i := 0; i < len(names); {
		parent := names[i][:strings.LastIndex(names[i], " ")+1]
		var verbs []string
		for ; i < len(names) && names[i][:strings.LastIndex(names[i], " ")+1] == parent; i++ {
			verbs = append(verbs, names[i][len(parent):])
		}
		verb := strings.Join(verbs, "|")
		if len(verbs) > 1 {
			verb = "<" + verb + ">"
		}
		commands = append(commands, "`attn "+parent+verb+"`")
	}
	return strings.Join(commands, ", ")
}

var toolInText = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile("(?:attn's )?`([a-z_]+)(\\(\\))?`") })

func (c *Catalog) ShellLead(l IntentLead) string {
	return toolInText().ReplaceAllStringFunc(l.Text, func(match string) string {
		if cmd, ok := c.toolNamed(toolInText().FindStringSubmatch(match)[1]); ok {
			return "`attn " + cmd.Name + "`"
		}
		return match
	})
}

func (c *Catalog) toolNamed(name string) (*Command, bool) {
	for i := range c.Commands {
		if cmd := &c.Commands[i]; cmd.IsTool() && cmd.ToolName() == name {
			return cmd, true
		}
	}
	return nil, false
}

func (c *Catalog) Instructions(on func(setting string) bool) string {
	return c.InstructionsFor(on, false)
}

func (c *Catalog) InstructionsFor(on func(setting string) bool, isChat bool) string {
	m := c.IntentMapFor(on, isChat)
	parts := []string{m.Opening}
	var lines []string
	for _, row := range m.Rows {
		if !row.ShellOnly() {
			lines = append(lines, row.ToolLine())
		}
	}
	if len(lines) > 0 {
		parts = append(parts, strings.Join(lines, "\n"))
	}
	return strings.Join(append(parts, m.Notes...), "\n\n")
}

func (c *Catalog) InstructionSettings() []string {
	var keys []string
	for _, top := range c.TopLevel() {
		m := top.Map()
		if m == nil {
			continue
		}
		settings := []string{m.Setting}
		for _, row := range m.Rows {
			settings = append(settings, row.Setting)
		}
		for _, key := range settings {
			if key != "" && !slices.Contains(keys, key) {
				keys = append(keys, key)
			}
		}
	}
	slices.Sort(keys)
	return keys
}

func (c *Catalog) DoDescription() string {
	return c.scriptDescription(c.Server.Do.Text, func(e Effect) bool { return e == EffectAct })
}

func (c *Catalog) RecordDescription() string {
	return c.scriptDescription(c.Server.Record.Text, func(e Effect) bool { return e != EffectAct })
}

func (c *Catalog) ReadDescription() string {
	return strings.TrimSpace(c.Server.Read.Text)
}

func namesWord(text, word string) bool {
	return regexp.MustCompile(`(^|[^a-z_])` + regexp.QuoteMeta(word) + `([^a-z_]|$)`).MatchString(text)
}

func (c *Catalog) scriptDescription(text string, runs func(Effect) bool) string {
	parts := []string{strings.TrimSpace(text)}
	for i := range c.Commands {
		if c.Commands[i].Upfront && runs(c.Commands[i].Effect) {
			parts = append(parts, c.Signature(&c.Commands[i]))
		}
	}
	return strings.Join(parts, "\n")
}

func (c *Catalog) mapProblems() []string {
	var problems []string
	for _, top := range c.TopLevel() {
		add := func(format string, args ...any) {
			problems = append(problems, fmt.Sprintf("%s: family %q: ", top.File(), top.Name)+fmt.Sprintf(format, args...))
		}
		tools := map[string]bool{}
		for _, cmd := range c.Tools(top.Name) {
			tools[cmd.ToolName()] = true
		}
		m := top.Map()
		if m == nil {
			if len(tools) > 0 {
				add("it offers tools but has no map; add map rows that say when to reach for them, because the intent map is how an agent finds a tool")
			}
			continue
		}
		if len(m.Rows) == 0 {
			add("map has no rows")
		}
		if strings.TrimSpace(m.Lead) != "" && !slices.Contains(c.Server.Leads, top.Name) {
			add("it has a lead that %s's leads does not name; add the family there, in the order the leads should read", ServerFile)
		}
		for _, row := range m.Rows {
			if strings.TrimSpace(row.Need) == "" || strings.Contains(row.Need, "|") || strings.Contains(strings.TrimSpace(row.Need), "\n") {
				add("a map row's need must be one line without |")
			}
			if len(row.Tools) == 0 && len(row.CLIExtra) == 0 {
				add("map row %q names no command", row.Need)
			}
			if strings.Contains(strings.TrimSpace(row.CLINote), "\n") {
				add("map row %q: cli_note is more than one line", row.Need)
			}
			for _, name := range row.CLIExtra {
				cmd, ok := c.Command(name)
				switch {
				case !ok || !slices.Contains(c.FamilyCommands(top.Name), cmd):
					add("map row %q: cli_extra names %q, which is not a command of this family", row.Need, name)
				case cmd.Hidden:
					add("map row %q: cli_extra names %q, which is hidden", row.Need, name)
				case slices.Contains(row.Tools, cmd.ToolName()):
					add("map row %q: cli_extra names %q, which tools already names", row.Need, name)
				}
			}
			for _, name := range row.Tools {
				if !tools[name] {
					add("map row %q names %q, which is not a tool of this family", row.Need, name)
				}
			}
		}
	}
	return problems
}

func (c *Catalog) commandsUsing(typeName string) string {
	var names []string
	for _, cmd := range c.Commands {
		if slices.ContainsFunc(cmd.Args, func(a Arg) bool { return a.Type == typeName }) {
			names = append(names, cmd.Name)
		}
	}
	if len(names) == 0 {
		return "no command"
	}
	return strings.Join(names, ", ")
}

func schemaProblems(schema map[string]any, at string) []string {
	var problems []string
	keys := make([]string, 0, len(schema))
	for key := range schema {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for _, key := range keys {
		value := schema[key]
		here := path.Join(at, key)
		switch v := value.(type) {
		case nil:
			problems = append(problems, fmt.Sprintf("schema keyword %q is null; a null keyword makes Claude Code drop every tool of the server, so give it a value or remove it", here))
		case map[string]any:
			problems = append(problems, schemaProblems(v, here)...)
		case []any:
			for i, item := range v {
				nested, ok := item.(map[string]any)
				if !ok {
					continue
				}
				if (key == "anyOf" || key == "oneOf") && len(nested) == 0 {
					problems = append(problems, fmt.Sprintf("schema keyword %q holds an empty object at %d; an empty-object union makes a harness drop the server", here, i))
				}
				problems = append(problems, schemaProblems(nested, fmt.Sprintf("%s/%d", here, i))...)
			}
		}
	}
	return problems
}

func (c *Catalog) SharedPositional(cmd *Command, a Arg) (partner, prefix string, ok bool) {
	if a.CLI != "pos" || a.OneOf == "" {
		return "", "", false
	}
	prefix, ok = literalPrefix(c.Types[a.Type].Schema)
	if !ok {
		return "", "", false
	}
	for _, other := range cmd.Args {
		if other.Name != a.Name && other.OneOf == a.OneOf && other.CLI == "pos" {
			return other.Name, prefix, true
		}
	}
	return "", "", false
}

func literalPrefix(schema map[string]any) (string, bool) {
	pattern, _ := schema["pattern"].(string)
	literal, anchored := strings.CutPrefix(pattern, "^")
	if !anchored || literal == "" || strings.ContainsAny(literal, `\.+*?()[]{}|$^`) {
		return "", false
	}
	return literal, true
}

func (c *Catalog) sharedPositionalProblem(cmd *Command, a Arg) string {
	var members []Arg
	positionals := 0
	for _, other := range cmd.Args {
		if other.OneOf == a.OneOf {
			members = append(members, other)
			if other.CLI == "pos" {
				positionals++
			}
		}
	}
	if positionals < 2 {
		return ""
	}
	shared := 0
	for _, member := range members {
		if _, _, ok := c.SharedPositional(cmd, member); ok {
			shared++
		}
	}
	if len(members) != 2 || members[0].CLI != "pos" || members[1].CLI != "pos" || shared != 1 || a.Required {
		return "a positional in a one_of shares the word with one other positional: two optional pos args, and exactly one has a type whose pattern is a literal prefix such as ^s-, which decides whose the word is"
	}
	return ""
}
