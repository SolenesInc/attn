package claudesdk

import (
	"bytes"
	"encoding/json"
	"path"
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
		"filesystem.ask": true, "filesystem.deny": true, "filesystem.denyRead": true, "filesystem.denyWrite": true,
		"network.deniedDomains": true, "network.ask": true, "network.deny": true, "credentials.files": true, "credentials.envVars": true,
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

// sandboxAllowRead drops, when the option closes a path to reads, each settings allowRead entry at or inside such a
// path, an entry whose wildcard's folder holds one, and each relative entry (settings/sandbox-merge-ask).
func sandboxAllowRead(fs, optionFS Record[json.RawMessage]) Record[json.RawMessage] {
	closed := sandboxStrings(sandboxField(optionFS, "denyRead"))
	for _, list := range []string{"deny", "ask"} {
		closed = append(closed, sandboxClosedToReads(sandboxField(optionFS, list))...)
	}
	allow, ok := fs.Get("allowRead")
	if !ok || len(closed) == 0 {
		return fs
	}
	var kept []json.RawMessage
	for _, e := range sandboxEntries(allow) {
		var p string
		if json.Unmarshal(e, &p) == nil && allowReadClosed(p, closed) {
			continue
		}
		kept = append(kept, e)
	}
	return sandboxSet(fs, "allowRead", sandboxList(kept))
}

// sandboxClosedToReads lists the paths of a deny or ask list. An entry is a path or an object whose path is one or a
// list, and one with access write leaves reads alone.
func sandboxClosedToReads(raw json.RawMessage) []string {
	var paths []string
	for _, e := range sandboxEntries(raw) {
		entry := struct {
			Path   json.RawMessage `json:"path"`
			Access string          `json:"access"`
		}{Path: e}
		_ = json.Unmarshal(e, &entry)
		if entry.Access == "write" {
			continue
		}
		var single string
		if json.Unmarshal(entry.Path, &single) == nil {
			paths = append(paths, single)
			continue
		}
		paths = append(paths, sandboxStrings(entry.Path)...)
	}
	return paths
}

func allowReadClosed(entry string, closed []string) bool {
	if !strings.HasPrefix(entry, "/") && !strings.HasPrefix(entry, "~") {
		return true
	}
	folder := path.Clean(entry)
	wildcard := strings.IndexAny(folder, "*?[")
	if wildcard >= 0 {
		folder = folder[:max(strings.LastIndex(folder[:wildcard], "/"), 0)]
	}
	return slices.ContainsFunc(closed, func(c string) bool {
		if tree, ok := strings.CutSuffix(c, "/**"); ok {
			c = tree + "/"
		}
		c = path.Clean(c)
		return pathWithin(folder, c) || wildcard >= 0 && pathWithin(c, folder)
	})
}

func pathWithin(p, dir string) bool {
	return p == dir || strings.HasPrefix(p, strings.TrimSuffix(dir, "/")+"/")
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

// sandboxCombine puts b's entries after a's and keeps the first of equal strings; equal objects all stay
// (settings/sandbox-merge-ask).
func sandboxCombine(a, b json.RawMessage) json.RawMessage {
	seen := map[string]bool{}
	return sandboxList(slices.DeleteFunc(append(sandboxEntries(a), sandboxEntries(b)...), func(e json.RawMessage) bool {
		var text string
		if json.Unmarshal(e, &text) != nil {
			return false
		}
		again := seen[text]
		seen[text] = true
		return again
	}))
}

func sandboxEncode(r Record[json.RawMessage]) json.RawMessage {
	out, _ := json.Marshal(r)
	return out
}
