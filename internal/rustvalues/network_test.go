package rustvalues

import (
	"archive/tar"
	"archive/zip"
	"bytes"
	"compress/flate"
	"compress/gzip"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"maps"
	"math/rand/v2"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/artifactsnap"
	"github.com/victorarias/attn/internal/codenav"
	"github.com/victorarias/attn/internal/codexshared"
	"github.com/victorarias/attn/internal/desktopentry"
	"github.com/victorarias/attn/internal/download"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/mcpserver"
	"github.com/victorarias/attn/internal/probetui"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/tooldetect"
	"golang.org/x/net/http/httpproxy"
	"nhooyr.io/websocket"
)

func TestTheRustDaemonsNetworkPackagesAnswerAsGos(t *testing.T) {
	defer syscall.Umask(syscall.Umask(0o022))
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}
	askEnrollment(t, ask)
	askAgentProtocol(t, ask)
	askToolServer(t, ask)
	askTools(t, ask)
	askScreens(t, ask)
	askDownloads(t, ask)
	askProxies(ask)
	askSnapshots(t, ask)
	askNavigation(t, ask)
	matches(t, "../../rust/attn-network/testdata/values.json", values)
}

type enrollmentStep struct {
	Files                 map[string]string
	Op                    string
	Home                  enrollment.Home
	Machine, Dial, HomeID string
}

func askEnrollment(t *testing.T, ask asker) {
	id := func(prefix, digit string) string { return prefix + strings.Repeat(digit, 32) }
	unreadable := regexp.MustCompile(`invalid character [^|]*`)
	recorded := regexp.MustCompile(`"recorded_at": "20[^"]*"`)
	made := regexp.MustCompile(`(d|h)-[0-9a-f]{32}`)
	kept := []string{id("d-", "1"), id("d-", "2"), id("h-", "3"), id("h-", "4")}
	ask("enrollment", func(question string) string {
		root := t.TempDir()
		var told []string
		for _, s := range read[[]enrollmentStep](question) {
			for name, content := range s.Files {
				if err := os.WriteFile(filepath.Join(root, name), []byte(content), 0o600); err != nil {
					t.Fatal(err)
				}
			}
			var status enrollment.Status
			var err error
			switch s.Op {
			case "daemon_id":
				status.DaemonID, err = enrollment.EnsureDaemonID(root)
			case "read_daemon_id":
				status.DaemonID, err = enrollment.ReadDaemonID(root)
			case "ensure":
				status, err = enrollment.Ensure(root, kept[0])
			case "load":
				status, err = enrollment.Load(root)
			case "record_home":
				status, err = enrollment.RecordHome(root, s.Home, s.Machine, s.Dial)
			case "leave":
				status, err = enrollment.Leave(root, s.HomeID)
			case "record_machine":
				status, err = enrollment.RecordMachineID(root, s.Machine)
			}
			record, _ := os.ReadFile(filepath.Join(root, enrollment.RecordFileName))
			told = append(told, strings.Join([]string{s.Op, unreadable.ReplaceAllString(or("", err), "UNREADABLE"), jsonOf(status), status.Describe(), status.CopiedFrom(),
				fmt.Sprint(status.AwaitsHomeID(), " ", status.Adopting()), or("", status.CheckHome(enrollment.Home{ID: kept[3], Name: "Attic"})),
				recorded.ReplaceAllString(string(record), `"recorded_at": "NOW"`)}, "|"))
		}
		text := strings.ReplaceAll(strings.Join(told, "\n"), root, "ROOT")
		return made.ReplaceAllStringFunc(text, func(id string) string {
			if slices.Contains(kept, id) {
				return id
			}
			return id[:2] + "MADE"
		})
	}, enrollmentQuestions(kept)...)
	ask("enrollment.sent", func(question string) string {
		var status enrollment.Status
		err := json.Unmarshal([]byte(question), &status)
		return or(jsonOf(status), err)
	}, `{"daemon_id":"a","home_daemon_id":"b"}`, `{"daemon_id":"a","home_daemon_id":"a"}`,
		`{"daemon_id":"a","role":"outpost","home_id":"h","home_daemon_id":"b","home_name":"<n>"}`, `{"daemon_id":"a","role":"home"}`, "{}")
}

func enrollmentQuestions(ids []string) []string {
	files := func(daemon string, record ...string) map[string]string {
		files := map[string]string{"daemon-id": daemon}
		if len(record) > 0 {
			files["enrollment.json"] = record[0]
		}
		return files
	}
	recorded := func(record enrollment.Record) string { return jsonOf(record) }
	first := enrollment.Home{ID: ids[2], DaemonID: ids[1], Name: "Desk", MachineID: "m-1"}
	pair := enrollmentStep{Op: "record_home", Home: first, Machine: "m-9", Dial: "ssh desk"}
	op := func(name string) enrollmentStep { return enrollmentStep{Op: name} }
	load := func(files map[string]string) enrollmentStep { return enrollmentStep{Op: "load", Files: files} }
	leave := func(id string) enrollmentStep { return enrollmentStep{Op: "leave", HomeID: id} }
	machine := func(id string) enrollmentStep { return enrollmentStep{Op: "record_machine", Machine: id} }
	to := func(home enrollment.Home) enrollmentStep { return enrollmentStep{Op: "record_home", Home: home} }
	scripts := [][]enrollmentStep{
		{op("daemon_id"), op("daemon_id")},
		{{Op: "daemon_id", Files: files("")}},
		{{Op: "daemon_id", Files: files("nonsense")}, op("read_daemon_id")},
		{op("read_daemon_id"), op("load")},
		{load(files(ids[0] + "\n")), op("ensure"), op("ensure"), op("load")},
		{load(files(ids[0], "nonsense")), op("ensure"), op("leave")},
		{load(files(ids[0], recorded(enrollment.Record{HomeDaemonID: ids[0]}))), op("ensure")},
		{load(files(ids[0], recorded(enrollment.Record{HomeDaemonID: ids[1], HomeName: "Old"}))), op("ensure"), pair},
		{load(files(ids[0], recorded(enrollment.Record{Role: "visitor"}))), op("ensure")},
		{load(files(ids[0], recorded(enrollment.Record{Role: "home", HomeID: "bad"}))), op("ensure")},
		{load(files(ids[0], recorded(enrollment.Record{Role: "outpost"}))), op("ensure")},
		{load(files(ids[0], recorded(enrollment.Record{Role: "home", HomeID: ids[2]}))), pair, pair, machine("m-10"), leave(ids[3]), leave(ids[2]), leave("")},
		{load(files(ids[0], recorded(enrollment.Record{Role: "outpost", HomeID: ids[2], HomeDaemonID: ids[1], HomeName: "Desk", OwnHomeID: ids[3], RecordedAt: "x"}))),
			to(enrollment.Home{ID: ids[3], DaemonID: ids[1]}), to(enrollment.Home{ID: "bad", DaemonID: ids[1]}), to(enrollment.Home{ID: ids[2], DaemonID: "bad"}), leave(""), op("load")},
		{{Op: "record_machine", Machine: "m-1", Files: files(ids[0])}, op("ensure"), machine(""), machine("m-1"), machine("m-1")},
	}
	var questions []string
	for _, script := range scripts {
		questions = append(questions, jsonOf(script))
	}
	return questions
}

