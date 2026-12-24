package rustvalues

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/toolhome"
)

type configCase struct {
	Env     map[string]string `json:"env"`
	Folders []string          `json:"folders"`
	Files   map[string]string `json:"files"`
	Want    map[string]string `json:"want"`
}

const sessionBinary = "$ROOT/app/bin/attn"

const derivedPortOfAgent7 = "27921"

func configCases() map[string]configCase {
	home := func(more ...string) map[string]string {
		env := map[string]string{"HOME": "$ROOT/home", "ATTN_DATA_DIR": "$ROOT/home/.attn"}
		for i := 0; i < len(more); i += 2 {
			env[more[i]] = more[i+1]
		}
		return env
	}
	session := func(more ...string) map[string]string {
		return home(append([]string{"ATTN_SESSION_HOME", "$ROOT/home/.attn", "ATTN_SESSION_BINARY", sessionBinary}, more...)...)
	}
	return map[string]configCase{
		"production": {Env: home()},
		"no home":    {Env: map[string]string{"ATTN_DATA_DIR": "$ROOT/data"}},
		"overrides": {Env: home("XDG_DATA_HOME", " $ROOT/xdg ", "ATTN_ANALYTICS_INGEST_URL", " http://ingest/// ", "ATTN_TYPESAFE_URL", "http://type/", "ATTN_BROUT_LISTEN", " :1 ",
			"ATTN_WS_BIND", " 0.0.0.0 ", "ATTN_WS_PORT", " 12 ", "ATTN_BROWSER_HOST_TOKEN", " t ", "ATTN_CLIENT_TOKEN", " c ", "DEBUG", "info", "ATTN_PPROF", "0.0.0.0:7070", "ATTN_PLUGIN_DIR", " $ROOT/p/../q ", "ATTN_CONFIG_PATH", " $ROOT/c/../d.json ",
			"ATTN_TOOL_HOME", " $ROOT/tools/ ", "ATTN_WRAPPER_PATH", " $ROOT/app/bin/attn ")},
		"files": {Env: home("DEBUG", "1", "ATTN_PPROF", "ON", "ATTN_SCRATCH_TOOL_HOME", "1", "ATTN_TOOL_HOME", " "), Files: map[string]string{
			"$ROOT/home/.attn/browser-host-token": " host\n", "$ROOT/home/.attn/client-token": "client\n",
			"$ROOT/home/.attn/origin.json": `{"worktree":" /w ","other":1}`, "$ROOT/home/.attn/config.json": `{"DB_PATH":"$ROOT/up.db","socket_path":null}`,
		}},
		"files written by hand": {Env: home(), Files: map[string]string{
			"$ROOT/home/.attn/config.json": `{"db_path":"$ROOT/a.db","x":1e400,"DB_PATH":"$ROOT/b.db","db_path":null,"db_path":5,"socket_path":"$ROOT/s"}`,
			"$ROOT/home/.attn/origin.json": `{"worktree":"/a","Worktree":" /b "}`,
		}},
		"files that hold lists": {Env: home(), Files: map[string]string{"$ROOT/home/.attn/config.json": `["$ROOT/a.db"]`, "$ROOT/home/.attn/origin.json": `["/w"]`}},
		"instance": {Env: home("ATTN_INSTANCE", "Agent7", "ATTN_DATA_DIR", "$ROOT/home/.attn-agent7", "ATTN_PPROF", "70000", "DEBUG", "trace"),
			Files: map[string]string{"$ROOT/home/.attn/origin.json": `{"worktree":5}`}},
		"ports": {Env: home("ATTN_INSTANCE", "a1", "ATTN_PPROF", "off", "DEBUG", "warn"), Files: map[string]string{
			"$ROOT/home/.attn-a1/ws-port": " 23456 \n", "$ROOT/home/.attn-a2/ws-port": "23456", "$ROOT/home/.attn-a3/ws-port": "0", "$ROOT/home/.attn-Bad/ws-port": "23456", "$ROOT/home/.attn-dev/ws-port": "23456",
			"$ROOT/home/.attn-agent7": "a file", "$ROOT/home/.attn-other/ws-port": derivedPortOfAgent7,
		}},
		"session, all inside":           {Env: session()},
		"session, socket outside":       {Env: session("ATTN_SOCKET_PATH", "$ROOT/x/attn.sock", "ATTN_PPROF", "0")},
		"session, all outside":          {Env: session("ATTN_DATA_DIR", "$ROOT/other", "ATTN_SOCKET_PATH", "$ROOT/other/attn.sock", "ATTN_DB_PATH", "$ROOT/other/home.db", "ATTN_PPROF", "x:9")},
		"session of an instance":        {Env: session("ATTN_INSTANCE", "agent7", "ATTN_PPROF", "-1")},
		"session, instance is default":  {Env: session("ATTN_INSTANCE", "default", "DEBUG", "debug")},
		"data folder through a link":    {Env: home("ATTN_DATA_DIR", "$ROOT/link/.attn"), Folders: []string{"$ROOT/home/.attn", "$ROOT/link -> home"}},
		"foreign data folder":           {Env: home("ATTN_DATA_DIR", "$ROOT/other", "ATTN_HARNESS_DATA_DIR", "$ROOT/other", "ATTN_HARNESS_NOTEBOOK_ROOT", " $ROOT/other/n/ "), Folders: []string{"$ROOT/other"}},
		"harness inside production":     {Env: home("ATTN_HARNESS_DATA_DIR", "$ROOT/home/.attn/h"), Folders: []string{"$ROOT/home/.attn/h"}},
		"harness holds the instance":    {Env: home("ATTN_INSTANCE", "agent7", "ATTN_HARNESS_DATA_DIR", "$ROOT/home/.attn-agent7"), Folders: []string{"$ROOT/home/.attn-agent7"}},
		"harness is a link":             {Env: home("ATTN_HARNESS_DATA_DIR", "$ROOT/link"), Folders: []string{"$ROOT/other", "$ROOT/link -> other"}},
		"a file where a folder belongs": {Env: home("ATTN_DATA_DIR", "$ROOT/file/x", "ATTN_INSTANCE", "agent7"), Files: map[string]string{"$ROOT/file": ""}},
	}
}

