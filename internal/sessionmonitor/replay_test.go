package sessionmonitor

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/transcript"
)

var updateReplayed = flag.Bool("update", false, "rewrite what the replay in rust/attn-session-monitor compares with")

const replayData = "../../rust/attn-session-monitor/testdata/"

// recordedScript is what the monitors of one daemon were told in a wire test, with the steps of its clock.
type recordedScript struct {
	Name  string         `json:"name"`
	Lines []recordedLine `json:"lines"`
}

type recordedLine struct {
	Op      string `json:"op"`
	Monitor int    `json:"m"`
	Args    []any  `json:"a"`
}

// The Rust monitor replays the same evidence in rust/attn-session-monitor/src/replay.rs.
func TestTheMonitorAnswersItsRecordedEvidenceAsPrinted(t *testing.T) {
	delay := SubmitDelay
	SubmitDelay = 0
	t.Cleanup(func() { SubmitDelay = delay })
	recorded, err := os.ReadFile(replayData + "recorded.json")
	if err != nil {
		t.Fatal(err)
	}
	var scripts []recordedScript
	if err := json.Unmarshal(recorded, &scripts); err != nil {
		t.Fatal(err)
	}
	answers := make(map[string]map[string][]any)
	for _, script := range scripts {
		answers[script.Name] = replay(t, script)
	}
	answersAsPrinted(t, "replayed.json", answers)
}

func TestTheMonitorsRulesAnswerAsPrinted(t *testing.T) {
	type answers map[string]string
	decided := func(decision classifyDecision) string {
		return fmt.Sprintf("%s %s %s", []string{"apply", "read", "classify", "skip"}[decision.action], decision.state, decision.reason)
	}
	flags := []bool{false, true}
	stops, phases, keys, markers := answers{}, answers{}, answers{}, answers{}
	for _, yielded := range flags {
		stop := StopClassification{Yielded: yielded}
		for _, reads := range flags {
			for _, classifies := range flags {
				stops[fmt.Sprintf("before %t %t %t", reads, classifies, yielded)] = decided(classifyPreTranscript(reads, classifies, stop))
			}
		}
		for name, err := range map[string]error{"": nil, "none": harness.ErrNoNewAssistantTurn, "failed": errors.New("failed")} {
			for _, text := range []string{"", " \n\t", "Done."} {
				stops[fmt.Sprintf("after %q %q %t", name, text, yielded)] = decided(classifyPostTranscript(text, err, stop))
			}
		}
		for _, verdict := range []string{"idle", "waiting_input", "unknown", "parked", ""} {
			stops[fmt.Sprintf("verdict %q %t", verdict, yielded)] = decided(classifyVerdict(verdict, nil, stop))
		}
		stops[fmt.Sprintf("verdict failed %t", yielded)] = decided(classifyVerdict("idle", errors.New("failed"), stop))
	}
	for _, placement := range []Placement{WhenPromptReady, WhenWorkingOrPromptReady, AtTurnBoundary} {
		for _, state := range []protocol.SessionState{"launching", "working", "pending_approval", "waiting_input", "idle", "unknown", "scheduled", "recoverable", ""} {
			for _, reason := range []string{"", "background_parked", "heartbeat_busy", "folder_trust_question", "classifier_verdict"} {
				if err := allowedForPhase(placement, state, reason); err != nil {
					phases[fmt.Sprintf("%d %q %q", placement, state, reason)] = err.Error()
				}
			}
		}
	}
	for _, source := range []string{"user", "", "agent", "automation", "attach_replay", "pointer", "response"} {
		for _, typed := range []string{"", "x", "\r", "\x1b[M !!", "\x1b[<35;12;20M", "\x1b[<0;32;26M\x1b[<3;32;26m", "\x1b[<35;12", "\x1b[I", "\x1b[O", "\x1b[Ox", "\x1b[<35;12;20Mx", "\x1b[0n"} {
			keys[fmt.Sprintf("%q %q", source, typed)] = strconv.FormatBool(IsComposerKeystroke(source, []byte(typed)))
		}
	}
	for _, text := range []string{"", "Which page?", "Done. <!-- attn:state=idle -->", "Which? <!-- attn:state=waiting_input -->", "<!-- attn:state=idle -->\nMore.", "<!-- attn:state=dreaming -->", "<!-- attn:state=idle --> <!-- attn:state=waiting_input -->"} {
		state, err := ClassifyFromMarker(func(string, ...any) {}, "session", text)
		if err != nil {
			state = err.Error()
		}
		markers[text] = state
	}
	answersAsPrinted(t, "rules.json", map[string]answers{"stops": stops, "phases": phases, "keys": keys, "markers": markers})
}

