package rustvalues

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/outpostbuild"
)

// everyStep asks for the scenario once more for each step and way to break, but for the one that BreakHow names.
const everyStep = -1

const linksMake = `for arg; do case "$arg" in OUTPUT=*) out=${arg#OUTPUT=};; esac; done
echo "make: Entering directory 'x'"
echo "built $GIVEN $REPOSITORY_PATH"
if [ -n "$out" ]; then
  mkdir -p dist/pty-host/linux_amd64 dist/pty-host/linux_arm64
  echo attn > "$out"; echo attnd > "${out}d"
  echo host > dist/pty-host/linux_amd64/attn-pty-host; echo host > dist/pty-host/linux_arm64/attn-pty-host
else
  cp {world}/daemon attnd
fi
echo "make: Leaving directory 'x'"
`

const linksGit = `case "$*" in
*rev-parse*) echo "abc123";;
*"worktree add"*) mkdir -p {world}/data/update-source && echo made > {world}/data/update-source/.git;;
*archive*) for arg; do case "$arg" in --output=*) echo archive > "${arg#--output=}";; esac; done;;
*get-url*) echo "git@example.com:attn";;
*) echo "git says $GIVEN";;
esac
`

const linksDaemon = "#!/bin/sh\ncase \"$1\" in\n--build-info-json) exec identity;;\n--check-schema) exec schema \"$2\";;\nesac\n"

func linksBuilds() []linksScenario {
	tools := map[string]string{"cargo": "", "git": linksGit, "make": linksMake, "cp": `/bin/cp "$@"` + "\n", "tar": "", "bash": "echo tree:abc\n"}
	build := func(version, fingerprint string) bridge.Build {
		return bridge.Build{Version: version, SourceFingerprint: fingerprint, ProtocolVersion: "<p>"}
	}
	repository := map[string]string{"{world}/repo/Makefile": "all:\n"}
	commit := linksAcquire{Build: build("1.2.3", "git:abc"), Channel: "source", Repository: "{world}/repo", Platform: "linux/amd64"}
	tree := commit
	tree.Build.SourceFingerprint = "tree:abc"
	release := linksAcquire{Build: build("1.2.3", "git:abc"), Channel: "release", ReleaseSource: "{server}/releases/download/", Platform: "linux/arm64"}
	pages := map[string]linksPage{
		"/releases/download/v1.2.3/attnd-linux-arm64":         {Body: "the attnd"},
		"/releases/download/v1.2.3/attn-linux-arm64":          {Body: "the attn"},
		"/releases/download/v1.2.3/attn-pty-host-linux-arm64": {Body: "the host"},
	}
	others := map[string]string{
		"{world}/cache/old/amd64/attn":   "old",
		"{world}/cache/both/amd64/attn":  "old",
		"{world}/cache/both/arm64/attn":  "old",
		"{world}/cache/other/arm64/attn": "old",
		"{world}/cache/a-file":           "file",
	}
	all := []linksScenario{
		{Name: "build of a commit", Files: merged(repository, others), Tools: tools, BreakAt: everyStep, Do: "acquire", With: linksWith(commit)},
		{Name: "build of a worktree", Files: repository, Tools: tools, BreakAt: everyStep, Do: "acquire", With: linksWith(tree)},
		{Name: "download of a release", Files: others, Pages: pages, Do: "acquire", With: linksWith(release)},
	}
	for name, page := range map[string]linksPage{"missing": {Status: 404}, "failing": {Status: 503, Body: "later"}, "empty": {}, "cut": {Body: "a long body", CutAfter: 4}, "cancelled": {Cancels: true}} {
		for _, program := range []string{"attnd", "attn", "attn-pty-host"} {
			changed := maps.Clone(pages)
			changed["/releases/download/v1.2.3/"+program+"-linux-arm64"] = page
			all = append(all, linksScenario{Name: "download with its " + program + " " + name, Files: others, Pages: changed, Do: "acquire", With: linksWith(release)})
		}
	}
	changed := func(name string, change func(*linksAcquire), but map[string]string) {
		with := commit
		change(&with)
		all = append(all, linksScenario{Name: "build " + name, Files: repository, Tools: merged(tools, but), Do: "acquire", With: linksWith(with)})
	}
	changed("for a Mac", func(a *linksAcquire) { a.Platform = "darwin/arm64" }, nil)
	changed("for no platform", func(a *linksAcquire) { a.Platform = "linux/" }, nil)
	changed("of another channel", func(a *linksAcquire) { a.Channel = "nightly" }, nil)
	changed("of no repository", func(a *linksAcquire) { a.Repository = "" }, nil)
	changed("of a worktree without a repository", func(a *linksAcquire) { a.Repository, a.Build.SourceFingerprint = "", "tree:abc" }, nil)
	changed("of a repository that is gone", func(a *linksAcquire) { a.Repository = "{world}/gone" }, nil)
	changed("of an unnamed source", func(a *linksAcquire) { a.Build.SourceFingerprint = "unknown \"x\"" }, nil)
	changed("of another worktree", func(a *linksAcquire) { a.Build.SourceFingerprint = "tree:other" }, nil)
	changed("for arm64", func(a *linksAcquire) { a.Platform = "linux/arm64" }, nil)
	failing := func(name, output string) {
		changed("that fails as "+name, func(*linksAcquire) {}, map[string]string{"make": "cat <<'END'\n" + output + "\nEND\nexit 2\n"})
	}
	samples, _ := filepath.Glob("../outpostbuild/testdata/*.txt")
	for _, sample := range samples {
		printed, err := os.ReadFile(sample)
		if err != nil {
			panic(err)
		}
		failing(filepath.Base(sample), string(printed))
	}
	failing("nothing said", "")
	failing("only make's words", "make: *** [x] Error 1\nmake[2]: *** gone")
	failing("an error with remarks", "x\n  Error[E1]: it\n   |\n   = note: a\n   = help: b\nmore")
	failing("blank lines", "last\n\n   ")
	kept := filepath.Dir(outpostbuild.CacheDir("{world}/cache", commit.Build, commit.Platform))
	there := map[string]string{}
	for _, program := range []string{"attn", "attnd", "attn-pty-host"} {
		there[filepath.Join(kept, "amd64", program)] = "kept"
	}
	return append(all, linksScenario{Name: "build that is here already", Files: merged(others, there), Tools: tools, Do: "acquire", With: linksWith(commit)})
}

