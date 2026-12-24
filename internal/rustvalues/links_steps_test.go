package rustvalues

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"maps"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/outpostbuild"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/preflight"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/selfupdate"
)

// linksScenario is a world of made-up tools, files and pages, and what is done in it. {world} stands for its folder,
// {server} for the address of its pages, {port} for the port of that and {protocol} for this build's protocol.
type linksScenario struct {
	Name string `json:"name"`
	// Of names the scenario that this one is but for the step that breaks.
	Of string `json:"of,omitempty"`
	// OS is the only system that the scenario is about, where it is about one.
	OS    string            `json:"os,omitempty"`
	Env   map[string]string `json:"env,omitempty"`
	Files map[string]string `json:"files,omitempty"`
	// Tools are the shell scripts that stand on PATH. Each call of one is a step.
	Tools map[string]string `json:"tools,omitempty"`
	// Machine are the scripts whose calls are no steps.
	Machine map[string]string    `json:"machine,omitempty"`
	Pages   map[string]linksPage `json:"pages,omitempty"`
	// BreakAt is the step that does not go well, and BreakHow is exit, kill, cancel or after.
	BreakAt  int             `json:"break_at,omitempty"`
	BreakHow string          `json:"break_how,omitempty"`
	Do       string          `json:"do,omitempty"`
	With     json.RawMessage `json:"with,omitempty"`
	Said     []string        `json:"said"`
	Steps    []string        `json:"steps"`
	Left     []string        `json:"left"`
}

type linksPage struct {
	Status int    `json:"status,omitempty"`
	Body   string `json:"body,omitempty"`
	// Leads is where the page sends its reader on to.
	Leads string `json:"leads,omitempty"`
	// CutAfter is how much of the body is sent before the connection ends.
	CutAfter int `json:"cut_after,omitempty"`
	// Cancels ends the caller's context when the page is asked for, and never answers.
	Cancels bool `json:"cancels,omitempty"`
}

type linksAcquire struct {
	Build         bridge.Build `json:"build"`
	Channel       string       `json:"channel"`
	Repository    string       `json:"repository"`
	ReleaseSource string       `json:"release_source"`
	Platform      string       `json:"platform"`
}

type linksUpdate struct {
	Channel       string `json:"channel"`
	Repository    string `json:"repository"`
	Instance      string `json:"instance"`
	Enrolled      bool   `json:"enrolled"`
	Executable    string `json:"executable"`
	Origin        string `json:"origin"`
	Staged        string `json:"staged"`
	ReleaseSource string `json:"release_source"`
	Current       string `json:"current"`
	LogFails      bool   `json:"log_fails,omitempty"`
}

type linksSSH struct {
	Destination string   `json:"destination"`
	Instance    string   `json:"instance"`
	Home        bool     `json:"home"`
	Calls       []string `json:"calls"`
}

type linksPreflight struct {
	Agent        string `json:"agent"`
	AgentSource  string `json:"agent_source"`
	Model        string `json:"model"`
	Effort       string `json:"effort"`
	EffortSource string `json:"effort_source"`
	WorkingDir   string `json:"working_dir"`
	AppPath      string `json:"app_path"`
}

type linksWorld struct {
	dir, port string
	scenario  *linksScenario
}

var linksStaging = regexp.MustCompile(`(\.?build-|attn-preflight-)[0-9A-Za-z]{6,}(/|\.log|: |$)`)

func (w linksWorld) real(text string) string {
	return strings.NewReplacer("{world}", w.dir, "{server}", "http://127.0.0.1:"+w.port, "{port}", w.port, "{protocol}", protocol.ProtocolVersion).Replace(text)
}

func (w linksWorld) told(text string) string {
	pairs := []string{w.dir, "{world}", "http://127.0.0.1:" + w.port, "{server}"}
	if w.scenario.Do == "preflight" {
		pairs = append(pairs, w.port, "{port}", protocol.ProtocolVersion, "{protocol}")
	}
	return linksStaging.ReplaceAllString(strings.NewReplacer(pairs...).Replace(text), "${1}N${2}")
}

