package claudesdk

import (
	"bytes"
	"encoding/json"
	"slices"
	"strings"
)

type AgentDefinition = json.RawMessage

func initAgents(o *Options) (any, bool) {
	agents, ok := o.Agents.Get()
	return agents, ok
}

func initPlugins(o *Options) (any, bool) {
	if !pluginsByInitialize(o) {
		return nil, false
	}
	return o.Plugins.Or(nil), true
}

func initSettings(o *Options) (any, bool) {
	if !settingsByInitialize(o) {
		return nil, false
	}
	return flagSettings(o).inline, true
}

func initSkills(o *Options) (any, bool) {
	if all, names, ok := skillsOf(o); ok && !all {
		return names, true
	}
	return nil, false
}

type settingsLayer struct {
	path   string
	inline Record[json.RawMessage]
	text   string
}

type SettingsNotAppliedError struct{}

func (*SettingsNotAppliedError) Error() string {
	return "claudesdk: Claude Code did not confirm it applied the settings sent in initialize"
}

func (*SettingsNotAppliedError) Kind() ErrorKind { return ErrorKind{Name: "Error"} }

func settingsApplied(answer json.RawMessage) bool {
	var a struct {
		Applied bool `json:"settings_applied"`
	}
	return json.Unmarshal(answer, &a) == nil && a.Applied
}

func settingsByInitialize(o *Options) bool {
	return o.SettingsDelivery.Or(DeliveryArgv) == DeliveryInitialize && flagSettings(o).inline != nil
}

func flagSettings(o *Options) settingsLayer {
	layer, _ := readFlagSettings(o)
	return layer
}

func refuseFlagSettings(o *Options) error {
	_, err := readFlagSettings(o)
	return err
}

func readFlagSettings(o *Options) (settingsLayer, error) {
	raw, hasSettings := o.Settings.Get()
	sandbox, hasSandbox := o.Sandbox.Get()
	if text, ok := extraArgsSettings(o); ok {
		raw, _ = json.Marshal(text)
		hasSettings = true
	}
	var layer settingsLayer
	if hasSettings {
		var text string
		if json.Unmarshal(raw, &text) == nil && !inlineJSON(text) {
			if hasSandbox {
				return settingsLayer{}, &OptionError{Option: "sandbox", Reason: "a settings file path cannot be combined with the sandbox option"}
			}
			return settingsLayer{path: text}, nil
		}
		object := raw
		if text != "" {
			object = json.RawMessage(text)
		}
		if err := json.Unmarshal(object, &layer.inline); err != nil {
			if text == "" {
				return settingsLayer{}, &OptionError{Option: "settings", Reason: "settings do not parse as a JSON object: " + err.Error()}
			}
			if hasSandbox {
				return settingsLayer{}, &OptionError{Option: "sandbox", Reason: "a settings file path cannot be combined with the sandbox option"}
			}
			return settingsLayer{path: text}, nil
		}
		layer.text = jsonStringify(object)
		if text != "" && !hasSandbox {
			layer.text = text
		}
	}
	if hasSandbox {
		var option Record[json.RawMessage]
		if err := json.Unmarshal(sandbox, &option); err != nil {
			return settingsLayer{}, &OptionError{Option: "sandbox", Reason: "sandbox is not a JSON object: " + err.Error()}
		}
		if layer.inline == nil {
			layer.inline = Record[json.RawMessage]{}
		}
		base, _ := layer.inline.Get("sandbox")
		merged := mergeSandbox(sandboxObject(base), withFailIfUnavailable(option, sandboxObject(base)), "")
		layer.inline = sandboxSet(layer.inline, "sandbox", sandboxEncode(sandboxExceptions(merged, option)))
		layer.text = jsonStringify(sandboxEncode(layer.inline))
	}
	return layer, nil
}

// extraArgsSettings is an extraArgs settings object that the sandbox option merges into, so that the CLI gets one
// --settings (settings/sandbox-merge-drops).
func extraArgsSettings(o *Options) (string, bool) {
	if _, ok := o.Settings.Get(); ok {
		return "", false
	}
	if _, ok := o.Sandbox.Get(); !ok {
		return "", false
	}
	arg, _ := o.ExtraArgs.Or(nil).Get("settings")
	text, ok := arg.Get()
	if !ok || !inlineJSON(text) || sandboxObject(json.RawMessage(text)) == nil {
		return "", false
	}
	return text, true
}