func linksUpdates() []linksScenario {
	tools := map[string]string{
		"git": linksGit, "make": linksMake,
		"tar":      "mkdir -p attn.app/Contents/MacOS; cp {world}/daemon attn.app/Contents/MacOS/attnd\n",
		"codesign": `case "$*" in *"-d -r-"*) echo 'Executable=x'; echo '  designated => anchor apple and certificate leaf[subject.OU] = "TEAM"' >&2;; esac` + "\n",
		"identity": `echo '{"version":"9.9.9","protocolVersion":"p9","sourceFingerprint":"git:abc","more":1}'` + "\n",
		"schema":   "echo fine\n",
	}
	shared := "{world}/home/.local/share/"
	files := map[string]string{"{world}/daemon": linksDaemon, "{world}/repo/Makefile": "all:\n", shared + "attn/bin/attnd": "running", shared + "attn-box/bin/attnd": "running"}
	source := linksUpdate{Channel: "source", Repository: "{world}/repo", Executable: shared + "attn/bin/attnd"}
	named := linksUpdate{Channel: "source", Instance: "box", Origin: "{world}/repo", Executable: shared + "attn-box/bin/attnd"}
	app := linksUpdate{Channel: "release", Executable: "{world}/Applications/attn.app/Contents/MacOS/attnd", ReleaseSource: "{server}/releases/download", Current: "1.0.0"}
	binary := app
	binary.Executable = "{world}/opt/attnd"
	sum := func(content string) string {
		sum := sha256.Sum256([]byte(content))
		return hex.EncodeToString(sum[:])
	}
	sums := fmt.Sprintf("%s  attnd-linux-amd64\n%s *attn-linux-amd64\nodd line here\n%s  attn-pty-host-linux-amd64\n", sum(linksDaemon), sum("attn"), sum("host"))
	pages := map[string]linksPage{
		"/releases/latest":                                    {Leads: "{server}/releases/tag/v2.0.0"},
		"/releases/tag/v2.0.0":                                {},
		"/releases/tag/v1.0.0":                                {},
		"/releases/tag/nightly":                               {},
		"/releases/download/v2.0.0/attn_aarch64.app.tar.gz":   {Body: "archive"},
		"/releases/download/v2.0.0/attnd-linux-amd64":         {Body: linksDaemon},
		"/releases/download/v2.0.0/attn-linux-amd64":          {Body: "attn"},
		"/releases/download/v2.0.0/attn-pty-host-linux-amd64": {Body: "host"},
		"/releases/download/v2.0.0/SHA256SUMS-linux-amd64":    {Body: sums},
	}
	with := func(path string, page linksPage) map[string]linksPage {
		changed := maps.Clone(pages)
		changed[path] = page
		return changed
	}
	all := []linksScenario{
		{Name: "update from source", OS: "linux", Files: files, Tools: tools, BreakAt: everyStep, BreakHow: "1 cancel", Do: "update", With: linksWith(source)},
		{Name: "update of a kept worktree", OS: "linux", Files: merged(files, map[string]string{"{world}/data/update-source/.git": "kept"}), Tools: tools, BreakAt: everyStep, BreakHow: "1 cancel", Do: "update", With: linksWith(source)},
		{Name: "update of a named instance", OS: "linux", Files: files, Tools: tools, BreakAt: everyStep, Do: "update", With: linksWith(named)},
		{Name: "update of an app", Files: merged(files, map[string]string{"{world}/data/update-release/left": "over"}), Tools: tools, Pages: pages, BreakAt: everyStep, Do: "update", With: linksWith(app)},
		{Name: "update of a binary", OS: "linux", Files: files, Tools: tools, Pages: pages, BreakAt: everyStep, Do: "update", With: linksWith(binary)},
	}
	add := func(name, os string, with linksUpdate, pages map[string]linksPage, more map[string]string) {
		all = append(all, linksScenario{Name: "update " + name, OS: os, Files: files, Tools: merged(tools, more), Pages: pages, Do: "update", With: linksWith(with)})
	}
	for name, page := range map[string]linksPage{"missing": {Status: 404}, "empty": {}, "cut": {Body: "a long body", CutAfter: 4}, "cancelled": {Cancels: true}} {
		for _, asset := range []string{"attnd-linux-amd64", "attn-linux-amd64", "attn-pty-host-linux-amd64", "SHA256SUMS-linux-amd64"} {
			add("with "+asset+" "+name, "linux", binary, with("/releases/download/v2.0.0/"+asset, page), nil)
		}
		add("with its app "+name, "", app, with("/releases/download/v2.0.0/attn_aarch64.app.tar.gz", page), nil)
		if page.Cancels || page.Status != 0 {
			add("with its latest page "+name, "", app, with("/releases/latest", page), nil)
		}
	}
	for _, asset := range []string{"attnd-linux-amd64", "attn-linux-amd64", "attn-pty-host-linux-amd64"} {
		add("with "+asset+" changed", "linux", binary, with("/releases/download/v2.0.0/"+asset, linksPage{Body: "changed"}), nil)
		add("with no checksum of "+asset, "linux", binary, with("/releases/download/v2.0.0/SHA256SUMS-linux-amd64", linksPage{Body: strings.Replace(sums, asset, "x", 1)}), nil)
	}
	add("to the same", "", app, with("/releases/latest", linksPage{Leads: "{server}/releases/tag/v1.0.0"}), nil)
	add("to no version", "", app, with("/releases/latest", linksPage{Leads: "{server}/releases/tag/nightly"}), nil)
	add("of an unsigned app", "", app, pages, map[string]string{"codesign": "echo '# designated => cdhash H\"1\"'; echo 'designated => cdhash H\"1\"'\n"})
	add("of an app without a requirement", "", app, pages, map[string]string{"codesign": "echo x\n"})
	change := func(name string, from linksUpdate, change func(*linksUpdate)) {
		change(&from)
		add(name, "linux", from, pages, nil)
	}
	change("of an outpost", source, func(u *linksUpdate) { u.Enrolled = true })
	change("of an unknown channel", source, func(u *linksUpdate) { u.Channel = "x\"y" })
	change("without a repository", source, func(u *linksUpdate) { u.Repository = "" })
	change("with its repository gone", source, func(u *linksUpdate) { u.Repository = "{world}/gone" })
	change("from outside the app", source, func(u *linksUpdate) { u.Executable = "{world}/elsewhere/attnd" })
	change("from beside the app", source, func(u *linksUpdate) { u.Executable = shared + "attn-old/attnd" })
	change("of an instance without an origin", named, func(u *linksUpdate) { u.Origin = "" })
	change("of an instance whose origin is gone", named, func(u *linksUpdate) { u.Origin = "{world}/gone" })
	change("of an instance from outside", named, func(u *linksUpdate) { u.Executable = "{world}/elsewhere/attnd" })
	change("from a staged tree", source, func(u *linksUpdate) { u.Staged = "{world}/staged" })
	change("of an app from a staged tree", app, func(u *linksUpdate) { u.Staged = "{world}/staged" })
	add("whose build prints much", "linux", named, nil, map[string]string{"make": "i=0; while [ $i -lt 900 ]; do echo line $i; i=$((i+1)); done; printf 'make[1]: Leaving directory x'; exit 2\n"})
	add("whose build prints only what make says", "linux", named, nil, map[string]string{"make": "echo 'make: Entering directory x'; exit 2\n"})
	add("whose build prints a line of 6000 bytes", "linux", named, nil, map[string]string{"make": "printf '%06000d' 7; exit 2\n"})
	unlogged := named
	unlogged.LogFails = true
	add("whose log cannot be written while the build prints much", "linux", unlogged, nil, map[string]string{"make": "exec head -c 300000 /dev/zero\n"})
	add("whose log cannot be written while the build prints little", "linux", unlogged, nil, map[string]string{"make": "echo built\n"})
	add("whose identity is empty", "linux", named, nil, map[string]string{"identity": "echo '{}'\n"})
	add("whose schema check says two lines", "linux", named, nil, map[string]string{"schema": "echo 'first'; echo '  the schema is newer  ' >&2; echo; exit 1\n"})
	slow := map[string]string{"git": "case \"$*\" in *--no-tags*) exec sleep 1000;; esac\n"}
	limited := linksScenario{Name: "update whose fetch takes too long", OS: "linux", Env: map[string]string{"ATTN_UPDATE_STEP_TIMEOUT": "300ms"}, Files: files, Tools: merged(tools, slow), Do: "update", With: linksWith(source)}
	return append(all, limited)
}

