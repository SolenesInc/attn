package github

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"regexp"
	"slices"
	"sort"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/vektah/gqlparser/v2/ast"
	"github.com/vektah/gqlparser/v2/parser"
	"github.com/victorarias/attn/internal/protocol"
	"golang.org/x/time/rate"
)

var update = flag.Bool("update", false, "write testdata/corpus.jsonl again from what this package answers")

const corpusFile = "testdata/corpus.jsonl"

// corpusAnswer is what the stand-in for GitHub says to the next request. {URL} is its own address.
type corpusAnswer struct {
	Status  int               `json:"status,omitempty"`
	Headers map[string]string `json:"headers,omitempty"`
	Body    string            `json:"body,omitempty"`
	Gzipped string            `json:"gzipped,omitempty"`
	// Queue answers a merge queue query: each pull request is queued at the position of its number.
	Queue bool `json:"queue,omitempty"`
	// Cut ends the connection without an answer ("close", "reset"), or in the middle of one ("half").
	Cut string `json:"cut,omitempty"`
}

type corpusRequest struct {
	// Connection is counted only in the scenarios that lose one. Which kept one a request takes is a matter of moments.
	Connection int               `json:"connection,omitempty"`
	Method     string            `json:"method"`
	Target     string            `json:"target"`
	Headers    map[string]string `json:"headers"`
	Body       any               `json:"body"`
}

type corpusScenario struct {
	Name     string          `json:"name"`
	Base     string          `json:"base,omitempty"`
	Counted  bool            `json:"counted,omitempty"`
	Steps    [][]string      `json:"steps"`
	Answers  []corpusAnswer  `json:"answers,omitempty"`
	Requests []corpusRequest `json:"requests,omitempty"`
	Results  []any           `json:"results"`
	Log      []string        `json:"log,omitempty"`
}