func canonical(value any) string {
	raw, err := json.Marshal(value)
	if err != nil {
		return "error: " + err.Error()
	}
	return jsonOf(tidied(read[any](string(raw))))
}

// tidied leaves out what is null and what is an empty list, which Rust writes for a list that Go has as nil.
func tidied(value any) any {
	switch v := value.(type) {
	case map[string]any:
		for name, member := range v {
			if v[name] = tidied(member); v[name] == nil {
				delete(v, name)
			}
		}
	case []any:
		if len(v) == 0 {
			return nil
		}
		for i, member := range v {
			v[i] = tidied(member)
		}
	}
	return value
}

func askAgentProtocol(t *testing.T, ask asker) {
	journals := recordedJournals(t)
	ask("acp.journals", func(name string) string {
		sum := sha256.New()
		calls := map[string]string{}
		lines := 0
		for _, line := range strings.Split(journals[name], "\n") {
			fields := strings.SplitN(line, " ", 3)
			if len(fields) < 3 || fields[0] != "<" && fields[0] != ">" {
				continue
			}
			text := fields[2]
			if fields[0] == ">" {
				_, text, _ = strings.Cut(text, " ")
			}
			fmt.Fprintln(sum, reread(text, calls))
			lines++
		}
		return fmt.Sprintf("%d %x", lines, sum.Sum(nil))
	}, slices.Collect(maps.Keys(journals))...)
	update := func(update string) string {
		return `{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":` + update + `}}`
	}
	ask("acp.lines", func(line string) string {
		return reread(line, map[string]string{"1": acp.MethodSessionPrompt, "2": acp.MethodSessionNew})
	},
		"", "[]", "{}", "null", `{"id":null,"method":""}`, `{"jsonrpc":"2.0","id":true,"method":"x"}`, `{"jsonrpc":"2.0","id":1.5,"method":"x"}`, `{"jsonrpc":"2.0","id":-7,"method":"x","params":{"a":"<b>"}}`,
		`{"jsonrpc":"2.0","id":"a b","result":null}`, `{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn","usage":{"inputTokens":1,"outputTokens":2,"totalTokens":3}}}`,
		`{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"Authentication required","data":{"x":[1]}}}`, `{"jsonrpc":"2.0","id":2,"result":{"sessionId":"n","modes":{"currentModeId":"a","availableModes":[{"id":"a","name":"A"}]}}}`,
		update(`{"sessionUpdate":"plan","entries":[{"content":"c","priority":"high","status":"pending"}]}`), update(`{"sessionUpdate":"nobody_knows","x":1}`), update(`{"sessionUpdate":"compaction_update","status":"completed"}`),
		update(`{"sessionUpdate":"tool_call","toolCallId":"t","status":"failed","_meta":{"claudeCode":{"toolResponse":{"backgroundTaskId":"b1"}}},"content":[{"type":"diff","path":"/a","oldText":null,"newText":"n"}]}`),
		update(`{"sessionUpdate":"usage_update","used":1,"size":2,"cost":{"amount":0.25,"currency":"USD"},"_meta":{"_claude/model":"opus"}}`))
	ask("acp.written", func(what string) string {
		var line string
		var err error
		switch what {
		case "request":
			line, err = acp.Request(7, acp.MethodSessionPrompt, acp.PromptParams{SessionID: "s", Prompt: []acp.ContentBlock{acp.TextBlock("a <b>"), acp.ImageBlock("image/png", "aGk=")}})
		case "notification":
			line, err = acp.Notification(acp.MethodSessionCancel, acp.CancelParams{SessionID: "s"})
		case "result":
			line, err = acp.Result(read[acp.ID](`"four"`), map[string]any{"outcome": map[string]string{"outcome": "cancelled"}})
		case "error":
			line, err = acp.ErrorReply(acp.NumberID(4), -32601, "no \"x\"")
		case "load":
			line, err = acp.Request(1, acp.MethodSessionLoad, acp.LoadSessionParams{SessionID: "s", Cwd: "/w", MCPServers: []acp.MCPServer{
				{Name: "n", Command: "c", Args: []string{"a"}, Env: []acp.EnvVar{{Name: "K", Value: "V"}}}, {Type: "http", Name: "h", URL: "http://x", Headers: []acp.HTTPHeader{{Name: "A", Value: "B"}}}}})
		default:
			_, err = acp.Result(acp.ID{}, 1)
			return strconv.FormatBool(err != nil)
		}
		return or(line, err)
	}, "request", "notification", "result", "error", "load", "refuses no id")
}

func recordedJournals(t *testing.T) map[string]string {
	packed, err := os.Open("../harness/internal/acp/testdata/spike-journals.tar.gz")
	if err != nil {
		t.Fatal(err)
	}
	defer packed.Close()
	unzipped, err := gzip.NewReader(packed)
	if err != nil {
		t.Fatal(err)
	}
	journals := map[string]string{}
	for files := tar.NewReader(unzipped); ; {
		header, err := files.Next()
		if err == io.EOF {
			return journals
		}
		if err != nil {
			t.Fatal(err)
		}
		if name, isJournal := strings.CutSuffix(filepath.Base(header.Name), ".journal"); isJournal {
			content, err := io.ReadAll(files)
			if err != nil {
				t.Fatal(err)
			}
			journals[name] = string(content)
		}
	}
}

// reread is a line as the types read and write it. calls holds the methods of the requests so far.
func reread(line string, calls map[string]string) string {
	m, err := acp.ParseMessage([]byte(line))
	if err != nil {
		return "unreadable"
	}
	told := []any{m.IsRequest(), m.IsNotification(), m.IsResponse(), m}
	keep := func(value any, err error) {
		if err != nil {
			value = "unreadable"
		}
		told = append(told, value)
	}
	if m.IsRequest() {
		calls[m.ID.String()] = m.Method
	}
	method := m.Method
	if m.IsResponse() {
		method = "answer to " + calls[m.ID.String()]
	}
	switch method {
	case acp.MethodInitialize:
		keep(acp.DecodeParams[acp.InitializeParams](m))
	case acp.MethodSessionNew:
		keep(acp.DecodeParams[acp.NewSessionParams](m))
	case acp.MethodSessionLoad, acp.MethodSessionResume:
		keep(acp.DecodeParams[acp.LoadSessionParams](m))
	case acp.MethodSessionPrompt:
		keep(acp.DecodeParams[acp.PromptParams](m))
	case acp.MethodSetConfigOption:
		keep(acp.DecodeParams[acp.SetConfigOptionParams](m))
	case acp.MethodRequestPermission:
		keep(acp.DecodeParams[acp.RequestPermissionParams](m))
	case acp.MethodSessionUpdate:
		n, err := acp.DecodeParams[acp.SessionNotification](m)
		keep(n, err)
		update, err := n.Update.Decode()
		keep(update, err)
		switch u := update.(type) {
		case *acp.ToolCall:
			told = append(told, u.Ended(), u.BackgroundTask())
		case *acp.UsageUpdate:
			told = append(told, u.Model())
		}
	case "answer to " + acp.MethodInitialize:
		keep(acp.DecodeResult[acp.InitializeResult](m))
	case "answer to " + acp.MethodSessionNew:
		keep(acp.DecodeResult[acp.NewSessionResult](m))
	case "answer to " + acp.MethodSessionLoad, "answer to " + acp.MethodSessionResume:
		keep(acp.DecodeResult[acp.LoadSessionResult](m))
	case "answer to " + acp.MethodSetConfigOption:
		keep(acp.DecodeResult[acp.SetConfigOptionResult](m))
	case "answer to " + acp.MethodSessionPrompt:
		keep(acp.DecodeResult[acp.PromptResult](m))
	}
	return canonical(told)
}