func answersAsPrinted(t *testing.T, name string, answers any) {
	t.Helper()
	var printed bytes.Buffer
	encoder := json.NewEncoder(&printed)
	encoder.SetEscapeHTML(false)
	encoder.SetIndent("", " ")
	if err := encoder.Encode(answers); err != nil {
		t.Fatal(err)
	}
	if *updateReplayed {
		if err := os.WriteFile(replayData+name, printed.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	stored, err := os.ReadFile(replayData + name)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(stored, printed.Bytes()) {
		t.Errorf("Go answers otherwise than %s says. Run go test ./internal/sessionmonitor -update, then make the Rust agree", name)
	}
}

type replayer struct {
	fakeHost
	root     string
	registry *Registry
	turn     sync.Mutex
	mu       sync.Mutex
	idle     *sync.Cond
	running  int
	watching int
	monitors []*Monitor
	signals  map[string]harness.Signals
	owners   map[string]string
	keys     map[string]time.Time
	queued   map[string][][]any
	starts   []time.Time
	labels   map[int64]string
	answers  map[string][]any
	views    map[*Monitor]map[string]any
	held     map[string][]uint64
}

func replay(t *testing.T, script recordedScript) map[string][]any {
	r := &replayer{fakeHost: *newFakeHost(), root: t.TempDir(), signals: map[string]harness.Signals{}, owners: map[string]string{},
		keys: map[string]time.Time{}, queued: map[string][][]any{}, labels: map[int64]string{}, answers: map[string][]any{}, views: map[*Monitor]map[string]any{}, held: map[string][]uint64{}}
	r.idle = sync.NewCond(&r.mu)
	r.starts = []time.Time{r.clock.Wall()}
	r.registry = NewRegistry(r, r)
	loop := make(chan struct{})
	go func() {
		defer close(loop)
		r.registry.Run()
	}()
	for _, line := range script.Lines {
		if kind, answered := strings.CutPrefix(line.Op, "host."); answered {
			key, answer := kind+" "+line.Args[0].(string), line.Args[1:]
			if kind == "Custody" {
				key, answer = key+" "+answer[0].(string), answer[1:]
			}
			r.queued[key] = append(r.queued[key], answer)
		}
	}
	var watchers []string
	for _, line := range script.Lines {
		r.play(line)
		watchers = append(watchers, strconv.Itoa(r.settle()))
	}
	r.answers["watchers"] = []any{strings.Join(watchers, " ")}
	for _, key := range slices.Sorted(maps.Keys(r.queued)) {
		if left := len(r.queued[key]); left > 0 {
			r.answers["never asked"] = append(r.answers["never asked"], fmt.Sprintf("%s x%d", key, left))
		}
	}
	for _, m := range r.monitors {
		m.StopTranscriptWatchers()
	}
	r.settle()
	close(r.doneCh)
	<-loop
	return r.answers
}

// settle waits for the work that a line started, and for the last read of each watcher that it stopped. It returns how many
// watchers go on.
func (r *replayer) settle() int {
	for {
		watched := r.watched()
		r.mu.Lock()
		for r.running > 0 || r.watching > watched {
			r.idle.Wait()
		}
		r.mu.Unlock()
		r.clock.AwaitIdle(context.Background())
		watched = r.watched()
		r.mu.Lock()
		settled := r.running == 0 && r.watching <= watched && r.polling() >= watched
		r.mu.Unlock()
		if settled {
			return watched
		}
	}
}

// polling counts the armed polls of transcripts. A watcher that ends stops its poll before it says that it is done.
func (r *replayer) polling() int {
	now, cancel := context.WithCancel(context.Background())
	cancel()
	armed, _ := r.clock.AwaitTimer(now, "")
	polls := 0
	for _, timer := range armed {
		if strings.HasPrefix(timer, string(TranscriptPoll)) {
			polls++
		}
	}
	return polls
}

func (r *replayer) watched() int {
	r.mu.Lock()
	monitors := slices.Clone(r.monitors)
	r.mu.Unlock()
	watched := 0
	for _, m := range monitors {
		m.mu.Lock()
		if m.transcriptWatch != nil && !watcherStopped(m.transcriptWatch) {
			watched++
		}
		m.mu.Unlock()
	}
	return watched
}

func (r *replayer) play(line recordedLine) {
	switch {
	case strings.HasPrefix(line.Op, "host."):
	case line.Op == "advance":
		by, err := time.ParseDuration(line.Args[0].(string))
		if err != nil {
			panic(err)
		}
		if by > 0 {
			r.mu.Lock()
			r.starts = append(r.starts, r.clock.Wall().Add(by))
			r.mu.Unlock()
		}
		r.clock.Advance(by)
	case line.Op == "fire":
		r.clock.Fire(stepclock.Name(line.Args[0].(string)))
	case line.Op == "transcript":
		r.write(line.Args[0].(string), line.Args[1].([]any))
		r.clock.Fire(TranscriptPoll)
	case strings.HasPrefix(line.Op, "Registry."):
		r.turn.Lock()
		defer r.turn.Unlock()
		r.call(reflect.ValueOf(r.registry).MethodByName(strings.TrimPrefix(line.Op, "Registry.")), line.Args)
	default:
		r.turn.Lock()
		defer r.turn.Unlock()
		m := r.monitor(line.Monitor)
		if m == nil {
			return
		}
		if line.Op == "SetTerminals" {
			for _, terminal := range line.Args[1].([]any) {
				r.fakeHost.mu.Lock()
				r.viewOwn[harness.TerminalID(terminal.(string))] = line.Args[0].(string)
				r.fakeHost.mu.Unlock()
			}
		}
		if line.Op == "SetEvidence" {
			var evidence Evidence
			r.read(line.Args[0], reflect.ValueOf(&evidence).Elem())
			m.UpdateEvidence(func(*Evidence) bool { return false }, func(e *Evidence) { *e = evidence })
			return
		}
		r.call(reflect.ValueOf(m).MethodByName(line.Op), line.Args)
	}
}

func (r *replayer) monitor(id int) *Monitor {
	r.mu.Lock()
	defer r.mu.Unlock()
	if id < 1 || id > len(r.monitors) {
		return nil
	}
	return r.monitors[id-1]
}

// call gives a method the recorded arguments. It has no recorded context or function, except the launch of a start.
func (r *replayer) call(method reflect.Value, recorded []any) {
	var args []reflect.Value
	for i := range method.Type().NumIn() {
		in := method.Type().In(i)
		switch {
		case in == reflect.TypeFor[context.Context]():
			args = append(args, reflect.ValueOf(context.Background()))
		case in.Kind() == reflect.Func:
			args = append(args, nothing(in))
		default:
			arg := reflect.New(in).Elem()
			r.read(recorded[0], arg)
			recorded = recorded[1:]
			if start, ok := arg.Interface().(Start); ok {
				r.mu.Lock()
				r.signals[string(start.Session)] = start.Policy.Signals
				r.mu.Unlock()
			}
			args = append(args, arg)
		}
	}
	for _, answer := range method.Call(args) {
		if placed, ok := answer.Interface().(Attempt); ok {
			said := ""
			if placed.Err != nil {
				said = placed.Err.Error()
			}
			r.typed(map[string]any{"stage": placed.Stage, "error": r.unrooted(said), "held": placed.Held, "taken as": placed.TakenAs, "uncertain": placed.Uncertain})
		}
	}
}

func (r *replayer) unrooted(text string) string { return strings.ReplaceAll(text, r.root, "$W") }

func (r *replayer) typed(input any) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.answers["input"] = append(r.answers["input"], input)
}

func (r *replayer) Input(_ context.Context, terminal harness.TerminalID, data []byte) error {
	r.typed([]any{terminal, string(data)})
	if answer, ok := r.answer("Input", string(terminal)); ok {
		return recordedError(answer[0])
	}
	return nil
}

func nothing(kind reflect.Type) reflect.Value {
	return reflect.MakeFunc(kind, func([]reflect.Value) []reflect.Value {
		var results []reflect.Value
		for i := range kind.NumOut() {
			results = append(results, reflect.Zero(kind.Out(i)))
		}
		return results
	})
}

func (r *replayer) read(recorded any, into reflect.Value) {
	if recorded == nil {
		return
	}
	if fields, ok := recorded.(map[string]any); ok {
		if id, ok := fields["monitor"]; ok {
			into.Set(reflect.ValueOf(r.monitor(int(id.(float64)))))
			return
		}
	}
	switch into.Interface().(type) {
	case time.Time:
		into.Set(reflect.ValueOf(r.at(recorded.(string))))
		return
	case time.Duration:
		into.SetInt(int64(recorded.(float64)) * int64(time.Millisecond))
		return
	case Delivery:
		into.Set(reflect.ValueOf(r.delivery(recorded.(map[string]any))))
		return
	case protocol.BackgroundTask, sessioncost.Checkpoint, sessioncost.SourceTotals:
		text, _ := json.Marshal(recorded)
		if err := json.Unmarshal([]byte(r.text(string(text))), into.Addr().Interface()); err != nil {
			panic(err)
		}
		return
	}
	switch into.Kind() {
	case reflect.Interface:
		into.Set(reflect.ValueOf(cause(recorded.(map[string]any))))
	case reflect.Func:
		var launch Launch
		r.read(recorded, reflect.ValueOf(&launch).Elem())
		into.Set(reflect.ValueOf(func() Launch { return launch }))
	case reflect.Pointer:
		into.Set(reflect.New(into.Type().Elem()))
		r.read(recorded, into.Elem())
	case reflect.Struct:
		for name, value := range recorded.(map[string]any) {
			if name != "cause" {
				r.read(value, into.FieldByName(name))
			}
		}
	case reflect.Map:
		into.Set(reflect.MakeMap(into.Type()))
		for key, value := range recorded.(map[string]any) {
			entry := reflect.New(into.Type().Elem()).Elem()
			r.read(value, entry)
			into.SetMapIndex(reflect.ValueOf(key).Convert(into.Type().Key()), entry)
		}
	case reflect.Slice:
		if text, ok := recorded.(string); ok {
			into.SetBytes([]byte(text))
			return
		}
		for _, value := range recorded.([]any) {
			entry := reflect.New(into.Type().Elem()).Elem()
			r.read(value, entry)
			into.Set(reflect.Append(into, entry))
		}
	case reflect.String:
		into.SetString(r.text(recorded.(string)))
	case reflect.Bool:
		into.SetBool(recorded.(bool))
	case reflect.Float64:
		into.SetFloat(recorded.(float64))
	default:
		into.Set(reflect.ValueOf(recorded).Convert(into.Type()))
	}
}

func cause(recorded map[string]any) Cause {
	switch recorded["cause"] {
	case "link_turn":
		run, _ := recorded["Run"].(string)
		seq, _ := recorded["Seq"].(float64)
		silent, _ := recorded["Silent"].(bool)
		return LinkTurn{Run: run, Seq: uint64(seq), Silent: silent}
	case "routine_start":
		return RoutineStart{}
	case "startup_recovery":
		return StartupRecovery{}
	case "runtime_lost":
		return RuntimeLost{}
	default:
		return LiveSignal{}
	}
}

func (r *replayer) delivery(recorded map[string]any) Delivery {
	text := func(name string) string { value, _ := recorded[name].(string); return r.text(value) }
	flag := func(name string) bool { value, _ := recorded[name].(bool); return value }
	number := func(name string) int { value, _ := recorded[name].(float64); return int(value) }
	domain, key, _ := strings.Cut(text("ID"), "/")
	delivery := Delivery{ID: NewAttemptID(domain, key), Text: text("Text"), origin: inputOrigin{kind: originMaintenance, source: Maintenance(text("Source"))},
		Turn: harness.TurnUse(number("Turn")), Placement: Placement(number("Placement")), AllowUserComposer: flag("AllowUserComposer"), BypassInitialGate: flag("BypassInitialGate"),
		Compact: flag("Compact"), AfterTurn: flag("AfterTurn"), ExpectedDriverRun: text("ExpectedDriverRun"), ExpectedConversation: text("ExpectedConversation"),
		Pictures: make([]protocol.SessionPlacePicture, number("Pictures"))}
	if flag("User") {
		delivery.origin.kind = originUserConversation
	}
	if text("Voice") == "1" {
		delivery.voice = harness.VoiceUser
	}
	if ring, ok := recorded["Ring"]; ok {
		text, _ := json.Marshal(ring)
		if err := json.Unmarshal(text, &delivery.Ring); err != nil {
			panic(err)
		}
	}
	return delivery
}

func (r *replayer) text(recorded string) string { return strings.ReplaceAll(recorded, "$W", r.root) }

// at reads a time that was recorded as the start of a step of the clock, or by its distance from the call. The distance
// counts from the start of the step here, so that how fast the replay runs reorders no times.
func (r *replayer) at(recorded string) time.Time {
	if recorded == "" {
		return time.Time{}
	}
	now := r.clock.Wall()
	r.mu.Lock()
	defer r.mu.Unlock()
	if step, ok := strings.CutPrefix(recorded, "@"); ok {
		k, err := strconv.Atoi(step)
		if err != nil {
			panic(err)
		}
		return r.starts[min(k, len(r.starts)-1)]
	}
	away := strings.TrimPrefix(recorded, "now")
	if away == "" {
		return now
	}
	by, err := strconv.Atoi(away)
	if err != nil {
		panic(err)
	}
	at := r.starts[len(r.starts)-1].Add(time.Duration(by) * time.Millisecond)
	r.labels[at.UnixNano()] = fmt.Sprintf("@%d%+d", len(r.starts)-1, by)
	return at
}

// step names the step of the clock in which a time was taken, so that the answers hold no time of the run itself.
func (r *replayer) step(at time.Time) string {
	if at.IsZero() {
		return ""
	}
	now := r.clock.Wall()
	r.mu.Lock()
	defer r.mu.Unlock()
	if label, ok := r.labels[at.UnixNano()]; ok {
		return label
	}
	if at.After(now) {
		return fmt.Sprintf("later+%ds", int(at.Sub(r.starts[len(r.starts)-1]).Seconds())/5*5)
	}
	for k, start := range slices.Backward(r.starts) {
		if !at.Before(start) {
			return fmt.Sprintf("@%d", k)
		}
	}
	return "before"
}

var recordedStamp = regexp.MustCompile(`<(now[-+0-9]*|@[0-9]+)>`)

func (r *replayer) write(path string, lines []any) {
	path = r.text(path)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		panic(err)
	}
	file, err := os.OpenFile(path, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644)
	if err != nil {
		panic(err)
	}
	defer file.Close()
	for _, line := range lines {
		dated := recordedStamp.ReplaceAllStringFunc(r.text(line.(string)), func(stamp string) string {
			return r.at(strings.Trim(stamp, "<>")).UTC().Format(time.RFC3339Nano)
		})
		if _, err := file.WriteString(dated + "\n"); err != nil {
			panic(err)
		}
	}
}

