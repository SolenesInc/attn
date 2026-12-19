package claudesdk

import (
	"encoding/json"
	"fmt"
	"regexp"
	"slices"
	"strings"
	"unicode/utf8"
)

// settingsState says the initialize request carried settings, which the CLI must confirm it applied.
type settingsState struct {
	SentSettings bool `json:"sent_settings,omitzero"`
}

type (
	SdkPluginConfig = json.RawMessage
	SandboxSettings = json.RawMessage
	SettingsOption  = json.RawMessage
	Settings        = json.RawMessage
	SkillsOption    = json.RawMessage
)

// SettingSource is one settings file layer the CLI reads.
type SettingSource = string

const (
	SettingSourceUser    SettingSource = "user"
	SettingSourceProject SettingSource = "project"
	SettingSourceLocal   SettingSource = "local"
)

// DeliveryArgv and DeliveryInitialize are the values of settingsDelivery and pluginDelivery: on the command line, or in
// the initialize request of a CLI started with --await-initialize.
const (
	DeliveryArgv       = "argv"
	DeliveryInitialize = "initialize"
)

const allSkills = "all"

func argvAgent(o *Options) []string {
	if agent := o.Agent.Or(""); agent != "" {
		return []string{"--agent=" + agent}
	}
	return nil
}

// argvAllowedTools writes allowedTools, then a Skill rule for each enabled skill the caller did not already allow,
// as one flag (settings/allowed-tools-and-skills).
func argvAllowedTools(o *Options) []string {
	tools := slices.Clone(o.AllowedTools.Or(nil))
	add := func(rule string) {
		if !slices.Contains(tools, rule) {
			tools = append(tools, rule)
		}
	}
	if all, names, ok := skillsOf(o); ok {
		if all {
			add("Skill")
		}
		for _, name := range names {
			add("Skill(" + name + ")")
		}
	}
	if len(tools) == 0 {
		return nil
	}
	return []string{"--allowedTools=" + strings.Join(tools, ",")}
}

func argvSettingSources(o *Options) []string {
	sources, ok := o.SettingSources.Get()
	if !ok {
		return nil
	}
	return []string{"--setting-sources=" + strings.Join(sources, ",")}
}

// argvInitializeFields also writes --await-initialize when settings or plugins go by initialize and the row before
// it, which owns that flag, did not.
func argvInitializeFields(o *Options) []string {
	var args []string
	settings := settingsByInitialize(o)
	if (settings || pluginsByInitialize(o)) && len(argvAwaitInitialize(o)) == 0 {
		args = append(args, "--await-initialize")
	}
	if settings {
		args = append(args, "--initialize-fields=settings")
	}
	return args
}

// argvPluginDir writes every plugin in the option's order, each with its own flag, so --plugin-dir= and
// --plugin-dir-no-mcp= interleave (settings/plugins-mixed-mcp-discovery).
func argvPluginDir(o *Options) []string {
	if pluginsByInitialize(o) {
		return nil
	}
	var args []string
	for _, p := range pluginDirEntries(o) {
		if p.SkipMcpDiscovery {
			args = append(args, "--plugin-dir-no-mcp="+p.Path)
		} else {
			args = append(args, "--plugin-dir="+p.Path)
		}
	}
	return args
}

// argvPluginDirNoMcp writes nothing: argvPluginDir writes --plugin-dir-no-mcp= among the plugins in their order.
func argvPluginDirNoMcp(o *Options) []string { return nil }

func argvManagedSettings(o *Options) []string {
	managed, ok := o.ManagedSettings.Get()
	if !ok {
		return nil
	}
	return []string{"--managed-settings", jsonStringify(managed)}
}

func argvSettings(o *Options) []string {
	layer := flagSettings(o)
	var value string
	switch {
	case layer.path != "":
		value = layer.path
	case layer.inline != nil && !settingsByInitialize(o):
		value = layer.text
	default:
		return nil
	}
	if strings.HasPrefix(value, "-") {
		return []string{"--settings=" + value}
	}
	return []string{"--settings", value}
}