const linksInstalled = `#!/bin/sh
printf '%s\n' "installed attn $*" >> {world}/remote.log
case "$*" in
*build-info*) printf '{"version":"1.0.0",\n"sourceFingerprint":"git:old","protocolVersion":"p1"}\n';;
*"enrollment status"*) echo '{"daemon_id":"d-outpost","home_daemon_id":"d-home"}';;
*_bridge*|*_reverse-bridge*) exec cat;;
*leave*) echo '{}';;
esac
`

const linksSent = `#!/bin/sh
for arg; do printf '<%s>' "$arg" >> "$REMOTE_LOG"; done; echo >> "$REMOTE_LOG"
case "$1" in _outpost-install) echo checking; echo verifying; echo verified;; _outpost-cache-put) cat >> "$REMOTE_LOG";; update) echo staged;; esac
`

const linksShell = `for last; do :; done
case "$*" in
*"-O check"*) [ -e {world}/master ] || { echo "Control socket connect: No such file" >&2; exit 255; };;
*"-O exit"*) [ -e {world}/master ] || { echo "Control socket connect: No such file" >&2; exit 255; }; rm {world}/master;;
*" -N "*) echo up > {world}/master;;
*) REMOTE_LOG={world}/remote.log ATTN_HARNESS_DATA_DIR=1 ATTN_HARNESS_OUTPOST_INSTALL_ROOT={world}/remote sh -c "$last";;
esac
`