func (r *replayer) answer(kind, key string) ([]any, bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	waiting := r.queued[kind+" "+key]
	if len(waiting) == 0 {
		return nil, false
	}
	r.queued[kind+" "+key] = waiting[1:]
	return waiting[0], true
}

func (r *replayer) said(m *Monitor, answer map[string]any) {
	r.mu.Lock()
	defer r.mu.Unlock()
	id := strconv.Itoa(slices.Index(r.monitors, m) + 1)
	r.answers[id] = append(r.answers[id], answer)
}

func (r *replayer) saved(session protocol.SessionID, save map[string]any) {
	r.mu.Lock()
	defer r.mu.Unlock()
	id := "saves of " + string(session)
	r.answers[id] = append(r.answers[id], save)
}

func (r *replayer) SaveRuntime(session protocol.SessionID, last, view View, cost *CostSave) error {
	r.mu.Lock()
	r.held[string(session)+" "+view.Epoch.V] = append(r.held[string(session)+" "+view.Epoch.V], view.Revision.V)
	r.mu.Unlock()
	save := map[string]any{"state": []any{string(last.State.V.State), string(view.State.V.State)}}
	if cost != nil {
		sources := map[string]any{}
		for id, source := range cost.Checkpoint.Sources {
			ledger := source.Ledger
			if ledger == nil {
				ledger = sessioncost.Ledger{}
			}
			sources[strings.ReplaceAll(id, r.root, "$W")] = []any{ledger, len(source.Observations), len(source.Finalized), source.Initialized}
		}
		save["cost"], save["durable"], save["initialized"] = sources, cost.Durable, cost.Checkpoint.Initialized
	}
	r.saved(session, save)
	return nil
}

