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
		"filesystem.denyRead": true, "filesystem.denyWrite": true, "network.deniedDomains": true,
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

func sandboxExceptions(merged, option Record[json.RawMessage]) Record[json.RawMessage] {
	raw, ok := merged.Get("filesystem")
	filesystem := sandboxObject(raw)
	if !ok || filesystem == nil {
		return merged
	}
	optionFS := sandboxObject(sandboxField(option, "filesystem"))
	if _, own := optionFS.Get("allowRead"); !own {
		denied := sandboxStrings(sandboxField(optionFS, "denyRead"))
		if allow, ok := filesystem.Get("allowRead"); ok && len(denied) > 0 {
			var kept []json.RawMessage
			var entries []json.RawMessage
			_ = json.Unmarshal(allow, &entries)
			for _, e := range entries {
				var p string
				if json.Unmarshal(e, &p) == nil && slices.ContainsFunc(denied, func(d string) bool { return p == d || strings.HasPrefix(p, strings.TrimSuffix(d, "/")+"/") }) {
					continue
				}
				kept = append(kept, e)
			}
			filesystem = sandboxSet(filesystem, "allowRead", sandboxList(kept))
		}
	}
	if files := sandboxField(sandboxObject(sandboxField(option, "credentials")), "files"); sandboxIsList(files) {
		filesystem = slices.DeleteFunc(filesystem, func(f Field[json.RawMessage]) bool { return f.Key == "disabled" })
	}
	return sandboxSet(merged, "filesystem", sandboxEncode(filesystem))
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