func configAnswers(root string) map[string]string {
	told := func(err error) string { return or("ok", err) }
	instances := []string{"", "default", "dev", " Agent7 ", "bad_name", strings.Repeat("a", 17)}
	pprof, serves := config.PprofAddr()
	want := map[string]string{
		"instance_label":              config.InstanceLabel(),
		"deep_link_scheme":            config.DeepLinkScheme(),
		"data_dir":                    config.DataDir(),
		"config_path":                 config.ConfigPath(),
		"plugin_dir":                  config.PluginDir(),
		"db_path":                     config.DBPath(),
		"socket_path":                 config.SocketPath(),
		"pid_path":                    config.PIDPath(),
		"log_path":                    config.LogPath(),
		"conversations_dir":           config.ConversationsDir(),
		"ws_port":                     config.WSPort(),
		"ws_bind_address":             config.WSBindAddress(),
		"browser_host_token":          config.BrowserHostToken(),
		"client_token":                config.ClientToken(),
		"client_token_path":           config.ClientTokenPath(),
		"debug_level":                 fmt.Sprint(config.DebugLevel()),
		"pprof_addr":                  fmt.Sprintf("%s %t", pprof, serves),
		"analytics_ingest_url":        config.AnalyticsIngestURL(),
		"analytics_ingest_off_reason": config.AnalyticsIngestOffReason(),
		"typesafe_url":                config.TypeSafeURL(),
		"brout_listen":                config.BroutListen(),
		"harness_notebook_root":       config.HarnessNotebookRoot(),
		"instance_origin_worktree":    config.InstanceOriginWorktree(root + "/home/.attn"),
		"session_marker_home":         config.SessionMarkerEnv(root + "/link/.attn")[0],
		"collapse_home":               strings.Join([]string{config.CollapseHome(root + "/home"), config.CollapseHome(root + "/home/x"), config.CollapseHome(root + "/homes")}, " "),
		"validate_instance_routing":   told(config.ValidateInstanceRouting()),
		"validate_daemon_isolation":   told(config.ValidateDaemonIsolation(root + "/else/attn.sock")),
		"validate_session_home":       told(config.ValidateSessionHome()),
		"require_within_harness":      told(config.RequireWithinHarness("notebook", root+"/other/n")),
		"instances_holding_ws_port":   strings.Join(append(config.InstancesHoldingWSPort("23456", "a2"), config.InstancesHoldingWSPort("9849", "x")...), " "),
	}
	foreign, err := config.DataDirIsForeign()
	want["data_dir_is_foreign"] = or(fmt.Sprint(foreign), err)
	if os.Getenv("ATTN_TOOL_HOME")+os.Getenv("ATTN_SCRATCH_TOOL_HOME") != "" {
		tools, err := toolhome.Dir()
		want["toolhome"] = or(tools, err)
	}
	if os.Getenv("ATTN_WRAPPER_PATH") != "" {
		want["active_attn_executable"] = launchenv.ActiveAttnExecutable()
	}
	for _, instance := range instances {
		normalized, err := config.NormalizeInstanceName(instance)
		want["of instance "+instance] = strings.Join([]string{
			or(normalized, err), config.DataDirForInstance(instance), config.SocketPathForInstance(instance), config.WSPortForInstance(instance), config.MockGitHubPortForInstance(instance),
			config.BundleIdentifierForInstance(instance), config.AppNameForInstance(instance), config.DeepLinkSchemeForInstance(instance), config.AppLockPathForInstance(instance),
		}, "\n")
		want["linux app of instance "+instance] = strings.Join([]string{
			config.AppPathForInstance(instance), config.AppExecutableForInstance(instance), config.AppDaemonBinaryForInstance(instance), config.AppCliBinaryForInstance(instance),
			config.BuildIdentityInTree(config.AppPathForInstance(instance)), config.AppLocalDataDirForInstance(instance),
		}, "\n")
	}
	claimed, err := config.ClaimWSPortForInstance("agent7")
	want["zz claim_ws_port"] = or(claimed, err) + " " + config.WSPortForInstance("agent7")
	kept, err := config.KeepWSPortForInstance("a9", "31000")
	want["zz keep_ws_port"] = or(fmt.Sprint(kept), err) + " " + config.WSPortForInstance("a9")
	return want
}

