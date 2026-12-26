package switchpractice

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"time"

	"nhooyr.io/websocket"
	"nhooyr.io/websocket/wsjson"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	original = "original"
	outcomes = "outcomes"
	port     = "18997"
	insideAt = "ATTN_SWITCH_PRACTICE_INSIDE"
	// A daemon that still writes after this long writes for as long as it runs.
	settleLimit = 90 * time.Second
	settled     = 5 * time.Second
)

// New makes the private folder and the copy in it.
func New(ctx context.Context, from, to string) (Copied, error) {
	for at := filepath.Dir(to); ; at = filepath.Dir(at) {
		if _, err := os.Lstat(filepath.Join(at, ".git")); err == nil {
			return Copied{}, fmt.Errorf("%s is in a repository", to)
		}
		if at == filepath.Dir(at) {
			break
		}
	}
	if err := os.MkdirAll(filepath.Dir(to), 0o700); err != nil {
		return Copied{}, err
	}
	if err := os.Mkdir(to, 0o700); err != nil {
		return Copied{}, err
	}
	if err := os.WriteFile(filepath.Join(to, "CACHEDIR.TAG"), []byte("Signature: 8a477f597d28d172789f06886806bc55\n"), 0o600); err != nil {
		return Copied{}, err
	}
	copied, err := Copy(ctx, from, filepath.Join(to, original))
	if err != nil {
		return copied, errors.Join(err, os.RemoveAll(to))
	}
	return copied, nil
}

func Delete(folder string) error {
	if _, err := os.Stat(filepath.Join(folder, "CACHEDIR.TAG")); err != nil {
		return fmt.Errorf("%s holds no copy: %w", folder, err)
	}
	return os.RemoveAll(folder)
}

// Run practises in a sandbox of the system and prints what Inside reports.
func Run(folder, goes, rust string) error {
	folder, err := filepath.EvalSymlinks(folder)
	if err != nil {
		return err
	}
	programs := filepath.Join(folder, "programs")
	for name, from := range map[string]string{"go": goes, "rust": rust} {
		if err := os.RemoveAll(filepath.Join(programs, name)); err != nil {
			return err
		}
		for _, program := range []string{"attn", "attnd"} {
			if err := copyFile(filepath.Join(from, program), filepath.Join(programs, name, program), 0o700); err != nil {
				return err
			}
		}
	}
	self, err := os.Executable()
	if err != nil {
		return err
	}
	if err := copyFile(self, filepath.Join(programs, "switch-practice"), 0o700); err != nil {
		return err
	}
	outside, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return err
	}
	defer outside.Close()
	run := sandboxed(folder, filepath.Join(programs, "switch-practice"), []string{
		insideAt + "=" + folder, "HOME=" + filepath.Join(folder, "home"), "TMPDIR=" + filepath.Join(folder, "tmp"),
		"PATH=" + filepath.Join(programs, "go"), "OUTSIDE=" + outside.Addr().String(), "SHELL=" + os.Getenv("SHELL"),
	})
	for _, name := range []string{"home", "tmp"} {
		if err := os.MkdirAll(filepath.Join(folder, name), 0o700); err != nil {
			return err
		}
	}
	run.Stdout, run.Stderr = os.Stdout, os.Stderr
	return run.Run()
}

func copyFile(from, to string, mode os.FileMode) error {
	in, err := os.Open(from)
	if err != nil {
		return err
	}
	defer in.Close()
	if err := os.MkdirAll(filepath.Dir(to), 0o700); err != nil {
		return err
	}
	out, err := os.OpenFile(to, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, mode)
	if err != nil {
		return err
	}
	_, err = io.Copy(out, in)
	return errors.Join(err, out.Close())
}

