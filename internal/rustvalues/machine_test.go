package rustvalues

import (
	"bytes"
	"compress/gzip"
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/daemonctl"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/machinehealth"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/statetrace"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/supervise"
)

func TestTheRustDaemonsMachinePackagesAnswerAsGos(t *testing.T) {
	t.Setenv("ATTN_DATA_DIR", t.TempDir())
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}
	must := func(err error) {
		if err != nil {
			t.Fatal(err)
		}
	}

	fieldsOf := func(tables map[string]analytics.Fields) func(string) string {
		return func(event string) string { return classified(tables[event]) }
	}
	ask("analytics.bus_fields", fieldsOf(analytics.BusFields), append(slices.Collect(maps.Keys(analytics.BusFields)), "nobody.names.this")...)
	ask("analytics.app_fields", fieldsOf(analytics.AppFields), append(slices.Collect(maps.Keys(analytics.AppFields)), "")...)
	ask("analytics.sample_fields", fieldsOf(analytics.SampleFields), append(slices.Collect(maps.Keys(analytics.SampleFields)), "")...)
	others := map[string]analytics.Fields{"run": analytics.RunFields, "cli": analytics.CLIFields, "derived": analytics.DerivedFields}
	ask("analytics.other_fields", fieldsOf(others), slices.Collect(maps.Keys(others))...)

	secret := []byte("redaction corpus secret")
	recorded, err := os.ReadFile("../analytics/testdata/payload-shapes.json")
	must(err)
	shapes := read[map[string]json.RawMessage](string(recorded))
	ask("analytics.redact_recorded", func(event string) string {
		payload := shapes[event]
		if bytes.Equal(payload, []byte("null")) {
			payload = nil
		}
		return string(analytics.Redact(payload, analytics.BusFields[event], secret))
	}, slices.Collect(maps.Keys(shapes))...)
	fields := analytics.Fields{"kind": analytics.Safe, "items.kind": analytics.Safe, "id": analytics.ID, "panes.id": analytics.ID, "by": analytics.Actor}
	payloads := []string{
		"", " \n", "null", "true", "[]", "{", "{}", `{} x`, `"bare"`, `"é<&>"`, `[1,"a",["b"]]`,
		`{"path":"/Users/someone/repo","n":3,"ok":true,"none":null}`, `{"kind":"a<b>&\u2028é","path":"/a"}`,
		`{"items":[{"kind":"x","title":"secret"}]}`, `{"kind":{"kind":"nested"}}`, `{"id":"0095c903","title":"x"}`,
		`{"panes":[{"id":"a"},{"id":""}]}`, `{"id":7}`, `{"by":"user"}`, `{"by":"attn"}`, `{"by":"supervisor"}`, `{"by":"member:reviewer"}`, `{"by":""}`,
		`{"by_path":{"/Users/someone/repo":"dirty","0095c903-0123-4029":"idle"},"n":2}`, `{"empty":{},"_a1":1}`, `{"Upper":1}`, `{"1a":1}`, `{"":1}`, `{"a\n":1}`,
		`{"big":12345678901234567890,"e":1E+2,"f":-0.10}`, `{"b":1,"a":2,"b":"twice"}`, `{"kind":"\ud800","x":"\ud83d\ude00"}`,
	}
	ask("analytics.redact", func(payload string) string { return string(analytics.Redact(json.RawMessage(payload), fields, secret)) }, payloads...)
	ask("analytics.redact_deep", func(depth string) string {
		levels, _ := strconv.Atoi(depth)
		nested := strings.Repeat(`{"a":[`, levels/2) + strings.Repeat("]}", levels/2)
		return strconv.Itoa(len(analytics.Redact(json.RawMessage(nested), fields, secret)))
	}, "200", "10002")
	derived := analytics.Derived{
		Session: &analytics.SessionTraits{Harness: "claude", ModelRequested: "opus", Launch: analytics.LaunchCrew},
		Repo:    &analytics.RepoTraits{AgentsMD: true, Remote: true},
	}
	ask("analytics.props", func(payload string) string {
		return string(analytics.Props(json.RawMessage(payload), fields, secret, derived))
	},
		"", "{", "{}", "[1]", `{"kind":"a<b","zed":"x","repo":1}`)
	ask("analytics.hash", func(subject string) string { return analytics.HashSubject(secret, subject) }, "", "user", "é", "0095c903-0123-4029-a5b6-1f2e3d4c5b6a")
	ask("analytics.on_machine", func(machine string) string { return string(analytics.StreamBus.OnMachine(machine)) }, "", "h:abc", "abc", "h:h:x")
	records := []string{
		`{"stream":"bus","seq":1,"name":"a.b","subject":"s","at":"2026-01-02T03:04:05.123456Z","bytes":9,"props":{ "a" : "<&>" , "b":[1, 2]}}`,
		`{"stream":"vent","seq":-2,"name":"é\u2028","at":"2026-01-02T03:04:05Z"}`,
	}
	ask("analytics.batch", func(question string) string {
		var written bytes.Buffer
		build := analytics.Build{Version: "v1", Commit: "c", Channel: "dev", BuildTime: "now", Fingerprint: "f<>", Protocol: "9", Os: "linux", Arch: "amd64", Dirty: true}
		must(analytics.WriteBatch(&written, analytics.Batch{Build: build, Records: read[[]analytics.Record](question)}))
		unzipped, err := gzip.NewReader(&written)
		must(err)
		lines, err := io.ReadAll(unzipped)
		must(err)
		return string(lines)
	}, "[]", "["+strings.Join(records, ",")+"]")
	ask("analytics.refusal", func(question string) string {
		status, body := two(question)
		code, _ := strconv.Atoi(status)
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			w.WriteHeader(code)
			_, _ = io.WriteString(w, body)
		}))
		defer server.Close()
		_, err := analytics.NewIngest(server.URL).Send(context.Background(), "", analytics.Batch{})
		return err.Error()
	}, "500| down \n", `413|{"limit":"batch bytes","value":10,"observed":12}`, `429|{"limit":"records a day","value":10,"observed":12,"retry_after_s":3700,"error":"later"}`,
		`429|{"limit":"records a day","value":1,"observed":2,"retry_after_s":-5}`, `400|{"error":"bad line"}`, `400|{"error":""}`, `400|{"error":3}`, `400|[1]`)

	at := time.Date(2026, 1, 2, 3, 4, 5, 120_000_000, time.UTC)
	observations := []statetrace.Observation{
		{},
		{Source: "hook", Claim: "idle", Outcome: statetrace.OutcomeApplied, Cause: "c", Reason: "r", Detail: "a \"b\"\n\x01é"},
		{Source: "a", Outcome: statetrace.OutcomeVetoed, ObservedAt: at},
		{Source: "a", Outcome: statetrace.OutcomeDiscarded, ObservedAt: at, RecordedAt: at.Add(1500600 * time.Microsecond)},
		{Source: "a", Outcome: statetrace.OutcomeSkipped, ObservedAt: at, RecordedAt: at.Add(-1500600 * time.Microsecond)},
		{Source: "a", Outcome: statetrace.OutcomeObserved, ObservedAt: at, RecordedAt: at.Add(-400 * time.Microsecond)},
	}
	lines := answers{}
	for i, observation := range observations {
		lines[strconv.Itoa(i)] = observation.LogLine("s-1")
	}
	values["statetrace.log_line"] = lines
	ask("statetrace.ring", func(sources string) string {
		ring := statetrace.NewRing(3)
		for i, source := range strings.Split(sources, "") {
			ring.Record(statetrace.Observation{Source: source, RecordedAt: time.Unix(int64(i), 0)})
		}
		var kept []string
		for _, observation := range ring.Snapshot() {
			kept = append(kept, fmt.Sprintf("%s x%d at %d", observation.Source, observation.Repeats, observation.RecordedAt.Unix()))
		}
		return strings.Join(kept, ", ")
	}, "a", "aaa", "abab", "abcde", "abccccb", "abcdefgh")

	vitals := func(system string, cores int, busy float64, available, free int, pressure string) string {
		return fmt.Sprintf(`{"capacity":{"cores":%d,"memory":64000000000,"os":%q,"arch":"arm64"},"cpu_busy_cores":%g,"cpu_window_ms":250,"load1":1,"memory_available":%d,"pressure":%s,"disks":[{"path":"/data","folders":[],"free":%d,"total":500000000000}]}`,
			cores, system, busy, available, pressure, free)
	}
	const gb = 1_000_000_000
	ask("machinehealth.of", func(question string) string {
		health, reason := machinehealth.Of(read[protocol.MachineVitals](question))
		return string(health) + "|" + reason
	},
		vitals("linux", 24, 0.4, 43*gb, 400*gb, `{"cpu":0,"memory":0,"io":0}`), vitals("linux", 24, 22.1, 30*gb, 400*gb, `{"cpu":0,"memory":0.4,"io":1.2}`),
		vitals("linux", 10, 8, 30*gb, 400*gb, `{}`), vitals("linux", 10, 7.99, 30*gb, 400*gb, `{}`), vitals("linux", 0, 0, 30*gb, 400*gb, `{}`),
		vitals("linux", 24, 23, 2.5*gb, 400*gb, `{"memory":31,"io":2}`), vitals("linux", 24, 3, 40*gb, 400*gb, `{"memory":0,"io":55.55}`),
		vitals("linux", 24, 3, 40*gb, 400*gb, `{"memory":5,"io":20}`), vitals("linux", 24, 3, 40*gb, 400*gb, `{"memory":4.99,"io":19.99}`),
		vitals("linux", 24, 1, 1.1*gb, 400*gb, `{"memory":0.5}`), vitals("linux", 24, 1, 3.2*gb, 400*gb, `{}`), vitals("linux", 24, 1, 40*gb, 3*gb, `{}`),
		vitals("linux", 24, 1, 40*gb, 10*gb, `{}`), vitals("linux", 24, 1, 40*gb, 10*gb-1, `{}`),
		vitals("darwin", 10, 1.6, 0.3*gb, 200*gb, `{"memory_level":"normal"}`), vitals("darwin", 10, 2, 0.3*gb, 200*gb, `{"memory_level":"warn"}`),
		vitals("darwin", 10, 9.8, 0.1*gb, 200*gb, `{"memory_level":"critical"}`), vitals("darwin", 10, 8.5, 6*gb, 200*gb, `{"memory_level":"normal"}`))
	described := func(disks string) string {
		return `{"Capacity":{"Cores":4,"Memory":8},"BusyCores":3.5,"Load1":0.5,"MemoryAvailable":7,"Pressure":{"CPU":1.5,"IO":0,"MemoryLevel":"warn"},"Disks":` + disks + "}"
	}
	ask("machinevitals.described", func(question string) string {
		var asked struct {
			Machine json.RawMessage
			Folders []string
		}
		must(json.Unmarshal([]byte(question), &asked))
		t.Setenv(machinevitals.EnvVitals, string(asked.Machine))
		read, err := machinevitals.New(stepclock.New()).Read(context.Background(), asked.Folders, true)
		must(err)
		answer := fmt.Sprint(read.Capacity.Cores, read.Capacity.Memory, read.BusyCores, read.Load1, read.MemoryAvailable, *read.Pressure.CPU, read.Pressure.Memory == nil, *read.Pressure.IO, " ", read.Pressure.MemoryLevel)
		for _, disk := range read.Disks {
			answer += fmt.Sprintf(" %s=%s:%d/%d", disk.Path, strings.Join(disk.Folders, "+"), disk.Free, disk.Total)
		}
		return answer
	},
		`{"Machine":`+described("null")+`,"Folders":["/a"]}`,
		`{"Machine":`+described(`[{"Path":"/","Folders":["/etc"],"Free":1,"Total":2},{"Path":"/home/me","Free":3,"Total":4},{"Path":"/home"}]`)+`,"Folders":["/etc","/home/me","/home/me/x","/home/mean","/homes","relative",""]}`)

	entries := t.TempDir()
	ask("procreap.entry", func(question string) string {
		path := filepath.Join(entries, "made", "e.json")
		must(procreap.WriteEntry(path, read[procreap.Entry](question)))
		written, err := os.ReadFile(path)
		must(err)
		return string(written)
	},
		`{"version":1,"id":"a<b>","pid":7,"pgid":-3,"command":["/bin/sh","-c","echo \"é\""],"process_start_time":"12.5","started_at":"2026-01-02T03:04:05Z"}`, `{"command":[]}`)
	ask("procreap.read", func(question string) string {
		path := filepath.Join(entries, "read.json")
		must(os.WriteFile(path, []byte(question), 0o600))
		entry, err := procreap.ReadEntry(path)
		return strings.ReplaceAll(or(jsonOf(entry), err), path, "PATH")
	}, `{"version":1,"id":"a","pid":7,"pgid":8,"command":["x","y"],"process_start_time":"s","started_at":"t"}`, `{"version":1,"id":null,"pid":null,"command":[],"started_at":null,"other":[1]}`, `{}`, `{"version":2}`)

	ask("supervise.exit", func(script string) string {
		process, err := supervise.StartCommand(exec.Command("/bin/sh", "-c", script), io.Discard)
		must(err)
		exit := process.Wait()
		code := "none"
		if exit.ExitCode != nil {
			code = strconv.Itoa(*exit.ExitCode)
		}
		return strings.Join([]string{code, exit.Signal, exit.Error, exit.String()}, "|")
	}, "exit 0", "exit 3", "kill -TERM $$", "kill -KILL $$", "kill -HUP $$", "kill -INT $$", "kill -PIPE $$", "kill -ALRM $$", "kill -USR1 $$", "kill -USR2 $$")
	ask("supervise.start_error", func(program string) string {
		_, err := supervise.StartCommand(exec.Command(program), io.Discard)
		return err.Error()
	}, "attn-no-such-program", "/no/such/program")
	three := 3
	exits := []supervise.Exit{{}, {ExitCode: &three}, {Signal: "killed", ExitCode: &three}, {Error: " boom ", Signal: "killed"}, {At: at, Error: "boom"}, {At: at}}
	shown := answers{}
	for i, exit := range exits {
		shown[strconv.Itoa(i)] = exit.String()
	}
	values["supervise.exit_text"] = shown

	ask("jobs.diagnostic", func(question string) string {
		unit, count := two(question)
		times, _ := strconv.Atoi(count)
		diagnostic := jobs.DiagnosticOutput(jobs.WithDiagnostic(errors.New("x"), strings.Repeat(unit, times)))
		if len(diagnostic) <= 64 {
			return diagnostic
		}
		return fmt.Sprintf("%d %s", len(diagnostic), analytics.HashSubject(secret, diagnostic))
	}, " |9", " a b |1", "a|16384", "a|16385", "é|9000", "aé|9000", "😀|5000", "a😀|5000", "ab😀|5000", "abc😀|5000")

	ask("daemonctl.birth_env", func(question string) string {
		return strings.Join(daemonctl.BirthEnv(strings.Split(question, "|")), "|")
	}, "PATH=/bin|HOME=/h|FOO=1|XDG_CONFIG_HOME=/c|XDG_DATA_DIRS=/d|XDG_RUNTIME_DIR=/r|XDG_SESSION_ID=3|LC_ALL=C|LC_=x|LANG=en|LANGUAGE=en|DISPLAY=:0|XAUTHORITY=/x|WAYLAND_DISPLAY=w",
		"ATTN_DATA_DIR=/d|ATTN_SESSION_ID=s|ATTN_DAEMON_READY_FD=3|ATTN_HARNESS_WS_LISTENER_FD=4|ATTN_HARNESS_LIFELINE_FD=5|ATTN_HOME_UNIT=1|ATTN_INSTANCE=i|ATTN_WS_PORT=9",
		"PATH=1|PATH=2|PATH|HOME=a=b||=x|USER=")
	ask("daemonctl.home_unit", func(question string) string {
		executable, env := two(question)
		return daemonctl.HomeUnitText(executable, strings.Split(env, ";"))
	}, "/opt/attn|PATH=/a:/b;DISPLAY=:0;HOME=/h", `/o p/"a"\%$|ATTN_X=50% $HOME "q" \ é;FOO=1`)
	notes := filepath.Join(t.TempDir(), "attn.pid")
	ask("daemonctl.stop_note", func(question string) string {
		pid, reason := two(question)
		number, _ := strconv.Atoi(pid)
		must(daemonctl.WriteStopNote(notes, number, reason))
		written, err := os.ReadFile(filepath.Join(filepath.Dir(notes), "daemon-stop.json"))
		must(err)
		return string(written)
	}, "12|stop", "0|a <b> & \"c\"\n")
	ask("daemonctl.read_stop_note", func(question string) string {
		must(os.WriteFile(filepath.Join(filepath.Dir(notes), "daemon-stop.json"), []byte(question), 0o600))
		note, err := daemonctl.ReadStopNote(notes)
		must(err)
		return fmt.Sprintf("%d|%s", note.PID, note.Reason)
	}, `{"pid":3,"reason":"update"}`, "{}", `{"pid":null,"reason":"x"}`)

	loads := []string{"!" + strings.Repeat("timeline of a chat ", 40), "+one more line of the timeline of a chat", "+", "!fresh again", "+é again"}
	ask("courier.stream", func(question string) string { return carried(t, strings.Split(question, "|")) }, strings.Join(loads, "|"))
	ask("courier.whole", func(load string) string { return hex.EncodeToString(courier.Deflate([]byte(load))) }, "", "a", strings.Repeat("abc", 100))

	Matches(t, "../../rust/attn-machine/testdata/values.json", values)
}

