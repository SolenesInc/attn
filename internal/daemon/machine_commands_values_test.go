package daemon_test

import (
	"reflect"
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/rustvalues"
)

// bareAndWhole gives a message with nothing in it, as far as Go sends one so, and one with every field.
func bareAndWhole(of reflect.Type) [2]any {
	if of.Kind() == reflect.Pointer {
		of = of.Elem()
	}
	bare, whole := reflect.New(of).Elem(), reflect.New(of).Elem()
	switch of.Kind() {
	case reflect.Slice:
		bare.Set(reflect.MakeSlice(of, 0, 0))
	case reflect.Struct:
		for i := range of.NumField() {
			if bytes := of.Field(i).Type; bytes == reflect.TypeFor[[]byte]() {
				bare.Field(i).Set(reflect.MakeSlice(bytes, 0, 0))
			}
		}
	}
	rustvalues.Fill(whole, true, "any")
	return [2]any{bare.Interface(), whole.Interface()}
}

func TestTheMachineCommandsOfTheRustDaemon(t *testing.T) {
	type printed struct{ Call, Answer [2]any }
	commands := map[string]printed{}
	for command, types := range daemon.MachineCommands(t) {
		commands[command] = printed{Call: bareAndWhole(types[0]), Answer: bareAndWhole(types[1])}
	}
	rustvalues.Matches(t, "../../rust/attnd/testdata/machine_commands.json", commands)

	messages := map[string][2]any{}
	for carrier, message := range daemon.MachineMessages() {
		messages[carrier] = bareAndWhole(message)
	}
	rustvalues.Matches(t, "../../rust/attnd/testdata/machine_messages.json", messages)
}