// Inside runs in the sandbox. It proves the limits first, and does not start a daemon where one does not hold.
func Inside(out io.Writer) error {
	folder := os.Getenv(insideAt)
	if folder == "" {
		return errors.New("only a run starts this")
	}
	if err := proveLimits(out); err != nil {
		return err
	}
	faults := 0
	for _, killed := range []bool{false, true} {
		usual, usualAnswers, err := walk(io.Discard, folder, killed, "go", "go", "go", "go")
		if err != nil {
			return fmt.Errorf("walk between Go daemons: %w", err)
		}
		found, answers, err := walk(out, folder, killed, "go", "rust", "go", "rust")
		if err != nil {
			return fmt.Errorf("walk to Rust and back: %w", err)
		}
		// The walk counts as a whole, because the same work can fall into one start or into the next.
		rows, usualRows := total(found), total(usual)
		for _, change := range slices.Sorted(maps.Keys(rows)) {
			if rows[change] > usualRows[change] {
				faults++
				fmt.Fprintf(out, "FAULT the switch changed %d rows of %s, and Go alone %d\n", rows[change], change, usualRows[change])
			}
		}
		for _, change := range slices.Sorted(maps.Keys(usualRows)) {
			if rows[change] < usualRows[change] {
				faults++
				fmt.Fprintf(out, "FAULT Go alone changed %d rows of %s, and the switch %d\n", usualRows[change], change, rows[change])
			}
		}
		for n, step := range answers {
			if n == 0 {
				continue
			}
			for _, command := range slices.Sorted(maps.Keys(step)) {
				found := differences(usualAnswers[n][command], step[command])
				if len(found) > 0 {
					faults++
					fmt.Fprintf(out, "FAULT start %d: attn %s answers otherwise than Go\n", n, command)
				}
				for _, field := range slices.Sorted(maps.Keys(found)) {
					fmt.Fprintf(out, "  %d times %s\n", found[field], field)
				}
			}
		}
		fmt.Fprintf(out, "Go, Rust, Go, Rust, killed %t: done\n", killed)
	}
	if faults > 0 {
		return fmt.Errorf("%d faults", faults)
	}
	fmt.Fprintln(out, "PASS")
	return nil
}

// notTheSwitch names the changes whose number of rows says nothing about the switch, each with the reason.
var notTheSwitch = map[string]string{
	"home.db bus_events +":              "each start and end of a job is an event, so the moment of a stop decides how many there are",
	"home.db analytics_outbox +":        "attn records events there",
	"home.db analytics_builds +":        "each build has one row, and only the switch runs two",
	"home.db analytics_outbox -":        "attn deletes records by their age, so a later walk deletes more",
	"machine.db worktrees.sweep_reason": "each daemon stores its own words for the error that the sandbox has no git",
}

// total counts the changed rows of a walk. It leaves out what a job notes about its own runs, which depends on the moment
// at which a daemon stops. What the job did shows in other tables, and a job that is lost or added counts.
func total(steps []map[string][]string) map[string]int {
	out := map[string]int{}
	for _, step := range steps {
		for change, rows := range step {
			if notTheSwitch[change] == "" && !strings.HasPrefix(change, "home.db jobs.") {
				out[change] += len(rows)
			}
		}
	}
	return out
}

func proveLimits(out io.Writer) error {
	for name, address := range map[string]string{"the internet": "1.1.1.1:443", "another program on this machine": os.Getenv("OUTSIDE")} {
		conn, err := net.DialTimeout("tcp", address, 3*time.Second)
		if err == nil {
			conn.Close()
			return fmt.Errorf("the sandbox reaches %s", name)
		}
	}
	for _, program := range []string{"/bin/sh", "/usr/bin/env", "/usr/bin/ssh", "/usr/bin/git"} {
		if err := exec.Command(program, "-c", "true").Run(); err == nil || errors.As(err, new(*exec.ExitError)) {
			return fmt.Errorf("the sandbox starts %s", program)
		}
	}
	account, err := accountHome()
	if err != nil {
		return err
	}
	if _, err := os.ReadDir(filepath.Join(account, ".attn")); err == nil {
		return errors.New("the sandbox reads the account's own attn")
	}
	probe := filepath.Join(account, ".attn-switch-practice-probe")
	if err := os.WriteFile(probe, nil, 0o600); err == nil {
		return errors.Join(errors.New("the sandbox writes to the account's home folder"), os.Remove(probe))
	}
	fmt.Fprintln(out, "limits hold: no network, no other program of this machine, no shell, ssh, git or agent, no ~/.attn, no write to the home folder")
	return nil
}

type practised struct {
	data, log string
}