func refuseSettings(o *Options) error {
	for _, delivery := range []struct {
		option string
		value  Opt[string]
	}{{"settingsDelivery", o.SettingsDelivery}, {"pluginDelivery", o.PluginDelivery}} {
		if v, ok := delivery.value.Get(); ok && v != DeliveryArgv && v != DeliveryInitialize {
			return &OptionError{Option: delivery.option, Reason: fmt.Sprintf("%q is neither %q nor %q", v, DeliveryArgv, DeliveryInitialize)}
		}
	}
	for _, raw := range o.Plugins.Or(nil) {
		var p pluginDirEntry
		if err := json.Unmarshal(raw, &p); err != nil {
			return &OptionError{Option: "plugins", Reason: err.Error()}
		}
	}
	if err := refuseSkills(o); err != nil {
		return err
	}
	return refuseFlagSettings(o)
}

type pluginDirEntry struct {
	Path             string `json:"path"`
	SkipMcpDiscovery bool   `json:"skipMcpDiscovery"`
}

func pluginDirEntries(o *Options) []pluginDirEntry {
	var out []pluginDirEntry
	for _, raw := range o.Plugins.Or(nil) {
		var p pluginDirEntry
		_ = json.Unmarshal(raw, &p)
		out = append(out, p)
	}
	return out
}

func pluginsByInitialize(o *Options) bool {
	return o.PluginDelivery.Or(DeliveryArgv) == DeliveryInitialize && len(o.Plugins.Or(nil)) > 0
}

// skillsOf reads the skills option: all for 'all', names for a list, ok false when it is absent or neither.
func skillsOf(o *Options) (all bool, names []string, ok bool) {
	raw, set := o.Skills.Get()
	if !set {
		return false, nil, false
	}
	var word string
	if json.Unmarshal(raw, &word) == nil {
		return word == allSkills, nil, word == allSkills
	}
	if err := json.Unmarshal(raw, &names); err != nil {
		return false, nil, false
	}
	return false, names, true
}

// SkillNameError refuses a skill name that a Skill(name) rule cannot carry; the SDK throws it as a TelemetrySafeError.
type SkillNameError struct{ OptionError }

func (e *SkillNameError) Unwrap() error { return &e.OptionError }

func (e *SkillNameError) Kind() ErrorKind { return ErrorKind{Name: "TelemetrySafeError"} }

// skillNameDelimiters are the characters the CLI's --allowedTools tokenizer splits on and no skill folder name holds,
// as _validate_skill_name in the MIT Python SDK (a1ee244, transport/subprocess_cli.py) has them; see NOTICE.
var skillNameDelimiters = regexp.MustCompile(`[(),\x00-\x1f\x7f-\x9f\x{feff}]`)

func refuseSkills(o *Options) error {
	if _, set := o.Skills.Get(); !set {
		return nil
	}
	_, names, ok := skillsOf(o)
	if !ok {
		return &OptionError{Option: "skills", Reason: "skills is a list of skill names or 'all'"}
	}
	for _, name := range names {
		if fault := skillNameFault(name); fault != "" {
			return &SkillNameError{OptionError{Option: "skills", Reason: fmt.Sprintf("skill name %q %s", name, fault)}}
		}
	}
	return nil
}

func skillNameFault(name string) string {
	switch {
	case strings.TrimSpace(name) == "":
		return "is empty"
	case !utf8.ValidString(name):
		return "is not valid UTF-8"
	case name != strings.TrimSpace(name):
		return "starts or ends with whitespace, which the Skill tool trims"
	case skillNameDelimiters.MatchString(name):
		return "holds a parenthesis, a comma, a control character or a byte-order mark"
	case name == "*":
		return "is a wildcard; use 'all' to enable every skill"
	case strings.HasSuffix(name, ":*"), strings.HasSuffix(name, " *"):
		return "ends in a wildcard; list each skill by its exact name"
	case strings.HasPrefix(name, "/"):
		return "is a slash command; give the skill's name"
	case strings.Contains(name, `\\`):
		return "holds consecutive backslashes, which the rule parser collapses"
	case strings.HasSuffix(name, "\\"):
		return "ends with an unpaired backslash"
	}
	return ""
}