// linksShellInOwnWords says that a program is missing in the same words on every machine. Each sh has its own, and its own exit code.
func linksShellInOwnWords() string {
	return strings.Replace(linksShell, `sh -c "$last";;`, `sh -c "$last" 2> {world}/bin/.err
code=$?
missing=$(sed -n 's#^sh: .*\({world}[^:]*\): .*#\1#p' {world}/bin/.err | head -n 1)
case $code:$missing in
126:?*|127:?*) echo "sh: no program $missing" >&2; exit 127;;
esac
cat {world}/bin/.err >&2
exit $code;;`, 1)
}

func linksMachines() []linksScenario {
	where := "{world}/remote/.local/share/attn-outpost-instances/box/"
	made := map[string]string{"{world}/made/attn": "the attn", "{world}/made/attnd": linksSent, "{world}/made/attn-pty-host": "the host"}
	files := merged(made, map[string]string{where + "attn": linksInstalled, where + "attnd": linksSent, where + "attn-pty-host": "old host", where + ".attnd-install-old": "left over"})
	machine := map[string]string{"uname": "echo Linux x86_64\n", "busctl": "echo 'b false'\n"}
	control := map[string]string{"ATTN_HARNESS_DATA_DIR": "1", "ATTN_HARNESS_CONTROL_ROOT": "{world}/control"}
	scenario := func(name string, files map[string]string, with linksSSH) linksScenario {
		if with.Destination == "" {
			with.Destination = "user@machine"
		}
		return linksScenario{Name: "ssh " + name, Env: control, Files: files, Tools: map[string]string{"ssh": linksShell}, Machine: machine, Do: "ssh", With: linksWith(with)}
	}
	breaking := func(name string, files map[string]string, except string, call string) linksScenario {
		s := scenario(name, files, linksSSH{Instance: "box", Calls: []string{call}})
		s.BreakAt, s.BreakHow = everyStep, except
		return s
	}
	everything := []string{"interactive", "path 0123-4567-89ab-cdef", "ensure", "ensure", "probe", "run echo \"hi\"; echo it >&2", "run echo it''s", "run exit 7", "run echo out; echo err >&2; exit 9",
		"stream printf 'a\\r\\n\\nb\\nlast'", "stream echo said; echo why >&2; exit 4", "stage", "switch", "switch mark", "switch_from", "put_cache", "stage_fleet", "stage_fleet a b's $c",
		"bridge hello there", "reverse hello back", "remove d-other", "remove d-home", "stop", "exit", "exit"}
	masters := map[string]string{}
	for _, name := range []string{"box-0123456789ab", "box-short", "other-0123456789ab", "box-ba9876543210"} {
		masters["{world}/control/"+name+".sock"] = "x"
	}
	elsewhere := scenario("of a home elsewhere", merged(made, map[string]string{"{world}/remote/opt/attn": linksInstalled, "{world}/remote/opt/attnd": linksSent}), linksSSH{Home: true, Calls: []string{"probe", "put_cache", "stage_fleet a", "bridge x"}})
	elsewhere.Machine = merged(machine, map[string]string{"attn": "exec {world}/remote/opt/attn \"$@\"\n", "readlink": "echo {world}/remote/opt/attn\n"})
	nothing := scenario("of a machine with nothing", made, linksSSH{Instance: "default", Calls: []string{"probe", "bridge x", "reverse x", "stop", "remove d-home", "stage", "probe", "put_cache", "stage_fleet a"}})
	inOwnWords := map[string]string{"ssh": linksShellInOwnWords()}
	elsewhere.Tools, nothing.Tools = inOwnWords, inOwnWords
	one := func(destination string) linksSSH {
		return linksSSH{Destination: destination, Calls: []string{"ensure"}}
	}
	all := []linksScenario{
		scenario("of a named instance", files, linksSSH{Instance: "box", Calls: everything}),
		nothing,
		elsewhere,
		scenario("of a bridge address", files, one("machine:22")),
		scenario("of a bridge address in brackets", files, one("[::1]:22")),
		scenario("of an address", files, one("ssh://machine:22")),
		scenario("of a bare IPv6 address", files, one("fe80::1")),
		scenario("with a stale socket", merged(files, map[string]string{"{world}/control/master.sock": "stale"}), one("")),
		scenario("with line breaks", files, linksSSH{Instance: "box", Calls: []string{"run a\nb", "stream a\rb"}}),
		scenario("of all masters", merged(files, masters), linksSSH{Instance: "box", Calls: []string{"exit_instance"}}),
		scenario("without its programs", map[string]string{"{world}/made/attn": "the attn"}, linksSSH{Calls: []string{"stage", "switch", "put_cache"}}),
		breaking("connecting", files, "", "ensure"),
		breaking("staging", files, "", "stage"),
		breaking("filling a cache", files, "", "put_cache"),
		breaking("leaving", merged(files, map[string]string{"{world}/master": "up"}), "", "remove d-home"),
		breaking("probing", files, "", "probe"),
		breaking("bridging", files, "1 cancel", "bridge hello"),
	}
	for _, env := range []map[string]string{{"ATTN_HEADLESS_TASKS": "off"}, {"ATTN_HEADLESS_TASKS": "x $y"}, {"ATTN_SCRATCH_TOOL_HOME": "1"}} {
		given := scenario(fmt.Sprint("with ", env), files, linksSSH{Instance: "box", Calls: []string{"run true"}})
		given.Env = merged(control, env)
		all = append(all, given)
	}
	samples, _ := filepath.Glob("../outpostssh/testdata/*.stderr")
	for _, sample := range samples {
		printed, err := os.ReadFile(sample)
		if err != nil {
			panic(err)
		}
		failing := scenario("that fails as "+filepath.Base(sample), files, linksSSH{Instance: "box", Calls: []string{"run true", "stream true", "bridge x"}})
		failing.Tools = map[string]string{"ssh": "cat >&2 <<'END'\n" + string(printed) + "\nEND\nexit 255\n"}
		all = append(all, failing)
	}
	for name, change := range map[string]map[string]string{
		"a Mac": {"uname": "echo Darwin arm64\n"}, "an ARM machine": {"uname": "echo Linux aarch64\n"}, "another ARM machine": {"uname": "echo Linux arm64\n"},
		"a logind that kills": {"busctl": "echo b true\n"}, "no logind": {"busctl": "echo Failed >&2; exit 1\n"}, "an odd logind": {"busctl": "echo 'b  maybe '\n"}, "more lines": {"uname": "echo a; echo b\n"},
	} {
		odd := scenario("of "+name, files, linksSSH{Instance: "box", Calls: []string{"probe", "logind"}})
		odd.Machine = merged(machine, change)
		all = append(all, odd)
	}
	return all
}

