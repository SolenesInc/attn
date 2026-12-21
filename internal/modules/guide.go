package modules

import (
	_ "embed"
	"fmt"
	"reflect"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/viewlang/catalog"
)

//go:embed guide.md
var guide string

//go:embed luau.md
var luauGuide string

//go:embed programs.md
var programsGuide string

//go:embed surface.md
var surfaceGuide string

//go:embed attn.d.luau
var storeTypes string

// Guide is the default module guide overview, workflow, and module.toml reference.
func Guide() string { return guide }

// LuauGuide teaches writing Luau module screens, with the shared @rune/ui reference spliced in.
func LuauGuide() string {
	ui := strings.Replace(catalog.ScriptSection("@rune/ui"), "#### @rune/ui", "## Draw with @rune/ui", 1)
	draws, rest, _ := strings.Cut(luauGuide, "## attn's elements in a screen")
	return draws + strings.TrimRight(ui, "\n") + "\n\n## attn's elements in a screen" + rest
}

// ProgramsGuide teaches writing module programs, their stdio JSON protocol, and module data.
func ProgramsGuide() string { return programsGuide }

// SurfaceGuide teaches writing program-driven module surface screens and their frame/action protocol.
func SurfaceGuide() string { return surfaceGuide }

// Types is the Luau types of the data a module screen reads: attn.d.luau, then Session and the
// types it uses as the protocol defines them.
func Types() string {
	var out strings.Builder
	out.WriteString(storeTypes)
	out.WriteString("\n-- sessions items (store.of(\"attn\")), as attn's protocol sends them.\n\n")
	queue := []reflect.Type{reflect.TypeFor[protocol.Session]()}
	written := map[reflect.Type]bool{}
	for len(queue) > 0 {
		t := queue[0]
		queue = queue[1:]
		if written[t] {
			continue
		}
		written[t] = true
		fmt.Fprintf(&out, "export type %s = {\n", t.Name())
		for field := range fields(t) {
			name, options, _ := strings.Cut(field.Tag.Get("json"), ",")
			if name == "" || name == "-" {
				continue
			}
			luau, uses := luauOf(field.Type)
			queue = append(queue, uses...)
			if field.Type.Kind() == reflect.Pointer || strings.Contains(options, "omitempty") {
				luau += "?"
			}
			fmt.Fprintf(&out, "\t%s: %s,\n", luauField(name), luau)
		}
		out.WriteString("}\n\n")
	}
	return out.String()
}

func fields(t reflect.Type) func(func(reflect.StructField) bool) {
	return func(yield func(reflect.StructField) bool) {
		for i := range t.NumField() {
			if !yield(t.Field(i)) {
				return
			}
		}
	}
}

var luauEnums = map[reflect.Type][]protocol.SessionState{
	reflect.TypeFor[protocol.SessionState](): {
		protocol.SessionStateLaunching, protocol.SessionStateWorking, protocol.SessionStateWaitingInput,
		protocol.SessionStatePendingApproval, protocol.SessionStateIdle, protocol.SessionStateScheduled,
		protocol.SessionStateRecoverable, protocol.SessionStateUnknown,
	},
}

func luauOf(t reflect.Type) (string, []reflect.Type) {
	switch t.Kind() {
	case reflect.Pointer:
		return luauOf(t.Elem())
	case reflect.String:
		if values, ok := luauEnums[t]; ok {
			quoted := make([]string, len(values))
			for i, value := range values {
				quoted[i] = fmt.Sprintf("%q", value)
			}
			return "(" + strings.Join(quoted, " | ") + ")", nil
		}
		return "string", nil
	case reflect.Bool:
		return "boolean", nil
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64,
		reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64,
		reflect.Float32, reflect.Float64:
		return "number", nil
	case reflect.Slice, reflect.Array:
		item, uses := luauOf(t.Elem())
		return "{ " + item + " }", uses
	case reflect.Map:
		value, uses := luauOf(t.Elem())
		return "{ [string]: " + value + " }", uses
	case reflect.Struct:
		return t.Name(), []reflect.Type{t}
	default:
		return "any", nil
	}
}

var luauReserved = []string{"and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while"}

func luauField(name string) string {
	if slices.Contains(luauReserved, name) {
		return fmt.Sprintf("[%q]", name)
	}
	return name
}