func inlineJSON(s string) bool {
	s = strings.TrimSpace(s)
	return strings.HasPrefix(s, "{") && strings.HasSuffix(s, "}")
}

func withFailIfUnavailable(option, base Record[json.RawMessage]) Record[json.RawMessage] {
	enabled, _ := option.Get("enabled")
	_, inOption := option.Get("failIfUnavailable")
	_, inBase := base.Get("failIfUnavailable")
	if !bytes.Equal(enabled, []byte("true")) || inOption || inBase {
		return option
	}
	return append(option, Field[json.RawMessage]{Key: "failIfUnavailable", Value: json.RawMessage("true")})
}

var (
	sandboxCombinedLists = map[string]bool{
		"filesystem.deny": true, "filesystem.denyRead": true, "filesystem.denyWrite": true, "network.deniedDomains": true,
		"network.ask": true, "network.deny": true, "credentials.files": true, "credentials.envVars": true,
	}
	sandboxReplacedWhole = map[string]bool{"ripgrep": true, "network.tlsTerminate": true}
)

func mergeSandbox(base, option Record[json.RawMessage], path string) Record[json.RawMessage] {
	merged := append(Record[json.RawMessage]{}, base...)
	for _, f := range option {
		at := f.Key
		if path != "" {
			at = path + "." + f.Key
		}
		value := f.Value
		if old, ok := merged.Get(f.Key); ok {
			switch {
			case sandboxCombinedLists[at] && sandboxIsList(old) && sandboxIsList(value):
				value = sandboxCombine(old, value)
			case !sandboxReplacedWhole[at] && sandboxObject(old) != nil && sandboxObject(value) != nil:
				value = sandboxEncode(mergeSandbox(sandboxObject(old), sandboxObject(value), at))
			}
		}
		merged = sandboxSet(merged, f.Key, value)
	}
	return merged
}

// sandboxExceptions drops the settings values that would undo a restriction the option sets
// (settings/sandbox-merge-exceptions, settings/sandbox-merge-drops). A value the option sets itself stays.
func sandboxExceptions(merged, option Record[json.RawMessage]) Record[json.RawMessage] {
	optionFS := sandboxObject(sandboxField(option, "filesystem"))
	optionNet := sandboxObject(sandboxField(option, "network"))
	credentials := sandboxObject(sandboxField(option, "credentials"))
	_, setsFS := option.Get("filesystem")
	confines := setsFS || len(sandboxEntries(sandboxField(credentials, "files"))) > 0 ||
		bytes.Equal(sandboxField(credentials, "preset"), []byte(`"standard"`))
	if confines {
		merged = sandboxDrop(merged, option, "limits")
	}
	merged = sandboxEdit(merged, "filesystem", func(fs Record[json.RawMessage]) Record[json.RawMessage] {
		if confines {
			fs = sandboxDrop(fs, optionFS, "disabled")
		}
		if sandboxSetsAny(optionFS, "allow", "allowWrite") {
			fs = sandboxDrop(fs, optionFS, "allow", "allowWrite")
		}
		if _, own := optionFS.Get("allowRead"); !own {
			fs = sandboxAllowRead(fs, optionFS)
		}
		return fs
	})
	return sandboxEdit(merged, "network", func(network Record[json.RawMessage]) Record[json.RawMessage] {
		if sandboxSetsAny(optionNet, "allow", "allowedDomains") {
			network = sandboxDrop(network, optionNet, "allow", "allowedDomains")
		}
		if sandboxSetsAny(optionNet, "allow", "allowedDomains", "deniedDomains") || bytes.Equal(sandboxField(optionNet, "strictAllowlist"), []byte("true")) {
			network = sandboxDrop(network, optionNet, "httpProxyPort", "socksProxyPort", "trustGitOverSsh")
		}
		return network
	})
}

