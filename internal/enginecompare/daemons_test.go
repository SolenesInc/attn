package enginecompare_test

import (
	"bufio"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"net"
	"os"
	"regexp"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// engine is one daemon in a world of its own, on a home that holds the real events and no documents.
type engine struct {
	*testworld.Stack
	t    *testing.T
	home string
}

func requireNoNetwork(t *testing.T) {
	t.Helper()
	conn, err := net.DialTimeout("tcp", "1.1.1.1:443", 5*time.Second)
	if err == nil {
		conn.Close()
		t.Fatal("this process reaches the network: run the comparison where it cannot, such as under unshare --net")
	}
	t.Logf("no network: %v", err)
}

// requireNothingToActOn refuses a home in which a daemon would find anything of the user's to act on.
func requireNothingToActOn(t *testing.T, path string, s source) {
	t.Helper()
	db := open(t, "file:"+path+"?mode=ro")
	defer db.Close()
	count := func(query string, args ...any) (n int) {
		if err := db.QueryRow(query, args...).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	if n := count("SELECT COUNT(*) FROM machines WHERE transport <> 'self'"); n != 0 {
		t.Fatalf("guard: the home knows %d other machines", n)
	}
	for _, table := range []string{"sessions", "phone_pairings", "automation_definitions", "seed_waits", "jobs", "crew_members", "bots", "document_collections"} {
		if count("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?", table) == 0 {
			t.Logf("guard: there is no table %s", table)
			continue
		}
		if n := count("SELECT COUNT(*) FROM " + table); n != 0 {
			t.Fatalf("guard: %s has %d rows before the daemon ran", table, n)
		}
	}
	if n := count("SELECT COUNT(*) FROM bus_consumers WHERE cursor <> ?", s.newest().seq); n != 0 {
		t.Fatalf("guard: %d consumers would take real events for new", n)
	}
	t.Logf("guard: no session, phone, machine, automation, wait, job, bot or document; %d consumers at the head", count("SELECT COUNT(*) FROM bus_consumers"))
}

func startEngine(t *testing.T, work, name, binary string, s source) *engine {
	t.Helper()
	dir, err := os.MkdirTemp(work, name+"-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	testworld.RemoveTempDirsAfterTheDaemon(t)
	world := testworld.PrepareAt(t, dir, binary)
	path := freshHome(t, dir, s)
	requireNothingToActOn(t, path, s)
	e := &engine{Stack: testworld.StackOf(world, binary), t: t, home: path}
	e.Start()
	return e
}

func (e *engine) dial() net.Conn {
	e.t.Helper()
	conn, err := net.Dial("unix", e.Socket)
	if err != nil {
		e.t.Fatal(err)
	}
	if err := conn.SetDeadline(time.Now().Add(fakeagent.HangGuard)); err != nil {
		e.t.Fatal(err)
	}
	return conn
}

func (e *engine) ask(line string) string {
	e.t.Helper()
	conn := e.dial()
	defer conn.Close()
	if _, err := io.WriteString(conn, line+"\n"); err != nil {
		e.t.Fatal(err)
	}
	answer, err := bufio.NewReader(conn).ReadString('\n')
	if err != nil && !errors.Is(err, io.EOF) {
		e.t.Fatalf("an answer: %v", err)
	}
	return answer
}

type answered struct {
	op             string
	request        any
	goRaw, rustRaw string
}

// pair asks both daemons the same and keeps what they said until both have stopped.
type pair struct {
	t       *testing.T
	golang  *engine
	rust    *engine
	answers []answered
}

func (p *pair) keep(op string, request any, goRaw, rustRaw string) {
	p.answers = append(p.answers, answered{op, request, goRaw, rustRaw})
}

func (p *pair) raw(op, line string) any {
	p.t.Helper()
	goRaw, rustRaw := p.golang.ask(line), p.rust.ask(line)
	p.keep(op, line, goRaw, rustRaw)
	return decoded(goRaw)
}

func message(t *testing.T, command string, members map[string]any) string {
	t.Helper()
	all := map[string]any{"cmd": command}
	maps.Copy(all, members)
	raw, err := json.Marshal(all)
	if err != nil {
		t.Fatal(err)
	}
	return string(raw)
}

func (p *pair) ask(command string, members map[string]any) any {
	p.t.Helper()
	return p.raw(command, message(p.t, command, members))
}

func (p *pair) step() {
	p.t.Helper()
	const step = time.Second + 7*time.Nanosecond
	p.golang.Advance(step)
	p.rust.Advance(step)
}

func (p *pair) status(at string) {
	p.t.Helper()
	read := func(e *engine) string {
		e.SyncPeers()
		e.AwaitJobsSettled()
		app := e.App()
		defer app.Close()
		status := testworld.Request(app, protocol.BusStatusGetMessage{Cmd: protocol.CmdBusStatusGet, RequestID: at},
			protocol.EventBusStatusResult, func(m protocol.BusStatusResultMessage) bool { return m.RequestID == at })
		raw, err := json.Marshal(status)
		if err != nil {
			e.t.Fatal(err)
		}
		return string(raw)
	}
	p.keep("bus_status_get", at, read(p.golang), read(p.rust))
}

func (p *pair) enable(consumer string, enabled bool) {
	p.t.Helper()
	set := func(e *engine) string {
		app := e.App()
		defer app.Close()
		result := testworld.Request(app, protocol.BusSetConsumerEnabledMessage{Cmd: protocol.CmdBusSetConsumerEnabled, RequestID: consumer, Consumer: consumer, Enabled: enabled},
			protocol.EventBusSetConsumerEnabledResult, func(m protocol.BusSetConsumerEnabledResultMessage) bool { return m.RequestID == consumer })
		raw, err := json.Marshal(result)
		if err != nil {
			e.t.Fatal(err)
		}
		return string(raw)
	}
	p.keep("bus_set_consumer_enabled", consumer, set(p.golang), set(p.rust))
}

func wireQuery(namespace, name string, q asked) map[string]any {
	query := map[string]any{"namespace": namespace, "collection": name}
	if q.Limit != 0 {
		query["limit"] = q.Limit
	}
	if q.After != "" {
		query["after"] = q.After
	}
	if q.Sort != nil {
		query["sort"] = q.Sort
	}
	var filters []any
	for _, f := range q.Filters {
		filters = append(filters, map[string]any{"field": f.Field, "op": f.Op, "value_json": string(f.Value)})
	}
	if filters != nil {
		query["filters"] = filters
	}
	return query
}

func (p *pair) exercise(name string, c collection) {
	p.t.Helper()
	const namespace = "compare/real"
	at := func(more map[string]any) map[string]any {
		all := map[string]any{"namespace": namespace, "collection": name}
		maps.Copy(all, more)
		return all
	}
	define := func(fields []docstore.FieldSpec) {
		p.ask("doc_define", map[string]any{"schema": at(map[string]any{"fields": append([]docstore.FieldSpec{}, fields...)})})
	}
	put := func(id, body string, expected any) {
		members := at(map[string]any{"id": id, "body": body})
		if expected != nil {
			members["expected_rev"] = expected
		}
		p.ask("doc_put", members)
	}
	remove := func(id string, expected any) {
		members := at(map[string]any{"id": id})
		if expected != nil {
			members["expected_rev"] = expected
		}
		p.ask("doc_delete", members)
	}
	put("early", "{}", nil)
	define(c.fields)
	define(c.fields)
	const perStep = 20
	for n, d := range c.documents {
		if n%perStep == 0 {
			p.step()
		}
		put(d.id, d.body, nil)
	}
	some := c.documents[:min(len(c.documents), 60)]
	for n, d := range some {
		other := some[len(some)-1-n]
		p.step()
		switch n % 5 {
		case 0:
			put(d.id, other.body, 1)
		case 1:
			put(d.id, other.body, 7)
		case 2:
			put(d.id, other.body, 0)
		case 3:
			remove(d.id, nil)
			remove(d.id, nil)
			put(d.id, d.body, 1)
			put(d.id, d.body, 0)
		case 4:
			remove(d.id, 5)
			remove(d.id, 1)
		}
	}
	const single = 300
	for n, d := range c.documents {
		if n < single {
			p.ask("doc_get", at(map[string]any{"id": d.id}))
		}
	}
	for _, query := range singlePages(c) {
		p.ask("doc_query", map[string]any{"query": wireQuery(namespace, name, query)})
		p.ask("doc_count", map[string]any{"query": wireQuery(namespace, name, query)})
	}
	const pages = 12
	for _, sort := range sorts(c) {
		query := asked{Sort: sort, Limit: 1 + len(c.documents)/(pages-2)}
		for range pages {
			answer, _ := p.ask("doc_query", map[string]any{"query": wireQuery(namespace, name, query)}).(map[string]any)
			result, _ := answer["doc_query_result"].(map[string]any)
			documents, _ := result["documents"].([]any)
			if len(documents) == 0 {
				break
			}
			query.After = documents[len(documents)-1].(map[string]any)["id"].(string)
		}
	}
	p.follow(namespace, name, c, put, remove)
	if len(c.fields) > 0 {
		define(c.fields[1:])
		p.ask("doc_query", map[string]any{"query": wireQuery(namespace, name, asked{Filters: []askedFilter{{Field: c.fields[0].Name, Op: "eq", Value: json.RawMessage(`"x"`)}}})})
		define(c.fields)
	}
	p.ask("doc_collections", nil)
}

// follow writes one document at a time under live queries, and reads each delivery before the next write.
func (p *pair) follow(namespace, name string, c collection, put func(string, string, any), remove func(string, any)) {
	p.t.Helper()
	type stream struct {
		request string
		conns   [2]net.Conn
		readers [2]*bufio.Reader
	}
	windows := []asked{
		{Limit: 1000},
		{Sort: &askedSort{Field: docstore.FieldUpdatedAt, Desc: true}, Limit: 5},
		{Sort: &askedSort{Field: docstore.FieldCreatedAt, Desc: true}, Limit: 3},
	}
	var streams []*stream
	read := func(s *stream) {
		var lines [2]string
		for n, reader := range s.readers {
			line, err := reader.ReadString('\n')
			if err != nil && !errors.Is(err, io.EOF) {
				p.t.Fatalf("a delivery to daemon %d of %s: %v", n, s.request, err)
			}
			lines[n] = line
		}
		p.keep("doc_subscribe", s.request, lines[0], lines[1])
	}
	for _, window := range windows {
		s := &stream{request: message(p.t, "doc_subscribe", map[string]any{"query": wireQuery(namespace, name, window), "have": []any{map[string]any{"id": c.documents[len(c.documents)-1].id, "rev": 1}}})}
		for n, e := range []*engine{p.golang, p.rust} {
			s.conns[n] = e.dial()
			defer s.conns[n].Close()
			s.readers[n] = bufio.NewReader(s.conns[n])
			if _, err := io.WriteString(s.conns[n], s.request+"\n"); err != nil {
				p.t.Fatal(err)
			}
		}
		streams = append(streams, s)
		read(s)
	}
	// Every window shows each of these writes, so each write brings one delivery.
	for n := range 8 {
		p.step()
		id := fmt.Sprintf("followed-%d", n/2)
		if n%4 == 3 {
			remove(id, nil)
		} else {
			put(id, "{}", nil)
		}
		for _, s := range streams {
			read(s)
		}
	}
	p.ask("doc_undefine", map[string]any{"namespace": namespace, "collection": name})
	for _, s := range streams {
		read(s)
	}
	p.ask("doc_undefine", map[string]any{"namespace": namespace, "collection": name})
	p.ask("doc_define", map[string]any{"schema": map[string]any{"namespace": namespace, "collection": name, "fields": append([]docstore.FieldSpec{}, c.fields...)}})
	for _, d := range c.documents {
		put(d.id, d.body, nil)
	}
}

func (p *pair) refusals() {
	p.t.Helper()
	const at = `"namespace":"compare/bad","collection":"b"`
	p.raw("doc_define", `{"cmd":"doc_define","schema":{`+at+`,"fields":[{"name":"n","type":"number"}]}}`)
	bodies := []string{"", " ", "[]", "null", "5", `"x"`, "{", "{}x", "{} ", `{"a":1,}`, `{"a":01}`, `{"a":1,"a":2}`,
		strings.Repeat(`{"a":`, 200) + "1" + strings.Repeat("}", 200), "{\"a\":\"\x01\"}",
		`{"n":1e999}`, `{"n":"1e999","m":[1,{"x":-2.5e+400}]}`, `{"n":1.7976931348623157e308}`, `{"n":1e-999}`,
		`{"a":` + strings.Repeat("[", 9999) + strings.Repeat("]", 9999) + "}", `{"a":` + strings.Repeat("[", 10000) + strings.Repeat("]", 10000) + "}"}
	for n, body := range bodies {
		raw, err := json.Marshal(body)
		if err != nil {
			p.t.Fatal(err)
		}
		p.raw("doc_put with an odd body", fmt.Sprintf(`{"cmd":"doc_put",%s,"id":"odd-%d","body":%s}`, at, n, raw))
		p.raw("doc_get", fmt.Sprintf(`{"cmd":"doc_get",%s,"id":"odd-%d"}`, at, n))
	}
	for _, line := range []string{
		`{"cmd":"doc_put",` + at + `,"id":"half","body":"{\"a\":\"\ud800\"}"}`,
		`{"cmd":"doc_get",` + at + `,"id":"half"}`,
		`{"cmd":"doc_put",` + at + `,"id":"bytes","body":"{\"a\":\"` + "\xff\xfe" + `\"}"}`,
		`{"cmd":"doc_get",` + at + `,"id":"bytes"}`,
		`{"cmd":"doc_put",` + at + `,"id":"rev","body":"{}","expected_rev":-1}`,
		`{"cmd":"doc_put",` + at + `,"id":"-bad","body":"{}"}`,
		`{"cmd":"doc_put",` + at + `,"id":"extra","body":"{}","surprise":{"x":[1]}}`,
		`{"cmd":"doc_put","namespace":"BAD","collection":"b","id":"x","body":"{}"}`,
		`{"cmd":"doc_put","namespace":"compare/bad","collection":"no such","id":"x","body":"{}"}`,
		`{"cmd":"doc_put","namespace":"compare/bad","collection":"none","id":"x","body":"{}"}`,
		`{"cmd":"doc_put","namespace":"core/garden","collection":"seeds","id":"x","body":"{}"}`,
		`{"cmd":"doc_get","namespace":" core/garden ","collection":"seeds","id":"x"}`,
		`{"cmd":"doc_delete","namespace":"core/crew","collection":"members","id":"x"}`,
		`{"cmd":"doc_undefine","namespace":"core/garden","collection":"seeds"}`,
		`{"cmd":"doc_define","schema":{"namespace":"core/garden","collection":"mine","fields":[]}}`,
		`{"cmd":"doc_query","query":{"namespace":"core/garden","collection":"seeds"}}`,
		`{"cmd":"doc_count","query":{"namespace":"core/crew","collection":"members"}}`,
		`{"cmd":"doc_subscribe","query":{"namespace":"core/garden","collection":"seeds"}}`,
		`{"cmd":"doc_subscribe","query":{"namespace":"compare/bad","collection":"none"}}`,
		`{"cmd":"doc_subscribe","query":{"namespace":"compare/bad","collection":"b","limit":-1}}`,
		`{"cmd":"doc_query","query":{` + at + `,"filters":[{"field":"n","op":"eq","value_json":""}]}}`,
		`{"cmd":"doc_query","query":{` + at + `,"filters":[{"field":"n","op":"eq","value_json":"1 2"}]}}`,
		`{"cmd":"doc_query","query":{` + at + `,"filters":[{"field":"n","op":"eq"}]}}`,
		`{"cmd":"doc_define","schema":{"namespace":"compare/bad","collection":"c","fields":[{"name":"x y","type":"string"}]}}`,
		`{"cmd":"doc_define","schema":{"namespace":"compare/bad","collection":"c","fields":null}}`,
		`{"cmd":"doc_define","schema":{"namespace":"compare/bad","collection":"c"}}`,
		`{"cmd":"doc_define"}`, `{"cmd":"doc_get"}`, `{"cmd":"doc_query"}`,
		`{"cmd":"doc_put",` + at + `,"id":5,"body":"{}"}`,
		`{"cmd":"doc_get","namespace":["compare/bad"]}`,
		`{"cmd":"doc_collections"}`,
	} {
		p.raw("odd requests", line)
	}
	for _, line := range []string{"{}", "[]", "not json", `{"cmd":5}`} {
		p.raw("no command", line)
	}
	const define = `{"cmd":"doc_define","schema":{"namespace":"compare/nulls","collection":"c","fields":[{"name":"n","type":"number"},{"name":"s","type":"string"}]}}`
	for _, line := range []string{
		define,
		`{"cmd":"doc_put","namespace":"compare/nulls","collection":"c","id":"x","body":"{\"n\":1}","expected_rev":1}`,
		`{"cmd":"doc_get","namespace":"compare/nulls","collection":"c","id":"x"}`,
		`{"cmd":"doc_query","query":{"namespace":"compare/nulls","collection":"c","filters":[{"field":"n","op":"eq","value_json":"1"}],"sort":{"field":"n","desc":true},"search":"x","limit":1}}`,
		`{"cmd":"doc_count","query":{"namespace":"compare/nulls","collection":"c","filters":[{"field":"n","op":"eq","value_json":"1"}]}}`,
		`{"cmd":"doc_subscribe","query":{"namespace":"compare/nulls","collection":"c","sort":{"field":"n","desc":true},"limit":1},"have":[{"id":"x","rev":1}]}`,
		`{"cmd":"doc_delete","namespace":"compare/nulls","collection":"c","id":"x","expected_rev":1}`,
		`{"cmd":"run_command","command":"agent list","args":{},"caller_id":"t","session_id":"s","profile_id":"p","git_environment":{"A":"b"},"only_reads":true}`,
	} {
		request := decoded(line)
		p.raw("doc_define", define)
		p.raw("the request without a null", line)
		withEachNull(request, func() {
			raw, err := json.Marshal(request)
			if err != nil {
				p.t.Fatal(err)
			}
			p.raw("a null in place of a value", string(raw))
		})
	}
	p.raw("a list in place of an object", `{"cmd":"doc_query","query":{`+at+`,"sort":[true,"updated_at"]}}`)
	p.raw("a one-digit hour", `{"cmd":"doc_query","query":{`+at+`,"filters":[{"field":"updated_at","op":"gt","value_json":"\"2026-12-23T1:02:03Z\""}]}}`)
}

// withEachNull puts a null in the place of every value inside the request, one at a time.
func withEachNull(value any, try func()) {
	switch value := value.(type) {
	case map[string]any:
		for _, name := range slices.Sorted(maps.Keys(value)) {
			if name == "cmd" {
				continue
			}
			held := value[name]
			withEachNull(held, try)
			value[name] = nil
			try()
			value[name] = held
		}
	case []any:
		for n, held := range value {
			withEachNull(held, try)
			value[n] = nil
			try()
			value[n] = held
		}
	}
}

// said is what one daemon said and wrote, by which its answers are made comparable with the other's.
type said struct {
	// seqs are the places in the log of the events that the comparison itself caused.
	seqs []int64
	// own counts the events that features of this daemon wrote beside them, and their bytes.
	own map[string][2]int64
	// moments are all the times it gave to documents, in order. The clocks of the two run on by themselves.
	moments map[string]int
	stamps  []string
}

func (e *engine) said(t *testing.T, loaded int64) *said {
	t.Helper()
	db := open(t, "file:"+e.home+"?mode=ro")
	defer db.Close()
	out := &said{own: map[string][2]int64{}}
	out.seqs = rows(t, db, func(r *sql.Rows, seq *int64) error { return r.Scan(seq) },
		"SELECT seq FROM bus_events WHERE subject LIKE 'compare/%' ORDER BY seq")
	type wrote struct {
		name          string
		events, bytes int64
	}
	for _, w := range rows(t, db, func(r *sql.Rows, w *wrote) error { return r.Scan(&w.name, &w.events, &w.bytes) },
		"SELECT name, COUNT(*), SUM(LENGTH(name) + LENGTH(subject) + LENGTH(payload) + LENGTH(source) + LENGTH(created_at)) FROM bus_events WHERE seq > ? AND subject NOT LIKE 'compare/%' GROUP BY name", loaded) {
		out.own[w.name] = [2]int64{w.events, w.bytes}
	}
	return out
}

// answeredByOneOnly are the requests that one of the two refuses, so the times in the other's answer have no match.
var answeredByOneOnly = map[string]bool{"a one-digit hour": true, "a list in place of an object": true}

func isMoment(name string) bool { return name == "created_at" || name == "updated_at" }

func (d *said) collectMoments(value any) {
	switch value := value.(type) {
	case map[string]any:
		for name, member := range value {
			if text, isText := member.(string); isText && isMoment(name) {
				d.stamps = append(d.stamps, text)
			}
			d.collectMoments(member)
		}
	case []any:
		for _, member := range value {
			d.collectMoments(member)
		}
	}
}

func (d *said) orderMoments() {
	slices.Sort(d.stamps)
	d.moments = map[string]int{}
	for n, stamp := range slices.Compact(d.stamps) {
		d.moments[stamp] = n
	}
}

// parserWords are where an answer goes on with what its JSON parser says, each in its own words.
var parserWords = regexp.MustCompile(`(document body is not valid JSON|which is not JSON|unmarshal [a-z_]+): .*`)

func (d *said) comparable(value any) any {
	switch value := value.(type) {
	case map[string]any:
		for name, member := range value {
			text, isText := member.(string)
			number, isNumber := member.(json.Number)
			switch {
			case isNumber && (name == "seq" || name == "as_of_seq"):
				seq, err := number.Int64()
				if err != nil {
					panic(err)
				}
				rank, _ := slices.BinarySearch(d.seqs, seq+1)
				value[name] = fmt.Sprintf("event %d", rank)
				if seq == 0 {
					value[name] = "no event"
				}
			case isText && isMoment(name):
				value[name] = fmt.Sprintf("moment %d", d.moments[text])
			case isText && name == "error":
				value[name] = parserWords.ReplaceAllString(text, "$1: (the parser's words)")
			default:
				value[name] = d.comparable(member)
			}
		}
	case []any:
		for n := range value {
			value[n] = d.comparable(value[n])
		}
	}
	return value
}

// comparableStatus leaves out of a status what only Go's features put there: their consumers, their events, and the
// totals and ages these change.
func (d *said) comparableStatus(raw string) any {
	var status protocol.BusStatusResultMessage
	if err := json.Unmarshal([]byte(raw), &status); err != nil {
		return raw
	}
	const bells = "garden-seed-bells"
	producers := map[string]any{}
	for _, p := range status.Producers {
		own := d.own[p.Name]
		events, size := int64(p.Events)-own[0], int64(p.Bytes)-own[1]
		if events != 0 {
			producers[p.Name] = []any{fmt.Sprint(events), fmt.Sprint(size), p.Surging, p.SurgeWindowSeconds}
		}
	}
	consumers := []any{}
	for _, c := range status.Consumers {
		if c.Name == bells {
			consumers = append(consumers, []any{c.Name, c.Enabled, c.Filter, c.Live, fmt.Sprint(c.Lag > 0), c.HoldsRetentionFloor, c.PinAlarm, c.Stalled, c.OldestUnreadAt != ""})
		}
	}
	health := []any{}
	for _, h := range status.Health {
		if h.Subject == bells || h.Subject == "document.changed" {
			health = append(health, []any{h.Kind, h.Level, h.Subject})
		}
	}
	return map[string]any{"producers": producers, "consumers": consumers, "health": health, "delivering": status.Delivering,
		"earliest": fmt.Sprint(status.Earliest), "oldest_at": status.OldestAt, "success": status.Success,
		"windows": []any{fmt.Sprint(status.BaselineWindowSeconds, status.RecentWindowSeconds, status.PinAlarmSeconds, status.RetentionSeconds, status.SurgeRatePerHour)}}
}

// converted leaves out of a list of collections those that Go's garden and crew declare for themselves.
func converted(answer any) any {
	result, _ := answer.(map[string]any)["doc_collections_result"].(map[string]any)
	listed, _ := result["collections"].([]any)
	if listed != nil {
		result["collections"] = slices.DeleteFunc(listed, func(c any) bool {
			return strings.HasPrefix(c.(map[string]any)["namespace"].(string), "core/")
		})
	}
	return answer
}

func TestBothDaemonsAnswerAlike(t *testing.T) {
	work, rustBinary := setting(t, "ATTN_COMPARE_DIR"), setting(t, "ATTN_COMPARE_ATTN")
	requireNoNetwork(t)
	s := readSource(t)
	p := &pair{t: t, golang: startEngine(t, work, "go", testworld.AttnBinary(t), s), rust: startEngine(t, work, "rust", rustBinary, s)}
	day := p.golang.Now().Truncate(time.Hour).Add(2 * time.Hour)
	for _, e := range []*engine{p.golang, p.rust} {
		e.Advance(day.Sub(e.Now()))
	}
	p.status("before any write")
	for n, c := range s.collections {
		p.exercise(fmt.Sprintf("c%d", n), c)
	}
	p.refusals()
	p.status("after the writes")
	const bells = "garden-seed-bells"
	p.enable(bells, false)
	p.raw("doc_put", `{"cmd":"doc_put","namespace":"compare/bad","collection":"b","id":"while-off","body":"{}"}`)
	p.status("with a consumer switched off")
	p.enable(bells, true)
	p.enable("nobody", true)
	p.status("with the consumer on again")
	p.golang.Stop()
	p.rust.Stop()

	report := newReport(t, work)
	fromGo, fromRust := p.golang.said(t, s.newest().seq), p.rust.said(t, s.newest().seq)
	for _, a := range p.answers {
		if a.op != "bus_status_get" && !answeredByOneOnly[a.op] {
			fromGo.collectMoments(decoded(a.goRaw))
			fromRust.collectMoments(decoded(a.rustRaw))
		}
	}
	fromGo.orderMoments()
	fromRust.orderMoments()
	for _, a := range p.answers {
		if a.op == "bus_status_get" {
			report.compare(a.op, a.request, fromGo.comparableStatus(a.goRaw), fromRust.comparableStatus(a.rustRaw))
			continue
		}
		report.compare(a.op, a.request, converted(fromGo.comparable(decoded(a.goRaw))), converted(fromRust.comparable(decoded(a.rustRaw))))
	}
	report.compareContents(p.golang.home, p.rust.home, "compare/")
	report.finish()
}