func linksChecks() []linksScenario {
	app := "{world}/home/.local/share/attn/bin/attnd"
	health := `{"status":"ok","protocol":"{protocol}","instance":"default","data_dir":"{world}/data","socket_path":"{world}/data/attn.sock","port":"{port}"}`
	agents := `{"agents":[{"name":"claude","executable":"claude","health":"healthy","detail":"claude 1","model_pin":true,"effort_pin":true},{"name":"plain","plugin":"mine","health":"unhealthy","detail":"gone"},{"name":"waiting","health":"","detail":"checking"}]}`
	tools := map[string]string{"cargo": "", "gh": "", "git": "", "pnpm": "", "make": "", "go": `echo '{"GOCACHE":"{world}/gocache/a/b","GOMODCACHE":"{world}/gomod"}'` + "\n", "claude": ""}
	files := map[string]string{app: "#!/bin/sh\necho app-protocol\n", "{world}/work/x": "", "{world}/gomod/x": "", "{world}/data/x": ""}
	claude := linksPreflight{Agent: " Claude ", AgentSource: "default", Model: "opus", Effort: "HIGH ", EffortSource: "setting", WorkingDir: "{world}/work"}
	var all []linksScenario
	add := func(name string, with linksPreflight, change func(*linksScenario)) {
		if with.WorkingDir == "" {
			with.WorkingDir = "{world}/work"
		}
		s := linksScenario{Name: "preflight " + name, OS: "linux", Env: map[string]string{"ATTN_WS_PORT": "{port}", "ATTN_INSTANCE": ""}, Files: maps.Clone(files), Machine: maps.Clone(tools), Do: "preflight", With: linksWith(with),
			Pages: map[string]linksPage{"/health": {Body: health}, "/agents": {Body: agents}}}
		if change != nil {
			change(&s)
		}
		all = append(all, s)
	}
	page := func(path string, page linksPage) func(*linksScenario) {
		return func(s *linksScenario) { s.Pages[path] = page }
	}
	healthy := func(old, new string) func(*linksScenario) {
		return page("/health", linksPage{Body: strings.Replace(health, old, new, 1)})
	}
	runs := func(script string) func(*linksScenario) {
		return func(s *linksScenario) { s.Files[app] = "#!/bin/sh\n" + script + "\n" }
	}
	caches := func(script string) func(*linksScenario) {
		return func(s *linksScenario) { s.Machine["go"] = script + "\n" }
	}
	add("that lists agents", claude, nil)
	add("without options", linksPreflight{Agent: "claude"}, nil)
	add("of a plugin's agent", linksPreflight{Agent: "plain", Model: "m", Effort: "e"}, nil)
	add("of a waiting agent", linksPreflight{Agent: "waiting"}, nil)
	add("of an unknown agent", linksPreflight{Agent: "no\"ne", Model: "m"}, nil)
	add("in a folder that is gone", linksPreflight{Agent: "claude", WorkingDir: "{world}/gone"}, nil)
	add("in a file", linksPreflight{Agent: "claude", WorkingDir: "{world}/work/x"}, nil)
	add("of an app elsewhere", linksPreflight{Agent: "claude", AppPath: " {world}/other/app/ "}, nil)
	add("of a daemon that starts", claude, healthy(`"ok"`, `" starting ","headless_tasks":" off "`))
	add("of a daemon that cannot route", claude, healthy(`"ok"`, `"ok","routing_path_error":"no way"`))
	add("of a daemon with a numbered port", claude, healthy(`"{port}"`, "1234567"))
	add("of a daemon with a large port", claude, healthy(`"{port}"`, "1e21"))
	add("of a daemon that says nothing", claude, page("/health", linksPage{Body: "{}"}))
	add("of a daemon that fails", claude, page("/health", linksPage{Status: 500, Body: "no"}))
	add("of a daemon that lists no agents", claude, page("/agents", linksPage{Status: 404}))
	add("of an agent that only the daemon knows", linksPreflight{Agent: "plain"}, page("/agents", linksPage{Status: 404}))
	add("of an app that fits", claude, runs("echo {protocol}"))
	add("of an app without a protocol", claude, runs(""))
	add("of an app that fails", claude, runs("echo no >&2; exit 5"))
	add("without an app", claude, func(s *linksScenario) { delete(s.Files, app) })
	add("with a go that fails", claude, caches("echo no >&2; exit 5"))
	add("with a go that has no caches", claude, caches("echo '{}'"))
	add("with a cache of a relative path", claude, caches(`echo '{"GOCACHE":"a","GOMODCACHE":"{world}/work/x/b"}'`))
	add("with a file for a socket", claude, func(s *linksScenario) { s.Files["{world}/data/attn.sock"] = "" })
	return all
}