func (r *replayer) ReleaseSave(session protocol.SessionID, epoch string, revision uint64) func() {
	r.mu.Lock()
	released := 0
	for key, held := range r.held {
		if key == string(session)+" "+epoch || epoch == "" && strings.HasPrefix(key, string(session)+" ") {
			r.held[key] = slices.DeleteFunc(held, func(save uint64) bool { return epoch == "" || save <= revision })
			released += len(held) - len(r.held[key])
		}
	}
	r.mu.Unlock()
	if released > 0 {
		r.saved(session, map[string]any{"released": released})
	}
	return nil
}

func (r *replayer) MovePending(from, to protocol.SessionID, remaining, moved []SavedConversation) error {
	r.saved(from, map[string]any{"moved to": string(to), "remaining": natives(remaining), "moved": natives(moved)})
	return nil
}

func natives(saved []SavedConversation) []any {
	ids := []any{}
	for _, one := range saved {
		ids = append(ids, one.Conversation.NativeID)
	}
	return ids
}

// shown is what a view changed since the monitor's last one.
func (r *replayer) shown(m *Monitor, view map[string]any) map[string]any {
	r.mu.Lock()
	defer r.mu.Unlock()
	changed := map[string]any{}
	for name, value := range view {
		if last, ok := r.views[m][name]; !ok || !reflect.DeepEqual(last, value) {
			changed[name] = value
		}
	}
	r.views[m] = view
	return changed
}