func (s *linksScenario) run(t *testing.T) {
	made, err := os.MkdirTemp("", "links-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(made)
	dir, err := filepath.EvalSymlinks(made)
	if err != nil {
		t.Fatal(err)
	}
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	_, port, _ := net.SplitHostPort(listener.Addr().String())
	world := linksWorld{dir, port, s}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	pages := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { s.serve(world, cancel, w, r) })}
	go pages.Serve(listener)
	defer pages.Close()

	write := func(path, content string) {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(content), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	for path, content := range s.Files {
		write(world.real(path), world.real(content))
	}
	bin := filepath.Join(dir, "bin")
	for name, script := range s.Tools {
		write(filepath.Join(bin, name), world.real(linksStep(name, s.BreakAt, s.BreakHow, script)))
	}
	for name, script := range s.Machine {
		write(filepath.Join(bin, name), world.real("#!/bin/sh\n"+script))
	}
	if s.BreakHow == "cancel" {
		reached := filepath.Join(bin, ".reached")
		if err := syscall.Mkfifo(reached, 0o600); err != nil {
			t.Fatal(err)
		}
		go func() {
			if _, err := os.ReadFile(reached); err == nil {
				cancel()
			}
		}()
	}
	t.Setenv("PATH", bin+":/usr/bin:/bin")
	t.Setenv("XDG_DATA_HOME", filepath.Join(dir, "home/.local/share"))
	t.Setenv("ATTN_DATA_DIR", filepath.Join(dir, "data"))
	for name, value := range s.Env {
		t.Setenv(name, world.real(value))
	}
	say := func(format string, args ...any) {
		s.Said = append(s.Said, world.told(fmt.Sprintf(format, args...)))
	}
	switch s.Do {
	case "acquire":
		world.acquire(t, ctx, say)
	case "update":
		world.update(t, ctx, say)
	case "ssh":
		world.ssh(t, ctx, say)
	case "preflight":
		var with linksPreflight
		world.with(t, &with)
		report := preflight.Run(ctx, preflight.Options{Agent: with.Agent, AgentSource: with.AgentSource, Model: with.Model, Effort: with.Effort, EffortSource: with.EffortSource, WorkingDir: with.WorkingDir, AppPath: with.AppPath})
		text, err := json.Marshal(report)
		if err != nil {
			t.Fatal(err)
		}
		say("%s", text)
	}
	if steps, err := os.ReadFile(filepath.Join(bin, ".steps")); err == nil {
		s.Steps = strings.Split(strings.TrimSuffix(world.told(string(steps)), "\n"), "\n")
	}
	s.Left = world.left(t)
}

func linksStep(name string, at int, how, script string) string {
	head := "#!/bin/sh\nn=$(($(cat {world}/bin/.count 2>/dev/null || echo 0) + 1))\necho $n > {world}/bin/.count\n" +
		"printf '%s\\n' \"" + name + " $*\" >> {world}/bin/.steps\n"
	broken := map[string]string{
		"exit":   "echo \"error: step $n broke\" >&2; exit 3",
		"kill":   "kill -9 $$",
		"cancel": "echo > {world}/bin/.reached; exec sleep 1000",
		"after":  "trap 'exit 3' EXIT",
	}
	if at > 0 {
		head += "if [ $n = " + strconv.Itoa(at) + " ]; then " + broken[how] + "; fi\n"
	}
	return head + script
}

func (s *linksScenario) serve(world linksWorld, cancel func(), w http.ResponseWriter, r *http.Request) {
	page, there := s.Pages[r.URL.Path]
	switch {
	case !there:
		w.WriteHeader(http.StatusNotFound)
	case page.Leads != "":
		w.Header().Set("Location", world.real(page.Leads))
		w.WriteHeader(http.StatusFound)
	case page.Cancels:
		cancel()
		<-r.Context().Done()
	default:
		body := world.real(page.Body)
		w.Header().Set("Content-Length", strconv.Itoa(len(body)))
		if page.Status != 0 {
			w.WriteHeader(page.Status)
		}
		if page.CutAfter > 0 {
			io.WriteString(w, body[:page.CutAfter])
			w.(http.Flusher).Flush()
			panic(http.ErrAbortHandler)
		}
		io.WriteString(w, body)
	}
}

func (w linksWorld) with(t *testing.T, into any) {
	if err := json.Unmarshal([]byte(w.real(string(w.scenario.With))), into); err != nil {
		t.Fatal(err)
	}
}

