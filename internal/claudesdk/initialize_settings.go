package claudesdk

import (
	"bytes"
	"encoding/json"
	"slices"
	"strconv"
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

// settingsLayer is the flag settings layer the SDK hands the CLI: a file path, or an inline object (settings given as
// an object or a JSON string, merged with the sandbox option) with text, its JSON as JSON.stringify writes it.
type settingsLayer struct {
	path   string
	inline Record[json.RawMessage]
	text   string
}

// SettingsNotAppliedError refuses a session whose CLI answered initialize without settings_applied: true for the
// settings it carried; the SDK throws a plain Error (settings/initialize-settings-unconfirmed,
// settings/initialize-settings-refused).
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
		layer.text = settingsJSON(object)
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
		layer.text = settingsJSON(sandboxEncode(layer.inline))
	}
	return layer, nil
}

// inlineJSON says a settings string is JSON text rather than a file path, as the MIT Python SDK (a1ee244,
// _build_settings_value) reads it: trimmed, it starts with { and ends with }.
func inlineJSON(s string) bool {
	s = strings.TrimSpace(s)
	return strings.HasPrefix(s, "{") && strings.HasSuffix(s, "}")
}

// withFailIfUnavailable turns failIfUnavailable on for a sandbox option that sets enabled: true, unless the option or
// the settings' own sandbox block sets it.
func withFailIfUnavailable(option, base Record[json.RawMessage]) Record[json.RawMessage] {
	enabled, _ := option.Get("enabled")
	_, inOption := option.Get("failIfUnavailable")
	_, inBase := base.Get("failIfUnavailable")
	if !bytes.Equal(enabled, []byte("true")) || inOption || inBase {
		return option
	}
	return append(option, Field[json.RawMessage]{Key: "failIfUnavailable", Value: json.RawMessage("true")})
}

// sandboxCombinedLists are the restriction lists that take the entries of both the settings and the option, and
// sandboxReplacedWhole the objects the option replaces instead of merging, by their dotted path (sdk.d.ts,
// Options.sandbox).
var (
	sandboxCombinedLists = map[string]bool{
		"filesystem.denyRead": true, "filesystem.denyWrite": true, "network.deniedDomains": true,
		"network.ask": true, "network.deny": true, "credentials.files": true, "credentials.envVars": true,
	}
	sandboxReplacedWhole = map[string]bool{"ripgrep": true, "network.tlsTerminate": true}
)

// mergeSandbox merges the sandbox option over the settings' sandbox block: a value the option sets replaces the one
// at its path, nested objects merge key by key, and a key keeps its place.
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

// sandboxExceptions applies what the merge does beyond replacing and combining (settings/sandbox-merge-exceptions):
// without an allowRead of the option's own, a settings allowRead entry at or inside a path of the option's denyRead
// is dropped, and a settings filesystem.disabled is dropped when the option lists credentials.files.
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

// settingsJSON writes JSON the way JSON.stringify writes the value JSON.parse reads from it: no whitespace, object keys in
// their order, and only quotes, backslashes and control characters escaped in strings.
func settingsJSON(raw json.RawMessage) string {
	var b strings.Builder
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	writeSettingsJSON(&b, dec)
	return b.String()
}

func writeSettingsJSON(b *strings.Builder, dec *json.Decoder) {
	tok, err := dec.Token()
	if err != nil {
		return
	}
	switch t := tok.(type) {
	case json.Delim:
		closing := map[json.Delim]byte{'{': '}', '[': ']'}[t]
		b.WriteByte(byte(t))
		for first := true; dec.More(); first = false {
			if !first {
				b.WriteByte(',')
			}
			if t == '{' {
				key, _ := dec.Token()
				writeSettingsJSONString(b, key.(string))
				b.WriteByte(':')
			}
			writeSettingsJSON(b, dec)
		}
		_, _ = dec.Token()
		b.WriteByte(closing)
	case string:
		writeSettingsJSONString(b, t)
	case json.Number:
		b.WriteString(t.String())
	case bool:
		b.WriteString(strconv.FormatBool(t))
	case nil:
		b.WriteString("null")
	}
}

func writeSettingsJSONString(b *strings.Builder, s string) {
	b.WriteByte('"')
	for _, r := range s {
		switch {
		case r == '"':
			b.WriteString(`\"`)
		case r == '\\':
			b.WriteString(`\\`)
		case r == '\b':
			b.WriteString(`\b`)
		case r == '\f':
			b.WriteString(`\f`)
		case r == '\n':
			b.WriteString(`\n`)
		case r == '\r':
			b.WriteString(`\r`)
		case r == '\t':
			b.WriteString(`\t`)
		case r < 0x20:
			b.WriteString(`\u00`)
			b.WriteString(strconv.FormatInt(int64(r)>>4, 16))
			b.WriteString(strconv.FormatInt(int64(r)&0xf, 16))
		default:
			b.WriteRune(r)
		}
	}
	b.WriteByte('"')
}
