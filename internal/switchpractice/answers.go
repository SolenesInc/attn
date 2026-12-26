package switchpractice

import (
	"fmt"
	"math"
	"reflect"
	"regexp"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

// fieldNames are the names that attn itself gives to fields. Any other name in an answer can be content.
var fieldNames = func() map[string]bool {
	out, seen := map[string]bool{"sessions": true, "profiles": true}, map[reflect.Type]bool{}
	var walk func(reflect.Type)
	walk = func(t reflect.Type) {
		switch t.Kind() {
		case reflect.Pointer, reflect.Slice, reflect.Map:
			walk(t.Elem())
		case reflect.Struct:
			if seen[t] {
				return
			}
			seen[t] = true
			for i := range t.NumField() {
				name, _, _ := strings.Cut(t.Field(i).Tag.Get("json"), ",")
				out[name] = true
				walk(t.Field(i).Type)
			}
		}
	}
	walk(reflect.TypeFor[protocol.Session]())
	walk(reflect.TypeFor[protocol.Profile]())
	walk(reflect.TypeFor[protocol.InitialStateMessage]())
	for _, registered := range setting.All() {
		out[registered.Key] = true
	}
	return out
}()

// ofTheBuild differ between two builds of one version, such as the Go program, which is built with the practice in it.
var ofTheBuild = []string{
	"home_build", "source_fingerprint", "update_current_commit", "update_current_version", "update_install_kind",
}

var digits = regexp.MustCompile(`\d+`)

// differences names the fields in which two answers differ and how, without a value.
func differences(was, is any) map[string]int {
	out := map[string]int{}
	compare(out, "", was, is)
	return out
}

func compare(out map[string]int, at string, was, is any) {
	if reflect.DeepEqual(was, is) || strings.HasSuffix(at, ".warnings[]") && ofGH(was) && ofGH(is) {
		return
	}
	switch was := was.(type) {
	case float64:
		// Go on arm64 multiplies and adds in one step and Rust rounds in between, which moves the last digit of a cost.
		if is, same := is.(float64); same && math.Abs(was-is) <= 1e-12*math.Abs(was) {
			return
		}
	case map[string]any:
		is, same := is.(map[string]any)
		if !same {
			break
		}
		names := map[string]bool{}
		for name := range was {
			names[name] = true
		}
		for name := range is {
			names[name] = true
		}
		for _, name := range ofTheBuild {
			delete(names, name)
		}
		for name := range names {
			shown := name
			if !fieldNames[name] {
				shown = "*"
			}
			before, had := was[name]
			now, has := is[name]
			switch {
			case !had && isEmpty(now), !has && isEmpty(before):
				// Rust sends an empty list where Go leaves the field out, and a client reads both as none.
			case !had:
				out[at+"."+shown+": only the switch has it, "+kind(now)]++
			case !has:
				out[at+"."+shown+": the switch lacks it, "+kind(before)]++
			default:
				compare(out, at+"."+shown, before, now)
			}
		}
		return
	case []any:
		is, same := is.([]any)
		if !same {
			break
		}
		if len(was) != len(is) {
			out[fmt.Sprintf("%s[]: %d entries, %d after the switch", at, len(was), len(is))]++
			return
		}
		if slices.Equal(sorted(was), sorted(is)) {
			out[at+"[]: another order"]++
			return
		}
		for n := range was {
			compare(out, at+"[]", was[n], is[n])
		}
		return
	}
	out[at+": "+change(at, was, is)]++
}

// change says how two values differ. The code of a warning is a constant of attn, so it is no content.
func change(at string, was, is any) string {
	before, isText := was.(string)
	after, isStillText := is.(string)
	switch {
	case !isText || !isStillText:
	case strings.HasSuffix(at, ".warnings[].code"):
		return before + " -> " + after
	case digits.ReplaceAllString(before, "0") == digits.ReplaceAllString(after, "0"):
		return "text with other numbers"
	}
	return kind(was) + " -> " + kind(is)
}

// ofGH holds for a warning about the gh program. The Mac's sandbox lets no program ask whether it may run gh, and then Go takes
// gh as too old and Rust as missing.
func ofGH(warning any) bool {
	fields, _ := warning.(map[string]any)
	code, _ := fields["code"].(string)
	return strings.HasPrefix(code, "gh_")
}

func isEmpty(value any) bool {
	list, is := value.([]any)
	return is && len(list) == 0
}

func sorted(values []any) []string {
	var out []string
	for _, value := range values {
		out = append(out, fmt.Sprint(value))
	}
	slices.Sort(out)
	return out
}

func kind(value any) string {
	switch value := value.(type) {
	case nil:
		return "null"
	case string:
		if value == "" {
			return "empty text"
		}
		return "text"
	case []any:
		return fmt.Sprintf("list of %d", len(value))
	}
	return fmt.Sprintf("%T", value)
}