const everyKeyword = `{"type":"object","required":["name"],"additionalProperties":false,"properties":{
	"name":{"type":"string","minLength":2,"maxLength":4,"pattern":"^[a-zé]+$"},"count":{"type":"integer","minimum":1},"ratio":{"type":"number","minimum":0.5},"on":{"type":"boolean"},
	"kinds":{"type":"array","minItems":1,"items":{"type":"string","enum":["a","b",3,null,true]}},"check":{"$ref":"#/$defs/check"},"free":{}},
	"$defs":{"check":{"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}}}`

// catalogQuestions is how many arguments each tool of the catalog is asked about.
const catalogQuestions = 3

func askToolServer(t *testing.T, ask asker) {
	checked := func(schema *mcpserver.Schema, arguments string) string {
		return or("accepted", schema.Validate(read[any](arguments)))
	}
	schema, err := mcpserver.ParseSchema([]byte(everyKeyword))
	if err != nil {
		t.Fatal(err)
	}
	ask("mcpserver.every_keyword", func(string) string { return everyKeyword }, "")
	ask("mcpserver.validate", func(arguments string) string { return checked(schema, arguments) },
		"null", "[]", "3", "{}", `{"name":null}`, `{"name":"a"}`, `{"name":"éé"}`, `{"name":"abcde"}`, `{"name":"A1"}`, `{"name":"ab","other":1}`, `{"name":"ab","count":0}`, `{"name":"ab","count":1.5}`, `{"name":"ab","count":1.0}`, `{"name":"ab","count":"1"}`,
		`{"name":"ab","count":12345678901234567890}`, `{"name":"ab","ratio":0.25}`, `{"name":"ab","ratio":1e21}`, `{"name":"ab","ratio":1e-7}`, `{"name":"ab","on":"yes"}`, `{"name":"ab","kinds":[]}`, `{"name":"ab","kinds":["a","c"]}`, `{"name":"ab","kinds":["a",3]}`, `{"name":"ab","kinds":{}}`,
		`{"name":"ab","check":{}}`, `{"name":"ab","check":{"id":4}}`, `{"name":"ab","check":{"id":"x","more":1}}`, `{"name":"ab","free":[{"x":null}]}`, `{"name":"ab","on":true,"count":3}`)
	ask("mcpserver.schema", func(text string) string {
		_, err := mcpserver.ParseSchema([]byte(text))
		return strconv.FormatBool(err == nil)
	}, "{}", `{"$ref":"#/$defs/a"}`, `{"$ref":"other"}`, `{"properties":{"a":{"items":{"$ref":"#/$defs/a"}}},"$defs":{"a":{"type":"string"}}}`, `{"title":"a"}`, `{"pattern":"("}`, `{"type":"tuple"}`)
	ask("mcpserver.whole_numbers", func(arguments string) string { return string(schema.WholeNumbersAsText([]byte(arguments))) },
		"", "null", "[1]", `{"name":12,"count":3}`, `{"name":-1}`, `{"name":1.0}`, `{ "name" : "x" }`, `{"name":18446744073709551616}`, `{"name":7,"free":"<a>"}`)

	catalog, err := os.ReadFile("../daemon/agent_tools_generated.json")
	if err != nil {
		t.Fatal(err)
	}
	random := rand.New(rand.NewPCG(1, 2))
	schemas := map[string]*mcpserver.Schema{}
	var questions []string
	for _, tool := range read[struct{ Tools []mcpserver.Tool }](string(catalog)).Tools {
		if schemas[tool.Name], err = mcpserver.ParseSchema(tool.InputSchema); err != nil {
			t.Fatal(err)
		}
		raw := read[map[string]any](string(tool.InputSchema))
		for range catalogQuestions {
			questions = append(questions, tool.Name+"|"+jsonOf(drawn(random, raw, raw, 0)))
		}
	}
	ask("mcpserver.catalog", func(question string) string {
		tool, arguments := two(question)
		return checked(schemas[tool], arguments)
	}, questions...)

	served := []mcpserver.Tool{
		{Name: "say", Title: "Say", Description: "says <it>", InputSchema: []byte(`{ "type": "object" }`), Annotations: &mcpserver.Annotations{ReadOnlyHint: true}, Meta: map[string]any{"a": 1}},
		{Name: "draw", InputSchema: []byte("{}")},
	}
	server := mcpserver.New("attn", "1.2", served, func(tool string) string { return "nobody serves " + tool })
	ask("mcpserver.serve", func(question string) string {
		method, rest := two(question)
		contentType, body := two(rest)
		request := httptest.NewRequest(method, "/mcp", strings.NewReader(body))
		request.Header.Set("Content-Type", contentType)
		response := httptest.NewRecorder()
		call := func(_ context.Context, tool string, arguments, meta json.RawMessage) mcpserver.Result {
			if tool == "draw" {
				return mcpserver.Result{Content: []mcpserver.Content{mcpserver.Image([]byte("PNG"), "image/png")}, IsError: true}
			}
			return mcpserver.Result{Content: []mcpserver.Content{mcpserver.Text(tool + string(arguments) + string(meta))}}
		}
		asked := server.Serve(response, request, func() string { return "Be <kind>." }, call)
		header := response.Header()
		return strings.Join([]string{strconv.Itoa(response.Code), header.Get("Allow"), header.Get("Content-Type"), header.Get("X-Content-Type-Options"), asked, response.Body.String()}, "|")
	}, serveQuestions()...)
}

func serveQuestions() []string {
	questions := []string{"GET|application/json|", "POST||{}", "POST|text/plain|{}"}
	for _, call := range []string{
		`{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}`, `{"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"1999"}}`, `{"jsonrpc":"2.0","id":1,"method":"initialize"}`,
		`{"jsonrpc":"2.0","method":"notifications/initialized"}`, `{"jsonrpc":"2.0","id":null,"method":"ping"}`, `{"jsonrpc":"2.0","id":2,"method":"ping"}`, `{"jsonrpc":"2.0","id":3,"result":{}}`, `{"id":4,"method":"ping"}`,
		`{"jsonrpc":"2.0","id":5,"method":"tools/list"}`, `{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"say","arguments":{"x": "<1>"},"_meta":{"y":2}}}`, `{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"draw"}}`,
		`{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"sing"}}`, `{"jsonrpc":"2.0","id":9,"method":"tools/call"}`, `{"jsonrpc":"2.0","id":10,"method":"resources/list"}`,
	} {
		questions = append(questions, "POST|application/json; charset=utf-8|"+call)
	}
	return questions
}