func (w linksWorld) left(t *testing.T) []string {
	var left []string
	err := filepath.WalkDir(w.dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if path == filepath.Join(w.dir, "bin") {
			return filepath.SkipDir
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		inside := strings.TrimPrefix(path, w.dir)
		if inside == "" {
			return nil
		}
		line := info.Mode().String() + " " + inside
		if entry.Type().IsRegular() {
			content, err := os.ReadFile(path)
			if err != nil {
				return err
			}
			original, planted := w.scenario.Files["{world}"+inside]
			if planted && w.real(original) == string(content) {
				return nil
			}
			line += " " + strconv.Quote(string(content))
		}
		left = append(left, w.told(line))
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	for path := range w.scenario.Files {
		if _, err := os.Lstat(w.real(path)); err != nil {
			left = append(left, "gone "+strings.TrimPrefix(path, "{world}"))
		}
	}
	slices.Sort(left)
	return left
}

func linksEnded(err error) string {
	if errors.Is(err, context.Canceled) {
		return "canceled"
	}
	return "by itself"
}

func (w linksWorld) acquire(t *testing.T, ctx context.Context, say func(string, ...any)) {
	var with linksAcquire
	w.with(t, &with)
	req := outpostbuild.Request{Build: with.Build, Channel: with.Channel, Repository: with.Repository, ReleaseSource: with.ReleaseSource, Cache: filepath.Join(w.dir, "cache"), Platform: with.Platform}
	got, err := outpostbuild.Acquire(ctx, req, func(phase string) { say("phase %s", phase) })
	if err != nil {
		say("error: %v", err)
		say("cause: %s", outpostbuild.Cause(err))
		say("ended: %s", linksEnded(err))
		return
	}
	say("%s %s %s", got.Attn, got.Attnd, got.Host)
	_, kept := outpostbuild.Cached(req.Cache, req.Build, req.Platform)
	say("cached: %t", kept)
}

type linksBuildName string

func (n linksBuildName) String() string { return string(n) }

func (w linksWorld) update(t *testing.T, ctx context.Context, say func(string, ...any)) {
	var with linksUpdate
	w.with(t, &with)
	install := selfupdate.Detect(selfupdate.Facts{Channel: with.Channel, Repository: with.Repository, Instance: with.Instance, Enrolled: with.Enrolled, Executable: with.Executable})
	say("%s, releases: %t", install.Kind.Label(), install.GetsReleases())
	log, err := os.Create(filepath.Join(w.dir, "update.log"))
	if err != nil {
		t.Fatal(err)
	}
	defer log.Close()
	if with.LogFails {
		if log, err = os.Open(log.Name()); err != nil {
			t.Fatal(err)
		}
		defer log.Close()
	}
	env := []string{"PATH=" + os.Getenv("PATH"), "GIVEN=yes"}
	var plan selfupdate.Plan
	if with.Staged != "" {
		plan, err = selfupdate.NewStagedPlan(install, with.Staged)
	} else {
		plan, err = selfupdate.NewPlan(install, filepath.Join(w.dir, "data"), with.Origin)
	}
	if err != nil {
		say("plan: %v", err)
		return
	}
	say("plan: %s %q %q %q %q %t", plan.Kind, plan.Repository, plan.Dir, plan.Instance, plan.Root, plan.Staged())
	if install.GetsReleases() {
		release, newer, err := plan.Download(ctx, with.ReleaseSource, with.Current, env, log)
		if err != nil {
			say("download: %v", err)
			return
		}
		say("download: %s %s %t", release.Version, release.URL, newer)
		if !newer {
			return
		}
	} else {
		commit, err := plan.Checkout(ctx, env, log)
		if err != nil {
			say("checkout: %v", err)
			return
		}
		say("checkout: %q", commit)
		if err := plan.Build(ctx, env, log); err != nil {
			say("build: %v", err)
			return
		}
	}
	build, err := selfupdate.ReadStagedBuild(ctx, plan.StagedDaemon())
	if err != nil {
		say("identity: %v", err)
		return
	}
	say("identity: %q %q %q", build.Version, build.ProtocolVersion, build.SourceFingerprint)
	if err := selfupdate.CheckDatabase(ctx, plan.StagedDaemon(), filepath.Join(w.dir, "data", "attn.db"), linksBuildName("9.9.9")); err != nil {
		say("database: %v", err)
		return
	}
	say("ready")
}

func (w linksWorld) ssh(t *testing.T, ctx context.Context, say func(string, ...any)) {
	var with linksSSH
	w.with(t, &with)
	client := outpostssh.For(with.Destination, filepath.Join(w.dir, "control", "master.sock"), with.Instance)
	client.Home = with.Home
	made := outpostbuild.BinariesIn(filepath.Join(w.dir, "made"))
	build := bridge.Build{Version: "2.0.0", SourceFingerprint: "git:\"it's\" $HOME", ProtocolVersion: "<p>"}
	pusher := outpostssh.Pusher{MachineID: "m-mac", Name: "Sam's-`Mac`"}
	for _, call := range with.Calls {
		what, rest, _ := strings.Cut(call, " ")
		phase := func(phase string) { say("%s phase %s", what, phase) }
		answer, err := "ok", error(nil)
		switch what {
		case "ensure":
			err = client.EnsureMaster(ctx)
		case "exit":
			err = client.ExitMaster(ctx)
		case "exit_instance":
			err = outpostssh.ExitInstanceMasters(ctx, with.Instance)
		case "interactive":
			answer = strings.Join(client.MasterCommand(), " ")
		case "path":
			answer = client.InstallPath() + " " + outpostssh.ControlPath(with.Instance, rest)
		case "run":
			var out []byte
			out, err = client.Run(ctx, rest)
			answer = strconv.Quote(string(out))
		case "stream":
			answer = "ok"
			err = client.Stream(ctx, rest, strings.NewReader(""), func(line string) { say("stream said %q", line) })
		case "probe":
			var probe outpostssh.Probe
			probe, err = client.Probe(ctx)
			text, _ := json.Marshal(probe.Enrollment)
			has := "nothing"
			if probe.Build != nil {
				has = fmt.Sprintf("%q %q %q", probe.Build.Version, probe.Build.SourceFingerprint, probe.Build.ProtocolVersion)
			}
			answer = fmt.Sprintf("%s %s %t %s", probe.Platform, has, probe.HostMissing, text)
		case "stage":
			err = client.Stage(ctx, made, build, phase)
		case "switch":
			err = client.Switch(ctx, made, build, rest == "mark", nil)
		case "switch_from":
			err = client.Switch(ctx, made, build, true, &pusher)
		case "put_cache":
			err = client.PutCache(ctx, made, build, "linux/amd64")
		case "stage_fleet":
			var out []byte
			out, err = client.StageFleet(ctx, build, pusher, strings.Fields(rest))
			answer = strconv.Quote(string(out))
		case "remove":
			err = client.Remove(ctx, enrollment.Home{DaemonID: rest, Name: "home"})
		case "stop":
			err = client.StopDaemon(ctx)
		case "logind":
			var kills bool
			kills, err = outpostssh.KillUserProcesses(ctx)
			answer = strconv.FormatBool(kills)
		case "bridge", "reverse":
			dial := client.Bridge
			if what == "reverse" {
				dial = client.ReverseBridge
			}
			var conn net.Conn
			if conn, err = dial(ctx); err != nil {
				break
			}
			_, _ = io.WriteString(conn, rest)
			_ = conn.(interface{ CloseWrite() error }).CloseWrite()
			var out []byte
			out, err = io.ReadAll(conn)
			answer = fmt.Sprintf("%s %q", conn.RemoteAddr(), out)
			conn.Close()
		default:
			t.Fatalf("no call %q", call)
		}
		var failed *outpostssh.Error
		switch {
		case errors.As(err, &failed):
			answer = fmt.Sprintf("exit %d, connectable %t: %v", failed.ExitCode, failed.Connectable(), err)
		case err != nil:
			answer = fmt.Sprintf("error, %s: %v", linksEnded(err), err)
		}
		say("%s: %s", what, answer)
	}
}

// broken is the scenario once more for each of its steps and each way in which that step can go wrong.
func (s linksScenario) broken(steps int, except string) []linksScenario {
	var all []linksScenario
	for at := 1; at <= steps; at++ {
		for _, how := range []string{"exit", "kill", "cancel", "after"} {
			if except == fmt.Sprintf("%d %s", at, how) {
				continue
			}
			broken := s
			broken.Of = s.Name
			broken.Name = fmt.Sprintf("%s, %s at step %d", s.Name, how, at)
			broken.BreakAt, broken.BreakHow = at, how
			broken.Said, broken.Steps, broken.Left = nil, nil, nil
			all = append(all, broken)
		}
	}
	return all
}

func linksWith(with any) json.RawMessage {
	text, err := json.Marshal(with)
	if err != nil {
		panic(err)
	}
	return text
}

func merged(into, more map[string]string) map[string]string {
	all := maps.Clone(into)
	maps.Copy(all, more)
	return all
}

func TestTheRustDaemonsLinksLeaveWhatGosLeave(t *testing.T) {
	if runtime.GOOS != "linux" || runtime.GOARCH != "amd64" {
		t.Skip("the scenarios name the programs of linux/amd64")
	}
	defer syscall.Umask(syscall.Umask(0o022))
	var kept []linksScenario
	run := func(s linksScenario) linksScenario {
		t.Run(s.Name, func(t *testing.T) { s.run(t) })
		stored := s
		if s.BreakAt > 0 {
			stored = linksScenario{Name: s.Name, Of: s.Of, BreakAt: s.BreakAt, BreakHow: s.BreakHow, Said: s.Said, Steps: s.Steps, Left: s.Left}
		}
		kept = append(kept, stored)
		return s
	}
	for _, base := range slices.Concat(linksBuilds(), linksUpdates(), linksMachines(), linksChecks()) {
		breaks, except := base.BreakAt == everyStep, base.BreakHow
		base.BreakAt, base.BreakHow = 0, ""
		base = run(base)
		if breaks {
			for _, broken := range base.broken(len(base.Steps), except) {
				run(broken)
			}
		}
	}
	slices.SortFunc(kept, func(a, b linksScenario) int { return strings.Compare(a.Name, b.Name) })
	Matches(t, "../../rust/attn-links/testdata/steps.json", kept)
}