func (r *replayer) Clock() *stepclock.Clock { return r.clock }

// Do runs the resolver only between two calls. A call wakes it before it publishes its own change, so the two could come in
// either order.
func (r *replayer) Do(name string, fn func()) bool {
	r.turn.Lock()
	defer r.turn.Unlock()
	return r.fakeHost.Do(name, fn)
}

func (r *replayer) Go(name string, fn func()) bool {
	if name == "runTranscriptWatcher" {
		return r.start(&r.watching, fn)
	}
	return r.start(&r.running, fn)
}

func (r *replayer) start(count *int, fn func()) bool {
	r.mu.Lock()
	*count++
	r.mu.Unlock()
	go func() {
		defer func() {
			r.mu.Lock()
			*count--
			r.idle.Broadcast()
			r.mu.Unlock()
		}()
		fn()
	}()
	return true
}

func (r *replayer) HomeFor(m *Monitor) Home {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.monitors = append(r.monitors, m)
	return &replayedHome{r, m}
}

func recordedError(recorded any) error {
	if text, ok := recorded.(string); ok {
		return errors.New(text)
	}
	return nil
}

func (r *replayer) Classify(_ context.Context, request ClassifyRequest) (string, error) {
	answer, ok := r.answer("Classify", string(request.Session))
	if !ok {
		return "", errors.New("no verdict was recorded")
	}
	return answer[0].(string), recordedError(answer[1])
}