// walk opens a fresh copy with each build in turn. It returns what each start changed and what the build then answered.
func walk(out io.Writer, folder string, killed bool, builds ...string) (steps []map[string][]string, answers []map[string][]any, err error) {
	// The path is short because a socket's path has room for about 100 bytes.
	h := practised{data: filepath.Join(folder, "d"), log: filepath.Join(folder, outcomes)}
	if err := errors.Join(os.RemoveAll(h.data), os.MkdirAll(h.data, 0o700), os.MkdirAll(h.log, 0o700)); err != nil {
		return nil, nil, err
	}
	defer func() {
		if err != nil {
			h.endLeftOver(filepath.Join(folder, "programs"))
		}
	}()
	if err := os.CopyFS(h.data, os.DirFS(filepath.Join(folder, original))); err != nil {
		return nil, nil, withoutPath(err)
	}
	if err := h.prepare(); err != nil {
		return nil, nil, err
	}
	before, err := Read(h.data, Hashed)
	if err != nil {
		return nil, nil, err
	}
	for n, build := range builds {
		if err := h.sameWork(); err != nil {
			return nil, nil, err
		}
		began := time.Now()
		programs := filepath.Join(folder, "programs", build)
		if err := h.ensure(programs); err != nil {
			return nil, nil, fmt.Errorf("start %d, %s: %w", n, build, err)
		}
		if killed {
			if err := h.stop(syscall.SIGKILL); err != nil {
				return nil, nil, err
			}
			if err := h.ensure(programs); err != nil {
				return nil, nil, fmt.Errorf("start %d, %s, after a kill: %w", n, build, err)
			}
		}
		answered := time.Since(began)
		if err := h.requireProgram(programs); err != nil {
			return nil, nil, fmt.Errorf("start %d, %s: %w", n, build, err)
		}
		quiet := h.settle()
		answer, failed := h.answers(programs)
		answers = append(answers, answer)
		if err := h.stop(syscall.SIGTERM); err != nil {
			return nil, nil, err
		}
		after, err := Read(h.data, Hashed)
		if err != nil {
			return nil, nil, err
		}
		changes := before.Changes(after)
		steps = append(steps, changes)
		rows := 0
		for _, found := range changes {
			rows += len(found)
		}
		fmt.Fprintf(out, "start %d, %s: answered after %d ms, quiet %t, %d changes in %d columns and tables, %d of %d commands failed %q, %d panics\n",
			n, build, answered.Milliseconds(), quiet, rows, len(changes), len(failed), len(answer), failed, h.panics())
		for _, kind := range []string{"automation show", "module show", appState} {
			fmt.Fprintf(out, "  %s: read %d of %d\n", kind, readOf(answer[kind]), len(answer[kind])/2)
		}
		if panics := h.panics(); panics > 0 {
			return nil, nil, fmt.Errorf("start %d, %s: %d panics", n, build, panics)
		}
		before = after
	}
	return steps, answers, nil
}

// endLeftOver ends the daemon of a walk that failed, which outlives the sandbox on a Mac.
func (h practised) endLeftOver(programs string) {
	pid, err := h.pid()
	if err != nil {
		return
	}
	if program, err := ProgramOf(pid); err == nil && strings.HasPrefix(program, programs+"/") {
		_ = h.stop(syscall.SIGKILL)
	}
}

// prepare gives each Notebook an empty folder in the copy, because the real ones belong to the user, and keeps an answered
// ask from reaching the 24 hours, after which attn forgets it, in one walk and not in the other.
func (h practised) prepare() error {
	db, err := sql.Open("sqlite3", "file:"+filepath.Join(h.data, "home.db"))
	if err != nil {
		return err
	}
	defer db.Close()
	ids, err := columnOf(db, "SELECT id FROM notebook_folders")
	if err != nil {
		return err
	}
	for n, id := range ids {
		root := filepath.Join(h.data, "notebooks", strconv.Itoa(n))
		if err := os.MkdirAll(root, 0o700); err != nil {
			return err
		}
		if _, err := db.Exec("UPDATE notebook_folders SET root_path = ? WHERE id = ?", root, id); err != nil {
			return err
		}
	}
	now := practiceBegan.UTC()
	_, err = db.Exec("UPDATE asks SET answered_at = ? WHERE answered_at > ?",
		now.Add(-time.Hour).Format(docstore.TimeFormat), now.Add(-26*time.Hour).Format(docstore.TimeFormat))
	return err
}

// sameWork makes every queued job due and no automation, so that the hour at which a walk runs decides nothing.
func (h practised) sameWork() error {
	db, err := sql.Open("sqlite3", "file:"+filepath.Join(h.data, "home.db"))
	if err != nil {
		return err
	}
	defer db.Close()
	now := time.Now().UTC()
	_, schedules := db.Exec("UPDATE automation_provider_cursors SET observed_at = ? WHERE provider = 'schedule'",
		now.AddDate(0, 0, 1).Format(docstore.TimeFormat))
	_, jobs := db.Exec("UPDATE jobs SET scheduled_at = ? WHERE state = 'queued'", now.Add(-time.Minute).Format(docstore.TimeFormat))
	return errors.Join(schedules, jobs)
}