func classified(fields analytics.Fields) string {
	names := map[analytics.Field]string{analytics.Safe: "Safe", analytics.ID: "Id", analytics.Actor: "Actor"}
	var all []string
	for path, field := range fields {
		all = append(all, path+" "+names[field])
	}
	slices.Sort(all)
	return strings.Join(all, ", ")
}

type untilTheEnd struct{ ctx context.Context }

func (l untilTheEnd) Context() context.Context { return l.ctx }

func (l untilTheEnd) Go(_ string, work func()) bool {
	go work()
	return true
}

func carried(t *testing.T, loads []string) string {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	messages := make(chan string, len(loads))
	screen := courier.Screen{Send: func(message courier.Message) {
		messages <- fmt.Sprintf("%d %t %x", message.N, message.Fresh, message.Deflated)
	}, End: func(string) {}, Lost: func(string) {}}
	next := 0
	source := func(ctx context.Context) ([]byte, bool, error) {
		if next == len(loads) {
			<-ctx.Done()
			return nil, false, ctx.Err()
		}
		load := loads[next]
		next++
		return []byte(load[1:]), load[0] == '!', nil
	}
	open := func(context.Context) (courier.Source, error) { return source, nil }
	if _, err := courier.New(untilTheEnd{ctx}, stepclock.New()).Carry("id", nil, screen, open); err != nil {
		t.Fatal(err)
	}
	var sent []string
	for range loads {
		sent = append(sent, <-messages)
	}
	return strings.Join(sent, "|")
}
