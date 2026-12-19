package claudesdk_test

import (
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

// TestTurnViewsReadDeclaredMembers: each field of a turn view reads a member sdk.d.ts declares on a message type it
// views, so a view never reads a key the CLI does not write, and a bump that renames a member fails here.
func TestTurnViewsReadDeclaredMembers(t *testing.T) {
	m, err := corpus.Manifest()
	if err != nil {
		t.Fatal(err)
	}
	for _, v := range []struct {
		view  any
		types []string
	}{
		{claudesdk.SystemInit{}, []string{"SDKSystemMessage"}},
		{claudesdk.Assistant{}, []string{"SDKAssistantMessage"}},
		{claudesdk.User{}, []string{"SDKUserMessage", "SDKUserMessageReplay"}},
		{claudesdk.PartialAssistant{}, []string{"SDKPartialAssistantMessage"}},
		{claudesdk.LocalCommandOutput{}, []string{"SDKLocalCommandOutputMessage"}},
		{claudesdk.Result{}, []string{"SDKResultSuccess", "SDKResultError"}},
	} {
		view := reflect.TypeOf(v.view)
		for f := range view.Fields() {
			key, _, _ := strings.Cut(f.Tag.Get("json"), ",")
			if key == "-" {
				continue
			}
			if !slices.ContainsFunc(v.types, func(ty string) bool { return m.Declares("member:" + ty + "." + key) }) {
				t.Errorf("%s.%s reads %q, which %s does not declare", view.Name(), f.Name, key, strings.Join(v.types, " or "))
			}
		}
	}
}