func (r *replayer) ReadBranch(_ context.Context, directory string) (*attngit.BranchInfo, error) {
	answer, ok := r.answer("ReadBranch", strings.ReplaceAll(directory, r.root, "$W"))
	if !ok || answer[0] == nil {
		return nil, errors.New("no branch was recorded")
	}
	var branch attngit.BranchInfo
	r.read(answer[0], reflect.ValueOf(&branch).Elem())
	return &branch, recordedError(answer[1])
}

func (r *replayer) ReadScreen(_ context.Context, terminal harness.TerminalID) (string, error) {
	answer, ok := r.answer("ReadScreen", string(terminal))
	if !ok {
		return "", errors.New("no screen was recorded")
	}
	return answer[0].(string), recordedError(answer[1])
}

func (r *replayer) PlaceInput(_ context.Context, terminal harness.TerminalID, data []byte, _ time.Duration) error {
	r.typed([]any{terminal, r.unrooted(string(data))})
	if answer, ok := r.answer("PlaceInput", string(terminal)); ok {
		return recordedError(answer[0])
	}
	return nil
}

func (r *replayer) NoteKey(terminal harness.TerminalID, at time.Time) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.keys[string(terminal)] = at
}

func (r *replayer) LastKey(terminal harness.TerminalID) time.Time {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.keys[string(terminal)]
}