func drawn(random *rand.Rand, root, schema map[string]any, depth int) any {
	if ref, ok := schema["$ref"].(string); ok {
		schema = root["$defs"].(map[string]any)[strings.TrimPrefix(ref, "#/$defs/")].(map[string]any)
	}
	pick := func(from []any) any { return from[random.IntN(len(from))] }
	if depth > 4 || random.IntN(10) == 0 {
		return pick([]any{nil, true, 0, 1.5, -3, "", "x", []any{}, map[string]any{}})
	}
	if members, ok := schema["enum"].([]any); ok && random.IntN(2) == 0 {
		return pick(members)
	}
	switch schema["type"] {
	case "string":
		return pick([]any{"", "C3", "C0", "x", "s-7k3f9m", "é✓", "2026-11-05T09:00:00Z", "https://example.com/pull/1", fmt.Sprint(schema["pattern"])})
	case "integer":
		return random.IntN(2000) - 2
	case "boolean":
		return random.IntN(2) == 0
	case "array":
		items, _ := schema["items"].(map[string]any)
		out := make([]any, random.IntN(4))
		for i := range out {
			out[i] = drawn(random, root, items, depth+1)
		}
		return out
	case "object":
		properties, _ := schema["properties"].(map[string]any)
		out := map[string]any{}
		for _, name := range slices.Sorted(maps.Keys(properties)) {
			if random.IntN(4) > 0 {
				out[name] = drawn(random, root, properties[name].(map[string]any), depth+1)
			}
		}
		if random.IntN(6) == 0 {
			out["session"] = "extra"
		}
		return out
	}
	return nil
}

func askTools(t *testing.T, ask asker) {
	type use struct {
		Name   string          `json:"tool_name"`
		Input  json.RawMessage `json:"tool_input"`
		Output json.RawMessage `json:"tool_output"`
		Cwd    string          `json:"cwd"`
		Home   string          `json:"home"`
	}
	corpus := func(name string) []string {
		raw, err := os.ReadFile("../../cli/attn/testdata/hooks/" + name)
		if err != nil {
			t.Fatal(err)
		}
		var questions []string
		for _, c := range read[[]use](string(raw)) {
			questions = append(questions, jsonOf(c))
		}
		return questions
	}
	ask("tooldetect.markdown", func(question string) string {
		c := read[use](question)
		return strings.Join(tooldetect.MarkdownEdits(c.Name, c.Input, c.Cwd, c.Home), "|")
	}, corpus("markdown-edits.json")...)
	ask("tooldetect.pull_requests", func(question string) string {
		c := read[use](question)
		return strings.Join(tooldetect.PullRequestsCreated(c.Name, c.Input, string(c.Output)), "|")
	}, corpus("pull-request-extraction.json")...)
	ask("tooldetect.files", func(paths string) string {
		return strings.Join(tooldetect.MarkdownFiles(strings.Split(paths, "|"), "/work", "/home/me"), "|")
	}, "a.md|/b.MD|~/c.markdown|~d.md|d.txt|a.md||../e.md", "~", "", "x/./y.md|x//y.md")

	ask("desktopentry.render", func(question string) string {
		text, err := read[desktopentry.Entry](question).Render()
		return or(text, err)
	},
		`{"AppName":"attn","Exec":"/home/u/.local/share/attn/bin/attn-app","Scheme":"attn"}`, `{"AppName":"attn-lx","Exec":"/home/a user/$x/100%/attn-app","Scheme":"attn-lx"}`, "{\"AppName\":\"a\",\"Exec\":\"/a\\\\b/`c'(d)\",\"Scheme\":\"a\"}",
		`{"AppName":"attn","Exec":"bin/attn-app","Scheme":"attn"}`, `{"AppName":"attn","Exec":"/opt/attn"}`, `{"AppName":" ","Exec":"/opt/attn","Scheme":"attn"}`, `{"AppName":"attn","Exec":"/opt/attn\nExec=/bin/sh","Scheme":"attn"}`, `{"AppName":"a\"b","Exec":"/opt/attn","Scheme":"attn"}`)
	ask("codexshared.version", codexshared.UserAgentVersion, "", "codex", "codex/1.2.3 (Linux) x/4", "codex/1.2.3", "codex/", "a/b/c d")
	ask("codexshared.socket_dir", codexshared.SocketDir, "/home/me/.attn", "")
	ask("codexshared.proxy", func(question string) string { return proxied(t, read[[]proxiedMessage](question)) },
		jsonOf([]proxiedMessage{
			{Text: `{"id":1,"method":"ask","params":{"b":1,"a":"<x>"},"extra":[1, 2]}`}, {Text: `{"method":"note","params":{}}`}, {Text: "nonsense"}, {Text: `[1]`},
			{Text: `{"id":"two","method":"noisy","params":{"n":1.50}}`, Binary: true}, {Text: `{"id":3,"method":"refuse"}`}, {Text: `{"id":4,"method":"change","params":{"old":1}}`},
			{Text: `{"id":5,"method":"change"}`}, {Text: `{"id":6,"method":"fail"}`}, {Text: `{"id":7,"method":"watch"}`}, {Text: `{"method":"change"}`}, {Text: `{"id":8,"method":"ask"}`},
		}))
}

type proxiedMessage struct {
	Text   string
	Binary bool
}