func TestTheRustDaemonsConfigAnswersAsGos(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("the stored paths of the app are Linux's")
	}
	cases := configCases()
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			root, err := filepath.EvalSymlinks(t.TempDir())
			if err != nil {
				t.Fatal(err)
			}
			for _, entry := range os.Environ() {
				variable, value, _ := strings.Cut(entry, "=")
				if strings.HasPrefix(variable, "ATTN_") || variable == "HOME" || variable == "DEBUG" || variable == "XDG_DATA_HOME" {
					t.Setenv(variable, value)
					os.Unsetenv(variable)
				}
			}
			concrete := strings.NewReplacer("$ROOT", root).Replace
			for variable, value := range c.Env {
				t.Setenv(variable, concrete(value))
			}
			plantConfig(t, c, concrete)
			config.ReloadForTesting()
			c.Want = configAnswers(root)
			for question, answer := range c.Want {
				delete(c.Want, question)
				c.Want[question] = strings.NewReplacer(root, "$ROOT", executable(t), "$BINARY").Replace(answer)
			}
			cases[name] = c
		})
	}
	matches(t, "../../rust/attn-foundation/testdata/config.json", cases)
}

func executable(t *testing.T) string {
	path, err := os.Executable()
	if err == nil {
		path, err = filepath.EvalSymlinks(path)
	}
	if err != nil {
		t.Fatal(err)
	}
	return path
}

func plantConfig(t *testing.T, c configCase, concrete func(string) string) {
	files := map[string]string{sessionBinary: "#!/bin/sh"}
	for path, content := range c.Files {
		files[path] = content
	}
	for _, folder := range c.Folders {
		if link, to, ok := strings.Cut(concrete(folder), " -> "); ok {
			if err := os.Symlink(to, link); err != nil {
				t.Fatal(err)
			}
		} else if err := os.MkdirAll(link, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	for path, content := range files {
		path = concrete(path)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(concrete(content)), 0o755); err != nil {
			t.Fatal(err)
		}
	}
}