func (r *replayer) LocateTranscript(ref harness.ConversationRef) string { return ref.Path }

func (r *replayer) EnqueueTitle(m *Monitor, conversation, source string) error {
	r.said(m, map[string]any{"title from": source, "conversation": conversation})
	if answer, ok := r.answer("EnqueueTitle", conversation); ok {
		return recordedError(answer[1])
	}
	return nil
}

func (r *replayer) RunEnded(m *Monitor, run Run) {
	if run.Tokens == nil {
		run.Tokens = sessioncost.Ledger{}
	}
	r.said(m, map[string]any{"run": string(run.StartedBy), "end": string(run.Ended), "started": r.step(run.StartedAt), "ended": r.step(run.EndedAt),
		"opened turn": run.OpenedTurn, "quiet stop": run.QuietStop, "after stop": string(run.TurnAfterStop), "approvals": run.Approvals, "tokens": run.Tokens})
}

func (r *replayer) Adapter(session harness.SessionID, agent harness.ID) harness.Adapter {
	r.mu.Lock()
	defer r.mu.Unlock()
	return replayedAdapter{agent: string(agent), signals: r.signals[string(session)]}
}

func (r *replayer) Conversation(facts harness.SessionFacts) harness.Conversation {
	return replayedConversation{r, facts.Session}
}

type replayedConversation struct {
	*replayer
	session harness.SessionID
}

func (c replayedConversation) Deliver(_ context.Context, in harness.Input) harness.Custody {
	custody := harness.Custody{Outcome: harness.NotMine}
	if answer, ok := c.answer("Custody", string(c.session)+" "+in.ID); ok {
		custody = harness.Custody{}
		c.read(answer[0], reflect.ValueOf(&custody).Elem())
	}
	return custody
}

func (c replayedConversation) Compact(ctx context.Context, in harness.Input) harness.Custody {
	return c.Deliver(ctx, in)
}

func (replayedConversation) CanCompact() error { return nil }

// replayedAdapter reads a transcript as the harness does. What it leaves out, the monitor does not ask.
type replayedAdapter struct {
	harness.Adapter
	agent   string
	signals harness.Signals
}

func (a replayedAdapter) Facts() harness.AdapterFacts {
	return harness.AdapterFacts{Signals: a.signals}
}

func (a replayedAdapter) Format() transcript.Format {
	return map[string]transcript.Format{"claude": transcript.FormatClaude, "codex": transcript.FormatCodex}[a.agent]
}

func (a replayedAdapter) Watcher() harness.TranscriptWatcher {
	if a.Format() == transcript.FormatNone {
		return nil
	}
	return replayedWatcher{claude: a.agent == "claude"}
}

func (a replayedAdapter) UsageSources(root string) transcript.UsageSourceResolver {
	if a.agent == "claude" {
		return transcript.NewClaudeUsageSourceResolver(root)
	}
	return transcript.NewCodexUsageSourceResolver(root)
}

func (replayedAdapter) LastAssistant(_ context.Context, path string, max int, ask harness.VerdictAsk) (harness.AssistantReply, error) {
	turn, err := transcript.ExtractLastAssistantTurn(path, max)
	if err == nil && turn.UUID != "" && turn.UUID == ask.JudgedTurn {
		return harness.AssistantReply{}, harness.ErrNoNewAssistantTurn
	}
	return harness.AssistantReply{Text: turn.Content, Turn: turn.UUID, At: turn.Timestamp}, err
}