// proxied is what Codex's server and then Codex's screen got of what the screen sent through the proxy.
func proxied(t *testing.T, messages []proxiedMessage) string {
	ctx := context.Background()
	pair := func() (near, far *websocket.Conn) {
		accepted := make(chan *websocket.Conn, 1)
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			conn, _ := websocket.Accept(w, r, nil)
			accepted <- conn
		}))
		t.Cleanup(server.Close)
		near, _, err := websocket.Dial(ctx, server.URL, nil)
		if err != nil {
			t.Fatal(err)
		}
		return near, <-accepted
	}
	say := func(to *websocket.Conn, kind websocket.MessageType, text string) {
		if err := to.Write(ctx, kind, []byte(text)); err != nil {
			t.Error(err)
		}
	}
	screen, down := pair()
	up, codex := pair()
	var atCodex, atScreen, delivered []string
	codexEnded, proxyEnded := make(chan struct{}), make(chan struct{})
	go func() {
		defer close(codexEnded)
		for {
			kind, data, err := codex.Read(ctx)
			if err != nil {
				return
			}
			atCodex = append(atCodex, fmt.Sprint("codex ", kind == websocket.MessageBinary, " ", string(data)))
			var m codexshared.Message
			if json.Unmarshal(data, &m) != nil || len(m.ID) == 0 {
				continue
			}
			if m.Method == "noisy" {
				say(codex, kind, `{"method":"hidden"}`)
				say(codex, kind, `{"method":"shown", "params":{"a":"<b>"}}`)
			}
			if m.Method == "fail" {
				say(codex, kind, fmt.Sprintf(`{"id":%s,"error":{"code":1,"message":"<no>"}}`, m.ID))
			} else {
				say(codex, kind, fmt.Sprintf(`{"z":1, "result":{"method":%q},"id":%s}`, m.Method, m.ID))
			}
		}
	}()
	go func() {
		defer close(proxyEnded)
		codexshared.Proxy(ctx, down, up, func(_ context.Context, m *codexshared.Message) (func(*codexshared.Message) func(), error) {
			switch m.Method {
			case "refuse":
				return nil, errors.New("not <now>")
			case "change":
				m.Params = json.RawMessage(`{"changed":"<yes>"}`)
				return func(reply *codexshared.Message) func() {
					reply.Result = json.RawMessage(`{"rewritten":true}`)
					return func() { delivered = append(delivered, "delivered "+string(reply.ID)) }
				}, nil
			case "watch":
				return func(*codexshared.Message) func() { return nil }, nil
			}
			return nil, nil
		}, func(m codexshared.Message) bool { return m.Method != "hidden" })
	}()
	for _, message := range messages {
		kind := websocket.MessageText
		if message.Binary {
			kind = websocket.MessageBinary
		}
		say(screen, kind, message.Text)
		var sent codexshared.Message
		if json.Unmarshal([]byte(message.Text), &sent) != nil || len(sent.ID) == 0 {
			continue
		}
		for {
			kind, data, err := screen.Read(ctx)
			if err != nil {
				t.Fatal(err)
			}
			atScreen = append(atScreen, fmt.Sprint("screen ", kind == websocket.MessageBinary, " ", string(data)))
			if reply := read[codexshared.Message](string(data)); string(reply.ID) == string(sent.ID) {
				break
			}
		}
	}
	_ = screen.CloseNow()
	<-proxyEnded
	<-codexEnded
	return strings.Join(slices.Concat(atCodex, atScreen, delivered), "\n")
}

type wroteTo struct {
	bytes.Buffer
	wrote chan struct{}
}

func (w *wroteTo) Write(p []byte) (int, error) {
	n, err := w.Buffer.Write(p)
	w.wrote <- struct{}{}
	return n, err
}

func askScreens(t *testing.T, ask asker) {
	ask("probetui", func(question string) string {
		style, sizes := two(question)
		first, second := two(sizes)
		ctx, cancel := context.WithCancel(context.Background())
		defer cancel()
		winch := make(chan os.Signal)
		screen := &wroteTo{wrote: make(chan struct{})}
		now := first
		ended := make(chan error)
		go func() {
			ended <- probetui.Run(ctx, screen, probetui.Style(style), func() (cols, rows int, err error) {
				_, err = fmt.Sscanf(now, "%dx%d", &cols, &rows)
				return cols, rows, err
			}, winch, time.Hour)
		}()
		<-screen.wrote
		<-screen.wrote
		now = second
		winch <- syscall.SIGWINCH
		<-screen.wrote
		<-screen.wrote
		cancel()
		<-screen.wrote
		if err := <-ended; err != nil {
			t.Fatal(err)
		}
		return screen.String()
	}, "codex|80x24|100x30", "codex|10x3|1x1", "claude|80x24|100x30", "claude|10x3|1x1", "claude|40x60|200x5")
	ask("probetui.style", func(text string) string {
		style, err := probetui.ParseStyle(text)
		return or(string(style), err)
	}, "codex", "claude", "", "vi")
}

func askProxies(ask asker) {
	var questions []string
	settings := []string{
		"http://web:3128|https://user:p%40ss@secure:3129|", "socks5://sock:1081|web:8080|", "|socks5h://sock:1081|", "bad url%|http://web:3128|*", "http://web:3128||",
		"http://web:3128|http://web:3128| Cloud.Test , .inner.test:8443,*.wild.test,192.0.2.0/24,198.51.100.7:8080,[2001:db8::1]:443,2001:db8:1::/48,::ffff:203.0.113.9,:99,bad/33",
		"http://web:3128||::ffff:192.0.2.0/120,::ffff:10.0.0.0/90", "http://web:3128||::ffff:0.0.0.0/96", "http://web:3128||::/0",
	}
	for _, setting := range settings {
		for _, url := range []string{
			"http://cloud.test/x", "https://cloud.test/x", "https://sub.cloud.test", "https://mycloud.test", "https://inner.test:8443", "https://a.inner.test:8443", "https://a.inner.test",
			"http://wild.test", "http://a.wild.test", "http://localhost:4300", "http://127.0.0.1:4300", "http://127.9.9.9", "https://[::1]:9", "http://192.0.2.200", "http://192.0.3.1", "http://198.51.100.7:8080",
			"http://198.51.100.7", "https://[2001:db8::1]", "http://[2001:db8::1]:81", "http://[2001:db8:1:2::3]", "http://203.0.113.9", "http://[::ffff:192.0.2.5]", "http://10.0.0.1", "ftp://cloud.test",
		} {
			questions = append(questions, setting+"|"+url)
		}
	}
	ask("http.proxies", func(question string) string {
		asked := strings.Split(question, "|")
		config := httpproxy.Config{HTTPProxy: asked[0], HTTPSProxy: asked[1], NoProxy: asked[2]}
		to, _ := url.Parse(asked[3])
		proxy, err := config.ProxyFunc()(to)
		if err != nil {
			return "error: " + err.Error()
		}
		if proxy == nil {
			return "none"
		}
		password, _ := proxy.User.Password()
		return strings.Join([]string{proxy.Scheme, proxy.Host, proxy.User.Username(), password}, " ")
	}, questions...)
}

func askDownloads(t *testing.T, ask asker) {
	archives := builtArchives(t)
	ask("download.archives", func(name string) string { return base64.StdEncoding.EncodeToString(archives[name]) }, slices.Collect(maps.Keys(archives))...)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		content, ok := archives[strings.TrimPrefix(r.URL.Path, "/")]
		if !ok {
			http.NotFound(w, r)
			return
		}
		_, _ = w.Write(content)
	}))
	defer server.Close()
	cutShort := regexp.MustCompile("unexpected EOF")
	ask("download.unpacked", func(question string) string {
		name, digest := two(question)
		if digest == "" {
			sum := sha256.Sum256(archives[name])
			digest = "sha256:" + strings.ToUpper(hex.EncodeToString(sum[:]))
		}
		root := t.TempDir()
		dir := filepath.Join(root, "programs", "tool")
		err := download.Install(dir, "v1", func(scratch, into string) error {
			return download.Unpacked(context.Background(), download.Archive{URL: server.URL + "/" + name, Digest: digest}, scratch, into)
		})
		if err != nil {
			why := strings.NewReplacer(server.URL, "SERVER", root, "ROOT").Replace("error: " + err.Error())
			return cutShort.ReplaceAllString(regexp.MustCompile(`tool-\d+`).ReplaceAllString(why, "tool-MADE"), "CUT SHORT")
		}
		return download.Version(dir) + "\n" + listed(t, dir)
	}, append(slices.Collect(maps.Keys(archives)), "gone.tar.gz", "program.tar.gz|sha256:00", "program.tar.gz|md5:00", "program.tar.gz|nonsense")...)
}

