package acp_test

import (
	"archive/tar"
	"compress/gzip"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/acp"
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
	prompts     []acp.PromptResult
	errors      []*acp.Error
	initialized []acp.InitializeResult
	updates     map[string][]any
	permissions []acp.Message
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
		line, err := acp.ParseJournalLine([]byte(strings.TrimSuffix(raw, "\n")))
		if err != nil {
			t.Fatalf("%s at %d: %v", name, offset, err)
		}
		if line.Kind != acp.JournalFromAgent && line.Kind != acp.JournalToAgent {
			continue
		}
		m, err := acp.ParseMessage(line.Text)
		if err != nil {
			t.Fatalf("%s at %d: %v", name, offset, err)
		}
		fail := func(err error) {
			if err != nil {
				t.Fatalf("%s at %d: %s: %v", name, offset, m.Method, err)
			}
		}
		if line.Kind == acp.JournalToAgent {
			switch {
			case m.IsRequest():
				calls[m.ID.String()] = m.Method
				fail(decodeParamsOf(m))
			case m.IsResponse():
				_, err := acp.DecodeResult[acp.RequestPermissionResult](m)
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
		case m.Method == acp.MethodSessionUpdate:
			n, err := acp.DecodeParams[acp.SessionNotification](m)
			fail(err)
			update, err := n.Update.Decode()
			fail(err)
			if update == nil {
				t.Fatalf("%s at %d: update kind %q is unknown", name, offset, n.Update.Kind)
			}
			out.updates[n.Update.Kind] = append(out.updates[n.Update.Kind], update)
		case m.Method == acp.MethodRequestPermission:
			_, err := acp.DecodeParams[acp.RequestPermissionParams](m)
			fail(err)
			out.permissions = append(out.permissions, m)
		}
	}
	return out
}

func decodeParamsOf(m acp.Message) error {
	var err error
	switch m.Method {
	case acp.MethodInitialize:
		_, err = acp.DecodeParams[acp.InitializeParams](m)
	case acp.MethodSessionNew:
		_, err = acp.DecodeParams[acp.NewSessionParams](m)
	case acp.MethodSessionLoad, acp.MethodSessionResume:
		_, err = acp.DecodeParams[acp.LoadSessionParams](m)
	case acp.MethodSessionPrompt:
		_, err = acp.DecodeParams[acp.PromptParams](m)
	case acp.MethodSetConfigOption:
		_, err = acp.DecodeParams[acp.SetConfigOptionParams](m)
	}
	return err
}

func decodeResultOf(method string, m acp.Message, out *decoded) error {
	var err error
	switch method {
	case acp.MethodInitialize:
		var r acp.InitializeResult
		r, err = acp.DecodeResult[acp.InitializeResult](m)
		out.initialized = append(out.initialized, r)
	case acp.MethodSessionNew:
		_, err = acp.DecodeResult[acp.NewSessionResult](m)
	case acp.MethodSessionLoad, acp.MethodSessionResume:
		_, err = acp.DecodeResult[acp.LoadSessionResult](m)
	case acp.MethodSetConfigOption:
		_, err = acp.DecodeResult[acp.SetConfigOptionResult](m)
	case acp.MethodSessionPrompt:
		var r acp.PromptResult
		r, err = acp.DecodeResult[acp.PromptResult](m)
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
	for _, kind := range []string{acp.UpdateUserMessageChunk, acp.UpdateAgentMessageChunk, acp.UpdateAgentThoughtChunk,
		acp.UpdateToolCall, acp.UpdateToolCallUpdate, acp.UpdateAvailableCommands, acp.UpdateCurrentMode,
		acp.UpdateConfigOption, acp.UpdateSessionInfo, acp.UpdateUsage} {
		if !kinds[kind] {
			t.Errorf("no journal has a %s update", kind)
		}
	}
}

func TestTheTypesReadWhatClaudeSaidInATurn(t *testing.T) {
	got := decodeJournal(t, "claude-kill", spikeJournals(t)["claude-kill"])

	init := got.initialized[0]
	if init.ProtocolVersion != acp.ProtocolVersion || !init.AgentCapabilities.LoadSession ||
		!init.AgentCapabilities.MCPCapabilities.HTTP || init.AgentCapabilities.SessionCapabilities.Resume == nil {
		t.Errorf("initialize %+v: want version 1, load, resume and HTTP MCP", init)
	}
	var text strings.Builder
	for _, u := range got.updates[acp.UpdateAgentMessageChunk] {
		text.WriteString(u.(*acp.ContentChunk).Content.Text)
	}
	if !strings.HasPrefix(text.String(), "I wrote `kill.txt` containing `hi`.") || !strings.HasSuffix(text.String(), "has 250 lines.") {
		t.Errorf("the answer reads %q", text.String())
	}
	usage := got.updates[acp.UpdateUsage]
	last := usage[len(usage)-1].(*acp.UsageUpdate)
	if last.Cost == nil || last.Cost.Currency != "USD" || last.Cost.Amount <= 0 || last.Size != 1000000 {
		t.Errorf("last usage update %+v: want the turn's cost in USD and the context size", last)
	}
	if len(got.prompts) != 1 || got.prompts[0].StopReason != acp.StopEndTurn || got.prompts[0].Usage.OutputTokens != 351 {
		t.Errorf("prompt replies %+v: want one end_turn with 351 output tokens", got.prompts)
	}
	permission, err := acp.DecodeParams[acp.RequestPermissionParams](got.permissions[0])
	if err != nil || *permission.ToolCall.Kind != acp.ToolExecute || len(permission.Options) != 2 || permission.Options[0].Kind != acp.AllowOnce || permission.Options[1].Kind != acp.RejectOnce {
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
	reply, err := json.Marshal(acp.Message{JSONRPC: "2.0", ID: id, Result: json.RawMessage(`{}`)})
	if err != nil || !strings.Contains(string(reply), `"id":"1"`) {
		t.Errorf("a reply to agy carries %s, %v; want the id as agy sent it", reply, err)
	}

	failed := decodeJournal(t, "claude-fail", journals["claude-fail"])
	if len(failed.errors) == 0 || failed.errors[0].Code != -32000 || failed.errors[0].Message != "Authentication required" {
		t.Errorf("claude-fail errors %+v: want -32000 Authentication required", failed.errors)
	}
}