// sandboxAllowRead drops each settings allowRead entry at or inside a path the option denies, an entry whose
// wildcard's folder holds such a path, and, beside a denyRead, each relative entry.
func sandboxAllowRead(fs, optionFS Record[json.RawMessage]) Record[json.RawMessage] {
	denyRead := sandboxStrings(sandboxField(optionFS, "denyRead"))
	denied := append(slices.Clone(denyRead), sandboxStrings(sandboxField(optionFS, "deny"))...)
	allow, ok := fs.Get("allowRead")
	if !ok || len(denied) == 0 {
		return fs
	}
	var kept []json.RawMessage
	for _, e := range sandboxEntries(allow) {
		var p string
		if json.Unmarshal(e, &p) == nil && allowReadDenied(p, denied, len(denyRead) > 0) {
			continue
		}
		kept = append(kept, e)
	}
	return sandboxSet(fs, "allowRead", sandboxList(kept))
}

func allowReadDenied(entry string, denied []string, deniesRead bool) bool {
	if !strings.HasPrefix(entry, "/") && !strings.HasPrefix(entry, "~") {
		return deniesRead
	}
	folder, wildcard := entry, false
	if i := strings.Index(entry, "*"); i >= 0 {
		folder, wildcard = entry[:max(strings.LastIndex(entry[:i], "/"), 0)], true
	}
	return slices.ContainsFunc(denied, func(d string) bool {
		return pathWithin(folder, d) || wildcard && pathWithin(d, folder)
	})
}

func pathWithin(p, dir string) bool {
	dir = strings.TrimSuffix(dir, "/")
	return p == dir || strings.HasPrefix(p, dir+"/")
}

func sandboxEdit(r Record[json.RawMessage], key string, edit func(Record[json.RawMessage]) Record[json.RawMessage]) Record[json.RawMessage] {
	raw, ok := r.Get(key)
	sub := sandboxObject(raw)
	if !ok || sub == nil {
		return r
	}
	return sandboxSet(r, key, sandboxEncode(edit(sub)))
}

func sandboxSetsAny(option Record[json.RawMessage], keys ...string) bool {
	return slices.ContainsFunc(keys, func(k string) bool {
		_, ok := option.Get(k)
		return ok
	})
}

func sandboxDrop(r, option Record[json.RawMessage], keys ...string) Record[json.RawMessage] {
	return slices.DeleteFunc(r, func(f Field[json.RawMessage]) bool {
		_, own := option.Get(f.Key)
		return !own && slices.Contains(keys, f.Key)
	})
}

func sandboxEntries(raw json.RawMessage) []json.RawMessage {
	var entries []json.RawMessage
	_ = json.Unmarshal(raw, &entries)
	return entries
}

func sandboxField(r Record[json.RawMessage], key string) json.RawMessage {
	v, _ := r.Get(key)
	return v
}

func sandboxStrings(raw json.RawMessage) []string {
	var s []string
	_ = json.Unmarshal(raw, &s)
	return s
}

func sandboxList(entries []json.RawMessage) json.RawMessage {
	if entries == nil {
		entries = []json.RawMessage{}
	}
	out, _ := json.Marshal(entries)
	return out
}

func sandboxSet(r Record[json.RawMessage], key string, value json.RawMessage) Record[json.RawMessage] {
	for i, f := range r {
		if f.Key == key {
			r[i].Value = value
			return r
		}
	}
	return append(r, Field[json.RawMessage]{Key: key, Value: value})
}

func sandboxObject(raw json.RawMessage) Record[json.RawMessage] {
	var r Record[json.RawMessage]
	if json.Unmarshal(raw, &r) != nil {
		return nil
	}
	return r
}

func sandboxIsList(raw json.RawMessage) bool {
	trimmed := bytes.TrimSpace(raw)
	return len(trimmed) > 0 && trimmed[0] == '['
}

func sandboxCombine(a, b json.RawMessage) json.RawMessage {
	var x, y []json.RawMessage
	_ = json.Unmarshal(a, &x)
	_ = json.Unmarshal(b, &y)
	out, _ := json.Marshal(append(x, y...))
	return out
}

func sandboxEncode(r Record[json.RawMessage]) json.RawMessage {
	out, _ := json.Marshal(r)
	return out
}