func listed(t *testing.T, dir string) string {
	var lines []string
	err := filepath.WalkDir(dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		name, _ := filepath.Rel(dir, path)
		line := fmt.Sprintf("%s %o", name, info.Mode().Perm())
		if !entry.IsDir() {
			content, err := os.ReadFile(path)
			if err != nil {
				return err
			}
			line += " " + string(content)
		}
		lines = append(lines, line)
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	slices.Sort(lines)
	return strings.Join(lines, "\n")
}

type member struct {
	name, content string
	kind          byte
	mode          int64
}

// oldType is how tar archives from before 1988 mark a file, and a folder by the slash at the end of its name.
const oldType = 0

func builtArchives(t *testing.T) map[string][]byte {
	tool := member{"bin/tool", "#!/bin/sh\n", tar.TypeReg, 0o755}
	notes := member{"share/a note é.txt", "read me", tar.TypeReg, 0o444}
	folder := member{"share/", "", tar.TypeDir, 0o700}
	long := member{strings.Repeat(strings.Repeat("deep", 25)+"/", 3) + "file", "far", tar.TypeReg, 0o600}
	bz2, err := base64.StdEncoding.DecodeString(toolInBzip2)
	if err != nil {
		t.Fatal(err)
	}
	whole := tarred(t, tool, folder, notes, long)
	return map[string][]byte{
		"program.tar.gz": whole, "program.zip": zipped(t, tool, folder, notes, long), "program.tar.bz2": bz2,
		"nomode.zip": zipped(t, member{"plain", "p", tar.TypeReg, -1}), "outside.tar.gz": tarred(t, member{"../evil", "x", tar.TypeReg, 0o644}), "rooted.zip": zipped(t, member{"/evil", "x", tar.TypeReg, 0o644}),
		"link.tar.gz": tarred(t, tool, member{"alias", "", tar.TypeSymlink, 0o777}), "hard.tar.gz": tarred(t, tool, member{"alias", "", tar.TypeLink, 0o777}), "link.zip": zipped(t, member{"alias", "bin/tool", tar.TypeSymlink, 0o777}),
		"fifo.tar.gz": tarred(t, member{"pipe", "", tar.TypeFifo, 0o644}), "twice.tar.gz": tarred(t, tool, tool), "dot.tar.gz": tarred(t, member{"./", "", tar.TypeDir, 0o755}, member{"./x", "x", tar.TypeReg, 0o644}),
		"empty.zip": zipped(t), "folder.tar.gz": tarred(t, member{"a/../../b/", "", tar.TypeDir, 0o755}), "cut.tar.gz": whole[:len(whole)/2], "nonsense.tar.gz": []byte("nonsense"),
		"oldfolders.tar.gz": tarred(t, member{"empty/", "", oldType, 0o755}, member{"sub/", "", oldType, 0o755}, member{"sub/tool", "old", oldType, 0o755}),
		"markedfolder.zip":  zipped(t, member{"dir", "", tar.TypeDir, 0o755}, member{"dir/tool", "x", tar.TypeReg, 0o644}),
	}
}

func tarred(t *testing.T, members ...member) []byte {
	var out bytes.Buffer
	packed, err := gzip.NewWriterLevel(&out, flate.NoCompression)
	if err != nil {
		t.Fatal(err)
	}
	var plain bytes.Buffer
	files := tar.NewWriter(&plain)
	for _, m := range members {
		header := &tar.Header{Name: m.name, Mode: m.mode, Typeflag: m.kind, ModTime: time.Unix(1767323046, 0), Size: int64(len(m.content))}
		if m.kind == tar.TypeSymlink || m.kind == tar.TypeLink {
			header.Linkname = "bin/tool"
		}
		if m.kind == oldType {
			header.Typeflag, header.Name = tar.TypeReg, strings.TrimSuffix(m.name, "/")
		}
		if err := files.Flush(); err != nil {
			t.Fatal(err)
		}
		begins := plain.Len()
		if err := files.WriteHeader(header); err != nil {
			t.Fatal(err)
		}
		if m.kind == oldType {
			block := plain.Bytes()[begins:]
			copy(block, m.name)
			block[156] = 0
			copy(block[148:156], "        ")
			sum := 0
			for _, b := range block {
				sum += int(b)
			}
			copy(block[148:156], fmt.Sprintf("%06o\x00 ", sum))
		}
		if _, err := io.WriteString(files, m.content); err != nil {
			t.Fatal(err)
		}
	}
	if err := files.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err := plain.WriteTo(packed); err != nil {
		t.Fatal(err)
	}
	if err := packed.Close(); err != nil {
		t.Fatal(err)
	}
	return out.Bytes()
}

func zipped(t *testing.T, members ...member) []byte {
	var out bytes.Buffer
	files := zip.NewWriter(&out)
	for _, m := range members {
		header := &zip.FileHeader{Name: m.name, Method: zip.Store}
		if m.mode >= 0 {
			header.SetMode(os.FileMode(m.mode) | map[byte]os.FileMode{tar.TypeSymlink: os.ModeSymlink, tar.TypeDir: os.ModeDir}[m.kind])
		}
		to, err := files.CreateHeader(header)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := io.WriteString(to, m.content); err != nil {
			t.Fatal(err)
		}
	}
	if err := files.Close(); err != nil {
		t.Fatal(err)
	}
	return out.Bytes()
}

// toolInBzip2 is an archive that holds one file, tool, made with tar and bzip2, because Go writes no bzip2.
const toolInBzip2 = "QlpoOTFBWSZTWeLAd/AAAH97hMoQAEBoAP+AAARwZZ4AAACACCAAdQ0jTUBoAxqB6QSVGh6gBoBo0aRlC9zkIGpASMX1kdaLKkCJlCdZyfHRgXTISMcaQihunmDO1bFR9xSVvWZyUDw2X19UGEKxIiD8XckU4UJDiwHfwA=="

func askSnapshots(t *testing.T, ask asker) {
	dir := t.TempDir()
	for name, content := range snapshotFiles {
		path := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	ask("artifactsnap.files", func(name string) string { return snapshotFiles[name] }, slices.Collect(maps.Keys(snapshotFiles))...)
	ask("artifactsnap", func(page string) string {
		path := filepath.Join(dir, "page.html")
		if err := os.WriteFile(path, []byte(page), 0o600); err != nil {
			t.Fatal(err)
		}
		out, warnings, err := artifactsnap.Snapshot(path)
		return or(strings.Join(append([]string{string(out)}, warnings...), "\n"), err)
	}, snapshotPages...)
}

var snapshotFiles = map[string]string{
	"shot.png": "PNG", "wide shot.PNG": "WIDE", "bg.gif": "GIF", "clip.mp4": "MP4", "icon.svg": "<svg/>", "note.unknown-to-all": "?", "é.json": "{}", "empty.css": "",
	"css/site.css": "body{background:url(../bg.gif)} @import 'more.css'; @import url(\"https://example.com/x.css\") screen; a{b:url( 'gone.png' )} </style>",
	"css/more.css": "p{color:red} @import more.css;", "app.js": "if (a </script> b) {} <!-- <script>",
}

var snapshotPages = []string{
	"", "plain < text & <3 more", `<!doctype html><img src="shot.png">`, `<IMG SRC=shot.png ALT='a "b" &amp; <c>'/>`, `<img src=shot.png/>`, `<img src = 'wide%20shot.PNG' >`,
	`<img srcset="shot.png 1x, wide%20shot.PNG  2x,https://e.com/a.png 3x, ">`, `<video src="./clip.mp4" poster="shot.png"></video><source src=note.unknown-to-all>`,
	`<link rel="Stylesheet" href="css/site.css" media="print & <screen>">`, `<link rel=stylesheet href=gone.css>`, `<link rel="stylesheet" href="empty.css">`, `<link rel="shortcut icon" href="icon.svg"><link rel=preload href=css/site.css><link rel=next href=app.js>`,
	`<style>.a{background:url('shot.png')} &amp; <b>url(shot.png)</b></style>url(shot.png)`, `<style>@import "css/more.css" screen;</style>`, `<style/>url(shot.png)`, `<div style="background:url(shot.png)">`, `<div style='background:url(&quot;shot.png&quot;)' b>`,
	`<script src="app.js" integrity="x" crossorigin defer></script>`, `<script src=app.js />after`, `<script src=gone.js></script>`, `<script>"<img src=shot.png>" <!-- <script> </script> <img src=shot.png> --> </script><img src=shot.png>`,
	`<script><!--<script></script></script></script>`, `<script><!-- a -->b</script>`, `<script><!-x</script>`, `<script><!--<scripty></script>`, `<script><!-- <script --> </script> --></script>x`,
	`<textarea><img src=shot.png></textarea><title><img src=shot.png></TITLE ><xmp><img src=shot.png></xm></xmp><img src=shot.png>`, `<plaintext><img src=shot.png>`, `<noscript><img src=shot.png></noscript>`,
	`<!-- <img src=shot.png> --><!--><img src=shot.png><!---><img src=shot.png>`, `<!--a--!><img src=shot.png><!--a--!-b--><img src=shot.png>`, `<!-- open <img src=shot.png>`, `<!x><?php <img src=shot.png>?></><img src=shot.png></3 <img src=shot.png>`,
	"<!", "<!-", "<!doct", "a</", "a<b", `<img src="shot.png`, `x<img src=shot.png`,
	`<a href="./other.html">next</a><a href="./other.html">again</a><area href=#top><a href="mailto:a@b">`, `<iframe src="inner.html"></iframe><object data=a.pdf><embed src=//cdn/x>`, `<image href="shot.png" xlink:href="bg.gif"><feImage href=shot.png>`,
	`<img src="gone.png"><img src=gone.png>`, `<img src="https://example.com/a.png"><img src="data:x"><img src="">`, `<img src="shot.png?v=2#x"><img src="?v=2"><img src="%zz.png"><img src="  shot.png  ">`, `<img src="é.json">`, `<img src="./css">`,
	`<img src=shot.png alt="&lt;&copy&copy;&copycat;&copy=1&notit;&not;&#38;&#x26;&#X1F600;&#128;&#0;&#xD800;&#1114112;&#;&#x;&#12x&bogus;&AMP;&ThickSpace;&NotEqualTilde;&fjlig;&amp">`,
	"<img src=shot.png alt='a\r\nb\rc\x00d\te'>", "<img src=shot.png title=\"a\r&#13;b\">", "<img\fsrc=shot.png\fx>",
	`<img src=shot.png a a=2 A=3 =b "c"='d' e/f=g / h>`, `<img src=shot.png a="1"b='2'c>`, `<img src=shot.png data-é="ü" ÀB=c>`, `<svg><style>a{b:url(shot.png)}</style></svg></style>url(x)`,
}

func askNavigation(t *testing.T, ask asker) {
	ask("codenav.definition", func(text string) string {
		def, err := codenav.ParseDefinition(text)
		return or(canonical(def), err)
	}, `{"command":["zls","-x"],"extensions":[".zig"]}`, `{"command":["a"],"extensions":[".a"],"roots":["r"],"settings":{ "b": [1] },"language_ids":{".a":"aa"},"prepare":{"command":["p"],"inputs":["*.b"]}} rest`,
		`{"command":[],"extensions":[".a"]}`, `{"command":[" "],"extensions":[".a"]}`, `{"command":["a"]}`, `{"command":["a"],"extensions":[".a","b"]}`, `{"command":["a"],"extensions":[".a"],"prepare":{"inputs":["x"]}}`, `{"command":["a"],"extensions":[".a"],"prepare":{"command":["x"]}}`)
	builtins := codenav.Definitions(codenav.Builtins())
	ask("codenav.builtin", func(language string) string { return canonical(builtins[language]) }, slices.Collect(maps.Keys(builtins))...)
	withRuby := maps.Clone(builtins)
	withRuby["ruby"] = codenav.Definition{Command: []string{"r"}, Extensions: []string{".rbs", ".go"}}
	ask("codenav.languages", func(path string) string {
		return strings.Join([]string{builtins.LanguageOf(path), builtins.UndefinedLanguageOf(path), withRuby.LanguageOf(path), withRuby.UndefinedLanguageOf(path)}, "|")
	}, "a.go", "a.GO", "b/c.tsx", "x.cjs", "x.py", "x.rs", "x.java", "x.kts", "x.h", "x.HPP", "x.rb", "x.rbs", "x.exs", "x.txt", "Makefile", ".go", "x.d.ts")
	ask("codenav.no_definition", codenav.NoDefinition, "zig")
	ask("codenav.conversation", func(question string) string { return conversation(t, read[navigation](question)) }, conversationQuestions()...)
}

// navigation is a review of a repository, asked about while its files change.
type navigation struct {
	// Answers holds what the language server answers, as testdata/language_server.sh reads it.
	Answers map[string]string `json:",omitempty"`
	Command []string          `json:",omitempty"`
	Roots   []string          `json:",omitempty"`
	Steps   []navigationStep
}

type navigationStep struct {
	Write   map[string]string `json:",omitempty"`
	Remove  []string          `json:",omitempty"`
	Answers map[string]string `json:",omitempty"`
	Head    string            `json:",omitempty"`
	Dirty   []string          `json:",omitempty"`
	Moved   []string          `json:",omitempty"`
	Refusal string            `json:",omitempty"`
	Path    string
	Kind    string
	Line    int
	At      int
}

func conversationQuestions() []string {
	files := map[string]string{"a.go": "one\n", "b.go": "two", "sub/go.mod": "", "sub/c.go": "three", "sub/deep/é #1+.go": "four"}
	place := `{"uri":"file:///x/a%20b.go","range":{"start":{"line":1,"character":2},"end":{"line":3,"character":4}}}`
	link := `{"targetUri":"file:///x/l.go","targetRange":{"start":{"line":9,"character":9},"end":{"line":9,"character":9}},"targetSelectionRange":{"start":{"line":5,"character":6},"end":{"line":5,"character":7}}}`
	hover := func(contents string) navigationStep {
		return navigationStep{Path: "a.go", Kind: "hover", Line: 1, Answers: map[string]string{"hover": contents}}
	}
	first := navigationStep{Write: files, Path: "a.go", Kind: "hover", Line: 1}
	refused := first
	refused.Refusal = "git is gone"
	reviews := []navigation{
		{Roots: []string{"go.mod"}, Answers: map[string]string{"definition": "[" + place + "," + link + `,{"uri":"https://x/y"}]`, "references": place, "hover": `{"contents":{"kind":"plaintext","value":" func A "}}`}, Steps: []navigationStep{
			{Write: files, Head: "h1", Dirty: []string{"b.go"}, Path: "a.go", Kind: "definition", Line: 3, At: 7},
			{Head: "h1", Dirty: []string{"b.go"}, Path: "a.go", Kind: "references", Line: 1},
			{Write: map[string]string{"a.go": "one more <&>\n", "b.go": "two more"}, Head: "h1", Dirty: []string{"b.go", "a.go"}, Path: "a.go", Kind: "hover", Line: 1},
			{Remove: []string{"a.go"}, Head: "h1", Dirty: []string{"a.go"}, Path: "b.go", Kind: "definition", Line: 1},
			{Write: map[string]string{"a.go": "again"}, Head: "h2", Moved: []string{"a.go", "b.go", "gone.go"}, Path: "a.go", Kind: "definition", Line: 1},
			{Head: "h2", Path: "gone.go", Kind: "definition", Line: 1},
			{Head: "h2", Path: "sub/deep/é #1+.go", Kind: "definition", Line: 1},
			{Head: "h2", Path: "x.txt", Kind: "definition", Line: 1},
			{Head: "h2", Path: "a.go", Kind: "definition", Line: 1, Refusal: "git is gone"},
		}},
		{Steps: []navigationStep{
			{Write: files, Path: "a.go", Kind: "definition", Line: 1}, {Path: "a.go", Kind: "references", Line: 1, Answers: map[string]string{"references": "[]"}},
			{Path: "a.go", Kind: "definition", Line: 1, Answers: map[string]string{"definition": `!{"code":-32000,"message":"no package"}`}},
			hover("null"), hover(`{"contents":"plain"}`), hover(`{"contents":{"language":"go","value":"func B"}}`), hover(`{"contents":[{"language":"go","value":"func B"},"and text"," ",[["deep"],"er"]]}`), hover(`{"contents":[]}`), hover(`{"contents":7}`), hover("{}"),
		}},
		{Answers: map[string]string{"initialize": `!{"code":-32602,"message":"unknown option"}`}, Steps: []navigationStep{first, {Path: "a.go", Kind: "hover", Line: 1}}},
		{Command: []string{"attn-no-such-server"}, Steps: []navigationStep{first}},
		{Command: []string{"/bin/sh", "-c", "printf 'Usage: gopls [flags]\\nX-two-words: a:b \\nx-Two-words: c\\n\\n'; cat >/dev/null"}, Steps: []navigationStep{first}},
		{Command: []string{"/no/such/server"}, Steps: []navigationStep{first}},
		{Steps: []navigationStep{refused}},
	}
	var questions []string
	for _, review := range reviews {
		questions = append(questions, jsonOf(review))
	}
	return questions
}

func conversation(t *testing.T, asked navigation) string {
	root := t.TempDir()
	repository, answers, log := filepath.Join(root, "repo"), filepath.Join(root, "answers"), filepath.Join(root, "log")
	write := func(folder string, files map[string]string) {
		for name, content := range files {
			path := filepath.Join(folder, name)
			if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
	write(answers, asked.Answers)
	command := asked.Command
	if command == nil {
		script, err := filepath.Abs("../../rust/attn-network/testdata/language_server.sh")
		if err != nil {
			t.Fatal(err)
		}
		command = []string{"/bin/sh", script, log, answers}
	}
	definitions := codenav.Definitions{"go": {Command: command, Extensions: []string{".go"}, Roots: asked.Roots, Settings: json.RawMessage(`{"b":[1]}`)}}
	in := func(names []string) []string {
		var paths []string
		for _, name := range names {
			paths = append(paths, filepath.Join(repository, name))
		}
		return paths
	}
	var told []string
	var step navigationStep
	clock := stepclock.New()
	manager := codenav.NewManager(codenav.Config{
		BinDir: filepath.Join(root, "bin"), ReapDir: filepath.Join(root, "servers"),
		Definitions: func(string) codenav.Definitions { return definitions },
		Worktree: func(context.Context, string, string) (codenav.Worktree, error) {
			if step.Refusal != "" {
				return codenav.Worktree{}, fmt.Errorf("%s", step.Refusal)
			}
			return codenav.Worktree{Head: step.Head, Dirty: in(step.Dirty), Moved: in(step.Moved)}, nil
		},
		IdleStop: func(fn func()) stepclock.Timer { return clock.AfterFunc("idle", time.Hour, fn) },
		Now:      time.Now, Changed: func(codenav.Key, []string) {}, Logf: func(string, ...any) {},
	})
	for _, step = range asked.Steps {
		write(repository, step.Write)
		write(answers, step.Answers)
		for _, name := range step.Remove {
			if err := os.Remove(filepath.Join(repository, name)); err != nil {
				t.Fatal(err)
			}
		}
		answer, err := manager.Ask(context.Background(), "review", repository, filepath.Join(repository, step.Path), step.Line, step.At, step.Kind)
		line := []string{answer.Language, answer.Program, answer.Text, or("", err)}
		for _, l := range answer.Locations {
			line = append(line, fmt.Sprintf("%s:%d:%d-%d:%d", l.Path, l.Line, l.Character, l.EndLine, l.EndChar))
		}
		told = append(told, strings.Join(line, "|"))
	}
	manager.Stop()
	logged, _ := os.ReadFile(log)
	var ends []string
	for message := range strings.Lines(string(logged)) {
		message = withSortedKeys(message)
		if strings.Contains(message, `"method":"shutdown"`) || strings.Contains(message, `"method":"exit"`) {
			ends = append(ends, message)
		} else {
			told = append(told, message)
		}
	}
	slices.Sort(ends)
	text := strings.ReplaceAll(strings.Join(append(told, ends...), "\n"), root, "ROOT")
	return regexp.MustCompile(`"processId":\d+`).ReplaceAllString(text, `"processId":0`)
}

func withSortedKeys(message string) string {
	var value any
	if err := json.Unmarshal([]byte(message), &value); err != nil {
		return "unreadable: " + message
	}
	sorted, _ := json.Marshal(value)
	return string(sorted)
}