// TestCorpus checks the answers that the Rust port in rust/attn-git is checked against too.
func TestCorpus(t *testing.T) {
	t.Setenv(MockGatewayEnv, "")
	local := time.Local
	time.Local = time.UTC
	t.Cleanup(func() { time.Local = local })
	var made bytes.Buffer
	out := json.NewEncoder(&made)
	out.SetEscapeHTML(false)
	for _, scenario := range corpusScenarios() {
		runCorpus(t, &scenario)
		if err := out.Encode(scenario); err != nil {
			t.Fatal(err)
		}
	}
	if *update {
		if err := os.MkdirAll("testdata", 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(corpusFile, made.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	recorded, err := os.ReadFile(corpusFile)
	if err != nil {
		t.Fatal(err)
	}
	was, is := strings.Split(string(recorded), "\n"), strings.Split(made.String(), "\n")
	for at := range min(len(was), len(is)) {
		if was[at] != is[at] {
			t.Errorf("recorded %s\nthis package answers %s", was[at], is[at])
		}
	}
	if len(was) != len(is) {
		t.Errorf("%s has %d lines; this package gives %d. Run the test with -update and read the difference", corpusFile, len(was), len(is))
	}
}

type corpusServer struct {
	listener    net.Listener
	mu          sync.Mutex
	connections int
	answers     []corpusAnswer
	requests    []corpusRequest
	open        []net.Conn
}

func serveCorpus(t *testing.T, answers []corpusAnswer) *corpusServer {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	server := &corpusServer{listener: listener, answers: answers}
	var serving sync.WaitGroup
	serving.Go(func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			server.mu.Lock()
			server.connections++
			number := server.connections
			server.open = append(server.open, conn)
			server.mu.Unlock()
			serving.Go(func() { server.serve(conn, number) })
		}
	})
	t.Cleanup(func() {
		listener.Close()
		server.mu.Lock()
		for _, conn := range server.open {
			conn.Close()
		}
		server.mu.Unlock()
		serving.Wait()
	})
	return server
}

func (s *corpusServer) address() string { return "http://" + s.listener.Addr().String() }

var corpusHeaders = []string{"Authorization", "Accept", "X-Github-Api-Version", "Content-Type", "If-None-Match", "Accept-Encoding"}

func (s *corpusServer) serve(conn net.Conn, number int) {
	defer conn.Close()
	reader := bufio.NewReader(conn)
	for {
		request, err := http.ReadRequest(reader)
		if err != nil {
			return
		}
		text, err := io.ReadAll(request.Body)
		if err != nil {
			return
		}
		seen := corpusRequest{Connection: number, Method: request.Method, Target: request.URL.String(), Headers: map[string]string{}}
		for _, name := range corpusHeaders {
			if value := request.Header.Get(name); value != "" {
				seen.Headers[name] = value
			}
		}
		if len(text) > 0 && json.Unmarshal(text, &seen.Body) != nil {
			return
		}
		queried := ""
		if fields, ok := seen.Body.(map[string]any); ok {
			queried, _ = fields["query"].(string)
			if strings.Count(queried, "mergeQueueEntry") > 1 {
				seen.Body = "a merge queue query"
			}
		}
		s.mu.Lock()
		s.requests = append(s.requests, seen)
		if len(s.answers) == 0 {
			s.mu.Unlock()
			return
		}
		answer := s.answers[0]
		s.answers = s.answers[1:]
		s.mu.Unlock()
		if answer.Queue {
			answer.Body = queueOf(queried)
		}
		if !s.answer(conn, answer) {
			return
		}
	}
}

var queuedPullRequest = regexp.MustCompile(`(p\d+):[^{]*\{pullRequest\(number:(\d+)\)`)

func queueOf(query string) string {
	var entries []string
	for _, match := range queuedPullRequest.FindAllStringSubmatch(query, -1) {
		entries = append(entries, fmt.Sprintf(`%q:{"pullRequest":{"mergeQueueEntry":{"state":"queued","position":%s}}}`, match[1], match[2]))
	}
	return `{"data":{` + strings.Join(entries, ",") + "}}"
}

func (s *corpusServer) answer(conn net.Conn, answer corpusAnswer) bool {
	if answer.Cut == "reset" {
		conn.(*net.TCPConn).SetLinger(0)
	}
	if answer.Cut == "reset" || answer.Cut == "close" {
		return false
	}
	body := []byte(answer.Body)
	head := fmt.Sprintf("HTTP/1.1 %d %s\r\n", answer.Status, http.StatusText(answer.Status))
	if answer.Gzipped != "" {
		body, _ = base64.StdEncoding.DecodeString(answer.Gzipped)
		head += "Content-Encoding: gzip\r\n"
	}
	for name, value := range answer.Headers {
		head += name + ": " + strings.ReplaceAll(value, "{URL}", s.address()) + "\r\n"
	}
	length := len(body)
	if answer.Cut == "half" {
		length++
	}
	if answer.Status != http.StatusNotModified {
		head += fmt.Sprintf("Content-Length: %d\r\n", length)
	}
	conn.Write(append([]byte(head+"\r\n"), body...))
	return answer.Cut == ""
}

func gzipped(text string) string {
	var out bytes.Buffer
	writer := gzip.NewWriter(&out)
	writer.Write([]byte(text))
	writer.Close()
	return base64.StdEncoding.EncodeToString(out.Bytes())
}

func runCorpus(t *testing.T, scenario *corpusScenario) {
	server := serveCorpus(t, scenario.Answers)
	base := scenario.Base
	if base == "" {
		base = "{URL}"
	}
	var logged []string
	logf := func(format string, args ...any) { logged = append(logged, fmt.Sprintf(format, args...)) }
	pacing, stop := context.WithCancel(context.Background())
	defer stop()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	client, err := newClientWithToken(pacing, logf, "github.com", strings.ReplaceAll(base, "{URL}", server.address()), "ghp_token")
	if err != nil {
		t.Fatal(err)
	}
	for _, step := range scenario.Steps {
		name, cut := strings.CutPrefix(step[0], "!")
		var result any
		switch name {
		case "cancel":
			cancel()
		case "stop":
			stop()
		case "drain":
			client.selfLimiter.ReserveN(time.Now(), 60)
		default:
			result, err = corpusCall(ctx, client, name, step[1:])
			if err != nil {
				text := strings.ReplaceAll(err.Error(), server.address(), "{URL}")
				if cut {
					text = corpusCut(text)
				}
				result = map[string]any{"error": text, "kind": corpusKind(err)}
			}
		}
		scenario.Results = append(scenario.Results, result)
	}
	server.mu.Lock()
	defer server.mu.Unlock()
	scenario.Requests, scenario.Log = server.requests, logged
	if !scenario.Counted {
		for at := range scenario.Requests {
			scenario.Requests[at].Connection = 0
		}
	}
	if len(server.answers) > 0 {
		t.Errorf("%s: %d answers were not asked for", scenario.Name, len(server.answers))
	}
}

// corpusCut leaves out the words of the system or of the JSON reader, which each language chooses.
func corpusCut(text string) string {
	if quoted := strings.LastIndex(text, `"`); quoted >= 0 {
		return text[:quoted+1]
	}
	return text[:strings.LastIndex(text, ": ")]
}

func corpusKind(err error) string {
	var api *APIError
	switch {
	case errors.Is(err, ErrNoToken):
		return "no token"
	case errors.Is(err, ErrRateLimited):
		return "rate limited"
	case errors.Is(err, ErrNotFound):
		return "not found"
	case errors.Is(err, ErrStopping):
		return "stopping"
	case errors.Is(err, ErrReadinessHeadChanged):
		return "head changed"
	case errors.Is(err, context.Canceled):
		return "canceled"
	case errors.As(err, &api):
		return "status " + strconv.Itoa(api.StatusCode)
	}
	return ""
}

func corpusCall(ctx context.Context, client *Client, name string, args []string) (any, error) {
	number := 0
	if len(args) > 1 {
		number, _ = strconv.Atoi(args[1])
	}
	sorted := func(prs []*protocol.PR, err error) (any, error) {
		sort.Slice(prs, func(i, j int) bool { return prs[i].ID < prs[j].ID })
		return prs, err
	}
	switch name {
	case "authored":
		return sorted(client.SearchAuthoredPRs())
	case "requested":
		return sorted(client.SearchReviewRequestedPRs())
	case "reviewed":
		return sorted(client.SearchReviewedByMePRs())
	case "all":
		return sorted(client.FetchAll())
	case "snapshot":
		return client.FetchPullRequestSnapshot(args[0], number)
	case "details":
		return client.FetchPRDetails(args[0], number)
	case "reviewStatus":
		return client.FetchPullRequestReviewStatus(args[0], number)
	case "visibility":
		return client.RepoVisibility(args[0])
	case "approve":
		return "done", client.ApprovePR(args[0], number)
	case "merge":
		return "done", client.MergePR(args[0], number, args[2])
	case "merged":
		return client.ListMergedPullRequestsContext(ctx, args[0])
	case "readiness":
		observation, err := client.FetchPullRequestReadiness(ctx, args[0], number)
		if err != nil {
			return nil, err
		}
		return map[string]any{"observation": observation, "authored": observation.ViewerAuthored}, nil
	case "feedback":
		feedback, threads, err := client.FetchPullRequestFeedback(ctx, args[0], number)
		own := []string{}
		for _, item := range feedback {
			if item.ByViewer {
				own = append(own, item.ID)
			}
		}
		for _, thread := range threads {
			if thread.ByViewer {
				own = append(own, thread.ID)
			}
		}
		return map[string]any{"feedback": feedback, "threads": threads, "own": own}, err
	case "graphql":
		answer, err := client.GraphQL(ctx, args[0], nil)
		return string(answer), err
	case "limit":
		limited, until := client.IsRateLimited(args[0])
		limit := client.GetRateLimit(args[0])
		if limit == nil {
			return []any{limited, nil}, nil
		}
		if limited && !until.Equal(limit.ResetAt) {
			return nil, errors.New("limited until another time than the reset")
		}
		return []any{limited, limit.Resource, limit.Remaining, limit.ResetAt.Unix()}, nil

	case "new":
		made, err := NewClientForHost(ctx, nil, args[0], args[1], args[2])
		if err != nil {
			return nil, err
		}
		return []string{made.baseURL, made.graphQLURL(), made.GitHTTPSAuthorizationHeader()}, nil
	case "hosts":
		hosts, err := parseAuthStatusHosts([]byte(args[0]))
		sort.Slice(hosts, func(i, j int) bool { return hosts[i].Host < hosts[j].Host })
		return hosts, err
	case "apiURL":
		return mapHostToAPIURL(args[0], args[1]), nil
	case "version":
		return parseGHVersionOutput(args[0])
	case "compare":
		return compareVersions(args[0], args[1])
	case "endpoint":
		return spendEndpointOf(args[0]), nil
	case "repo":
		return extractRepoFromURL(args[0]), nil
	case "ci":
		return CIStatusFromMergeableState(args[0]), nil
	case "onlyReads":
		document, err := parser.ParseQuery(&ast.Source{Input: args[0]})
		return err == nil && len(document.Operations) > 0 &&
			!slices.ContainsFunc(document.Operations, func(o *ast.OperationDefinition) bool { return o.Operation != ast.Query }), nil
	case "limiter":
		return paced(args), nil
	}
	return nil, fmt.Errorf("no call %q", name)
}

// paced follows reservations ("r<ms>") and their return ("c<index>@<ms>"), and gives the wait of each reservation.
func paced(steps []string) []string {
	limiter := rate.NewLimiter(1, 3)
	start := time.Unix(1_900_000_000, 0)
	at := func(text string) time.Time {
		ms, _ := strconv.Atoi(text)
		return start.Add(time.Duration(ms) * time.Millisecond)
	}
	var reservations []*rate.Reservation
	waits := []string{}
	for _, step := range steps {
		if when, ok := strings.CutPrefix(step, "r"); ok {
			reservation := limiter.ReserveN(at(when), 1)
			reservations = append(reservations, reservation)
			waits = append(waits, reservation.DelayFrom(at(when)).String())
			continue
		}
		which, when, _ := strings.Cut(step[1:], "@")
		index, _ := strconv.Atoi(which)
		reservations[index].CancelAt(at(when))
	}
	return waits
}