// env makes an empty desktop go at once, because 30 seconds end in one start or in the next.
func (h practised) env() []string {
	return append(os.Environ(), "ATTN_EMPTY_DESKTOP_GRACE=1ms",
		"ATTN_DATA_DIR="+h.data, "ATTN_WS_PORT="+port, "ATTN_GITHUB_POLLING=off")
}

func (h practised) ensure(programs string) error {
	log, err := os.OpenFile(filepath.Join(h.log, "ensure.log"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o600)
	if err != nil {
		return err
	}
	defer log.Close()
	start := exec.Command(filepath.Join(programs, "attnd"), "daemon", "ensure")
	start.Env, start.Stdout, start.Stderr = h.env(), log, log
	if err := start.Run(); err != nil {
		return fmt.Errorf("the daemon did not start: %w. Why is in %s, which can quote the data", err, log.Name())
	}
	return nil
}

func (h practised) pid() (int, error) {
	raw, err := os.ReadFile(filepath.Join(h.data, "attn.pid"))
	if err != nil {
		return 0, err
	}
	return strconv.Atoi(strings.TrimSpace(string(raw)))
}

func (h practised) requireProgram(programs string) error {
	pid, err := h.pid()
	if err != nil {
		return err
	}
	runs, err := ProgramOf(pid)
	if err != nil {
		return err
	}
	if want := filepath.Join(programs, "attnd"); runs != want {
		return fmt.Errorf("the daemon runs %s, want %s", runs, want)
	}
	return nil
}

// panics counts the panics of either language in the logs, which stay unread because they can quote the data.
func (h practised) panics() int {
	found := 0
	for _, path := range []string{filepath.Join(h.data, "daemon.log"), filepath.Join(h.log, "ensure.log")} {
		if raw, err := os.ReadFile(path); err == nil {
			found += strings.Count(string(raw), "panicked at") + strings.Count(string(raw), "panic: ")
		}
	}
	return found
}

func (h practised) stop(signal syscall.Signal) error {
	pid, err := h.pid()
	if err != nil {
		return err
	}
	if err := syscall.Kill(pid, signal); err != nil {
		return fmt.Errorf("the daemon is gone: %w", err)
	}
	for began := time.Now(); time.Since(began) < settleLimit; time.Sleep(20 * time.Millisecond) {
		// The daemon's parent has ended, so it is a child of this process where that is the first of the sandbox.
		_, _ = syscall.Wait4(pid, nil, syscall.WNOHANG, nil)
		if syscall.Kill(pid, 0) != nil {
			return nil
		}
	}
	return errors.New("the daemon does not end")
}

func (h practised) settle() bool {
	quiet := time.Now()
	last := h.written()
	for began := time.Now(); time.Since(began) < settleLimit; time.Sleep(250 * time.Millisecond) {
		if now := h.written(); now != last {
			last, quiet = now, time.Now()
		}
		if time.Since(quiet) > settled {
			return true
		}
	}
	return false
}

func (h practised) written() string {
	var out strings.Builder
	for _, name := range Databases {
		for _, end := range []string{"", "-wal"} {
			if info, err := os.Stat(filepath.Join(h.data, name+end)); err == nil {
				fmt.Fprint(&out, info.Size(), info.ModTime().UnixNano(), " ")
			}
		}
	}
	return out.String()
}

var (
	profileReads = [][]string{
		{"automation", "list", "--json"}, {"crew", "list", "--json"}, {"seed", "ready", "--json"},
		{"seed", "search", "a", "--limit", "100", "--json"}, {"settings", "list", "--json"}, {"session", "list", "--json"},
		{"delegate", "roles", "--json"}, {"module", "ls", "--json"},
	}
	homeReads = [][]string{
		{"list", "--json"}, {"enrollment", "status"}, {"conversation", "list", "--json"}, {"activity", "--json"},
	}
)

// appState is what the app gets when it opens a profile, with the layouts of its desktops.
const appState = "state for the app"

var practiceBegan = time.Now()

// meaning leaves out how a JSON answer is written, such as an escape for "<", and each moment since the practice began.
func meaning(answer []byte) any {
	var parsed any
	if json.Unmarshal(answer, &parsed) != nil {
		return string(answer)
	}
	return withoutPracticeTimes(parsed)
}

func withoutPracticeTimes(value any) any {
	switch value := value.(type) {
	case map[string]any:
		for key, held := range value {
			value[key] = withoutPracticeTimes(held)
		}
	case []any:
		for n, held := range value {
			value[n] = withoutPracticeTimes(held)
		}
	case string:
		if at, err := time.Parse(time.RFC3339Nano, value); err == nil && at.After(practiceBegan.Add(-time.Second)) {
			return "during the practice"
		}
	}
	return value
}

// answers holds what each command that only reads prints for each profile, and names those that failed.
func (h practised) answers(programs string) (map[string][]any, []string) {
	out := map[string][]any{}
	var failed []string
	db, err := sql.Open("sqlite3", "file:"+filepath.Join(h.data, "home.db")+"?mode=ro")
	if err != nil {
		return out, []string{"every one"}
	}
	defer db.Close()
	profiles, err := columnOf(db, "SELECT id FROM profiles WHERE COALESCE(deleted_at, '') = '' ORDER BY id")
	if err != nil {
		return out, []string{"every one"}
	}
	automations, err := columnOf(db, "SELECT id || ' ' || profile_id FROM automation_definitions WHERE deleted_at = '' ORDER BY id")
	if err != nil {
		return out, []string{"every one"}
	}
	ask := func(args []string, each [][]string) {
		var all []any
		refused := false
		for _, more := range each {
			read := exec.Command(filepath.Join(programs, "attn"), append(slices.Clone(args), more...)...)
			read.Env = h.env()
			said, err := read.Output()
			refused = refused || err != nil
			all = append(all, meaning(said), err != nil)
		}
		out[strings.Join(args, " ")] = all
		if refused {
			failed = append(failed, strings.Join(args, " "))
		}
	}
	var each [][]string
	for _, profile := range profiles {
		each = append(each, []string{"--profile", profile})
	}
	for _, args := range profileReads {
		ask(args, each)
	}
	for _, args := range homeReads {
		ask(args, [][]string{nil})
	}
	var shown [][]string
	for _, automation := range automations {
		id, profile, _ := strings.Cut(automation, " ")
		shown = append(shown, []string{id, "--profile", profile, "--json"})
	}
	ask([]string{"automation", "show"}, shown)
	shown = nil
	for _, profile := range profiles {
		// A profile without modules has no folder.
		entries, _ := os.ReadDir(filepath.Join(h.data, "modules", profile))
		for _, entry := range entries {
			if !strings.HasPrefix(entry.Name(), ".") {
				shown = append(shown, []string{entry.Name(), "--profile", profile, "--json"})
			}
		}
	}
	ask([]string{"module", "show"}, shown)
	for _, profile := range profiles {
		state, err := h.appState(profile)
		if err != nil {
			failed = append(failed, appState)
		}
		out[appState] = append(out[appState], state, err != nil)
	}
	return out, failed
}

// readOf counts the answers that did not fail.
func readOf(answers []any) int {
	read := 0
	for _, failed := range answers {
		if failed == false {
			read++
		}
	}
	return read
}

func (h practised) appState(profile string) (any, error) {
	token, err := os.ReadFile(filepath.Join(h.data, config.ClientTokenFile))
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(context.Background(), settleLimit)
	defer cancel()
	conn, _, err := websocket.Dial(ctx, "ws://127.0.0.1:"+port+"/ws", nil)
	if err != nil {
		return nil, err
	}
	defer conn.CloseNow()
	conn.SetReadLimit(-1)
	if err := wsjson.Write(ctx, conn, protocol.ClientHelloMessage{
		Cmd: protocol.CmdClientHello, ClientKind: protocol.ClientKindNativeApp, Version: "protocol-" + protocol.ProtocolVersion,
		Capabilities: []string{protocol.CapabilityBinaryPtyOutput, protocol.CapabilityKittyImages},
		ClientToken:  protocol.Ptr(strings.TrimSpace(string(token))), ProfileID: protocol.Ptr(profile),
	}); err != nil {
		return nil, err
	}
	for {
		kind, raw, err := conn.Read(ctx)
		if err != nil {
			return nil, err
		}
		var event struct {
			Event string `json:"event"`
		}
		if kind == websocket.MessageText && json.Unmarshal(raw, &event) == nil && event.Event == protocol.EventInitialState {
			return meaning(raw), nil
		}
	}
}
