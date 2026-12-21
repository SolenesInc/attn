package acp

import (
	"archive/tar"
	"compress/gzip"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"

	acpconn "github.com/victorarias/attn/internal/acp"
	chatconn "github.com/victorarias/attn/internal/harness/internal/chat"
)

func spikeJournals(t *testing.T) map[string][]byte {
	t.Helper()
	f, err := os.Open(filepath.Join("testdata", "spike-journals.tar.gz"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	gz, err := gzip.NewReader(f)
	if err != nil {
		t.Fatal(err)
	}
	journals := map[string][]byte{}
	r := tar.NewReader(gz)
	for {
		h, err := r.Next()
		if err == io.EOF {
			return journals
		}
		if err != nil {
			t.Fatal(err)
		}
		if !strings.HasSuffix(h.Name, ".journal") {
			continue
		}
		data, err := io.ReadAll(r)
		if err != nil {
			t.Fatal(err)
		}
		journals[strings.TrimSuffix(filepath.Base(h.Name), ".journal")] = data
	}
}

type decoded struct {
	prompts     []acpconn.PromptResult
	errors      []*acpconn.Error
	initialized []acpconn.InitializeResult
	updates     map[string][]any
	permissions []acpconn.Message
}

func decodeJournal(t *testing.T, name string, data []byte) decoded {
	t.Helper()
	out := decoded{updates: map[string][]any{}}
	calls := map[string]string{}
	var offset int64
	for _, raw := range strings.SplitAfter(string(data), "\n") {
		if raw == "" {
			continue
		}
		offset += int64(len(raw))
		line, err := chatconn.ParseJournalLine([]byte(strings.TrimSuffix(raw, "\n")))
		if err != nil {
			t.Fatalf("%s at %d: %v", name, offset, err)
		}
		if line.Kind != chatconn.JournalFromAgent && line.Kind != chatconn.JournalToAgent {
			continue
		}
		m, err := acpconn.ParseMessage(line.Text)
		if err != nil {
			t.Fatalf("%s at %d: %v", name, offset, err)
		}
		fail := func(err error) {
			if err != nil {
				t.Fatalf("%s at %d: %s: %v", name, offset, m.Method, err)
			}
		}
		if line.Kind == chatconn.JournalToAgent {
			switch {
			case m.IsRequest():
				calls[m.ID.String()] = m.Method
				fail(decodeParamsOf(m))
			case m.IsResponse():
				_, err := acpconn.DecodeResult[acpconn.RequestPermissionResult](m)
				fail(err)
			}
			continue
		}
		switch {
		case m.IsResponse():
			if m.Error != nil {
				out.errors = append(out.errors, m.Error)
				continue
			}
			fail(decodeResultOf(calls[m.ID.String()], m, &out))
		case m.Method == acpconn.MethodSessionUpdate:
			n, err := acpconn.DecodeParams[acpconn.SessionNotification](m)
			fail(err)
			update, err := n.Update.Decode()
			fail(err)
			if update == nil {
				t.Fatalf("%s at %d: update kind %q is unknown", name, offset, n.Update.Kind)
			}
			out.updates[n.Update.Kind] = append(out.updates[n.Update.Kind], update)
		case m.Method == acpconn.MethodRequestPermission:
			_, err := acpconn.DecodeParams[acpconn.RequestPermissionParams](m)
			fail(err)
			out.permissions = append(out.permissions, m)
		}
	}
	return out
}

func decodeParamsOf(m acpconn.Message) error {
	var err error
	switch m.Method {
	case acpconn.MethodInitialize:
		_, err = acpconn.DecodeParams[acpconn.InitializeParams](m)
	case acpconn.MethodSessionNew:
		_, err = acpconn.DecodeParams[acpconn.NewSessionParams](m)
	case acpconn.MethodSessionLoad, acpconn.MethodSessionResume:
		_, err = acpconn.DecodeParams[acpconn.LoadSessionParams](m)
	case acpconn.MethodSessionPrompt:
		_, err = acpconn.DecodeParams[acpconn.PromptParams](m)
	case acpconn.MethodSetConfigOption:
		_, err = acpconn.DecodeParams[acpconn.SetConfigOptionParams](m)
	}
	return err
}

func decodeResultOf(method string, m acpconn.Message, out *decoded) error {
	var err error
	switch method {
	case acpconn.MethodInitialize:
		var r acpconn.InitializeResult
		r, err = acpconn.DecodeResult[acpconn.InitializeResult](m)
		out.initialized = append(out.initialized, r)
	case acpconn.MethodSessionNew:
		_, err = acpconn.DecodeResult[acpconn.NewSessionResult](m)
	case acpconn.MethodSessionLoad, acpconn.MethodSessionResume:
		_, err = acpconn.DecodeResult[acpconn.LoadSessionResult](m)
	case acpconn.MethodSetConfigOption:
		_, err = acpconn.DecodeResult[acpconn.SetConfigOptionResult](m)
	case acpconn.MethodSessionPrompt:
		var r acpconn.PromptResult
		r, err = acpconn.DecodeResult[acpconn.PromptResult](m)
		out.prompts = append(out.prompts, r)
	}
	return err
}

func TestEveryLineTheSpikeRecordedDecodesIntoTheTypesAttnReads(t *testing.T) {
	journals := spikeJournals(t)
	if len(journals) < 30 {
		t.Fatalf("%d journals in testdata, want the spike's 31", len(journals))
	}
	kinds := map[string]bool{}
	for name, data := range journals {
		for kind := range decodeJournal(t, name, data).updates {
			kinds[kind] = true
		}
	}
	for _, kind := range []string{acpconn.UpdateUserMessageChunk, acpconn.UpdateAgentMessageChunk, acpconn.UpdateAgentThoughtChunk,
		acpconn.UpdateToolCall, acpconn.UpdateToolCallUpdate, acpconn.UpdateAvailableCommands, acpconn.UpdateCurrentMode,
		acpconn.UpdateConfigOption, acpconn.UpdateSessionInfo, acpconn.UpdateUsage} {
		if !kinds[kind] {
			t.Errorf("no journal has a %s update", kind)
		}
	}
}

func TestTheTypesReadWhatClaudeSaidInATurn(t *testing.T) {
	got := decodeJournal(t, "claude-kill", spikeJournals(t)["claude-kill"])

	init := got.initialized[0]
	if init.ProtocolVersion != acpconn.ProtocolVersion || !init.AgentCapabilities.LoadSession ||
		!init.AgentCapabilities.MCPCapabilities.HTTP || init.AgentCapabilities.SessionCapabilities.Resume == nil {
		t.Errorf("initialize %+v: want version 1, load, resume and HTTP MCP", init)
	}
	var text strings.Builder
	for _, u := range got.updates[acpconn.UpdateAgentMessageChunk] {
		text.WriteString(u.(*acpconn.ContentChunk).Content.Text)
	}
	if !strings.HasPrefix(text.String(), "I wrote `kill.txt` containing `hi`.") || !strings.HasSuffix(text.String(), "has 250 lines.") {
		t.Errorf("the answer reads %q", text.String())
	}
	usage := got.updates[acpconn.UpdateUsage]
	last := usage[len(usage)-1].(*acpconn.UsageUpdate)
	if last.Cost == nil || last.Cost.Currency != "USD" || last.Cost.Amount <= 0 || last.Size != 1000000 {
		t.Errorf("last usage update %+v: want the turn's cost in USD and the context size", last)
	}
	if len(got.prompts) != 1 || got.prompts[0].StopReason != acpconn.StopEndTurn || got.prompts[0].Usage.OutputTokens != 351 {
		t.Errorf("prompt replies %+v: want one end_turn with 351 output tokens", got.prompts)
	}
	permission, err := acpconn.DecodeParams[acpconn.RequestPermissionParams](got.permissions[0])
	if err != nil || *permission.ToolCall.Kind != acpconn.ToolExecute || len(permission.Options) != 2 || permission.Options[0].Kind != acpconn.AllowOnce || permission.Options[1].Kind != acpconn.RejectOnce {
		t.Errorf("permission request %+v, %v: want an execute call offering allow_once and reject_once", permission, err)
	}
	if n, ok := got.permissions[0].ID.Number(); !ok || n != 0 {
		t.Errorf("Claude's permission request id %s, want the number 0", got.permissions[0].ID)
	}
}

func TestTheTypesReadAgysStringIdsAndAFailedTurn(t *testing.T) {
	journals := spikeJournals(t)
	agy := decodeJournal(t, "agy-perm", journals["agy-perm"])
	if len(agy.permissions) == 0 {
		t.Fatal("agy-perm holds no permission request")
	}
	id := agy.permissions[0].ID
	if _, ok := id.Number(); ok || id.String() != `"1"` {
		t.Errorf("agy's permission id %s, want the string \"1\"", id)
	}
	reply, err := json.Marshal(acpconn.Message{JSONRPC: "2.0", ID: id, Result: json.RawMessage(`{}`)})
	if err != nil || !strings.Contains(string(reply), `"id":"1"`) {
		t.Errorf("a reply to agy carries %s, %v; want the id as agy sent it", reply, err)
	}

	failed := decodeJournal(t, "claude-fail", journals["claude-fail"])
	if len(failed.errors) == 0 || failed.errors[0].Code != -32000 || failed.errors[0].Message != "Authentication required" {
		t.Errorf("claude-fail errors %+v: want -32000 Authentication required", failed.errors)
	}
}

func TestAvailableCommandsUpdateDecodesInputHint(t *testing.T) {
	raw := []byte(`{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact","description":"Summarize context","input":{"hint":"<instructions>"}},{"name":"clear","description":"Start fresh"}]}`)
	var u acpconn.SessionUpdate
	if err := json.Unmarshal(raw, &u); err != nil {
		t.Fatal(err)
	}
	decoded, err := u.Decode()
	if err != nil {
		t.Fatal(err)
	}
	got, ok := decoded.(*acpconn.AvailableCommandsUpdate)
	if !ok || len(got.AvailableCommands) != 2 {
		t.Fatalf("decoded = %#v, want 2 available commands", decoded)
	}
	if got.AvailableCommands[0].Name != "compact" || got.AvailableCommands[0].Input == nil || got.AvailableCommands[0].Input.Hint != "<instructions>" {
		t.Fatalf("first command = %+v, want hint <instructions>", got.AvailableCommands[0])
	}
	if got.AvailableCommands[1].Name != "clear" || got.AvailableCommands[1].Input != nil {
		t.Fatalf("second command = %+v, want no input hint", got.AvailableCommands[1])
	}
}