func (replayedAdapter) ShowsFolderTrustQuestion(screen string) bool {
	return strings.Contains(screen, "trust")
}

type replayedWatcher struct{ claude bool }

func (w replayedWatcher) HandleLine(line []byte) harness.WatcherLine {
	if !w.claude {
		abort, ok := transcript.CodexTurnAborted(line)
		return harness.WatcherLine{Aborted: ok && abort.UserHalt, AbortDetail: abort.Reason, AbortAt: abort.At}
	}
	if title, ok := transcript.ClaudeCustomTitle(line); ok {
		return harness.WatcherLine{Title: title}
	}
	abort, ok := transcript.ClaudeTurnAborted(line)
	return harness.WatcherLine{Aborted: ok, AbortDetail: abort.Reason, AbortAt: abort.At}
}

func (w replayedWatcher) DeduplicateAssistantEvents() bool { return !w.claude }

func (w replayedWatcher) QuietSince(last time.Time) time.Time {
	if w.claude {
		return last
	}
	return time.Time{}
}

func (w replayedWatcher) SkipClassification(state protocol.SessionState, _ string, _ time.Time) (bool, string) {
	return !w.claude || state == protocol.SessionStateScheduled || state == protocol.SessionStateWorking, "skipped"
}

type replayedHome struct {
	*replayer
	monitor *Monitor
}

func (h *replayedHome) ResolveConversation(view View) ConversationOutcome {
	native := view.PendingConversation.V.NativeID
	if native == "" {
		return ConversationOutcome{}
	}
	answer, ok := h.answer("ResolveConversation", native)
	if !ok {
		return ConversationOutcome{}
	}
	var outcome ConversationOutcome
	h.read(answer[0], reflect.ValueOf(&outcome).Elem())
	h.said(h.monitor, map[string]any{"conversation": outcome.Conversation, "outcome": string(outcome.Kind)})
	return outcome
}

func (h *replayedHome) ApplyView(view View) (bool, func()) {
	state, turn := view.State.V, view.Turn.V
	costs := map[string]any{}
	for id, source := range view.Cost.Entries {
		costs[strings.ReplaceAll(id, h.root, "$W")] = source
	}
	changed := h.shown(h.monitor, map[string]any{
		"state": string(state.State), "reason": state.Reason, "cause": state.Cause, "since": h.step(state.Since), "quiet": state.Quiet, "silent": state.Silent,
		"touch": state.Touch, "broadcast": state.Broadcast,
		"turn": map[string]any{"opened": h.step(turn.OpenedAt), "settled": h.step(turn.SettledAt), "settled by": string(turn.SettledBy), "snoozed until": h.step(turn.SnoozedUntil),
			"agent": h.step(turn.AgentAt), "requested": h.step(turn.RequestedAt), "capture": h.step(turn.CaptureAt)},
		"auto settle": []any{h.step(view.AutoSettle.V.FiresAt), view.AutoSettle.V.Held, view.AutoSettle.V.DismissArmed},
		"titles":      []any{view.HarnessTitle.V, view.TerminalTitle.V},
		"cost":        costs, "cost known": view.CostInitialized.V,
		"run": view.Run.V, "user run": view.UserRun.V, "user stop": view.UserStop.V, "notification": []any{view.NotificationRun.V, view.NotificationStop.V},
		"overtime": h.step(view.Overtime.V.Since), "request": h.step(view.LastModelRequestAt.V), "judged": h.step(view.JudgedThrough.V), "seen": h.step(view.LastSeen.V),
		"conversation": view.Conversation.V.NativeID, "pending": view.PendingConversation.V.NativeID, "live": view.Live.V,
		"awaiting": view.AwaitingHarness.V, "prompt owed": view.InitialPromptOwed.V, "completion": view.ServerCompletion.V,
		"background": len(view.BackgroundTasks.V), "branch": view.Branch.V.Branch,
	})
	if len(changed) > 0 {
		h.said(h.monitor, changed)
	}
	return true, nil
}
