package daemon_test

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/rustvalues"
)

func TestThePluginsOfTheRustDaemon(t *testing.T) {
	root := t.TempDir()
	must := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	must(os.MkdirAll(filepath.Join(root, "checkout", "deps", "one"), 0o755))
	must(os.Mkdir(filepath.Join(root, "checkout", ".git"), 0o755))
	must(os.Symlink("deps", filepath.Join(root, "checkout", "linked")))
	for name, content := range map[string]string{"source": "same", "checkout/copied": "same", "checkout/changed": "other"} {
		must(os.WriteFile(filepath.Join(root, name), []byte(content), 0o644))
	}
	hello := func(params string) string {
		return `{"jsonrpc":"2.0","id":1,"method":"hello","params":` + params + `}`
	}
	questions := map[string][]string{
		"first_frame": {
			`{"cmd":"query"}`, `{}`, `{"id":4}`, `{"jsonrpc":2,"method":"hello"}`, `{"jsonrpc":null,"method":null}`,
			`{"method":"hello","id":1}`, `{"jsonrpc":"1.0","id":"a","method":"hello"}`, `{"jsonrpc":"2.0","id":2}`,
			`{"jsonrpc":"2.0","id":3,"method":"driver.register"}`, `{"jsonrpc":"2.0","method":"hello"}`,
			`{"jsonrpc":"2.0","id":null,"method":"hello","params":{"name":"a","attn_api_version":7,"generation":1}}`,
			`{"jsonrpc":"2.0","id":{"a" : 1},"method":"hello","params":{"name":" a ","version":"1","attn_api_version":7,"generation":18446744073709551615}}`,
			hello(`null`), hello(`[]`), hello(`{}`), hello(`{"name":" "}`), hello(`{"name":7}`), hello(`{"name":"a","attn_api_version":"7"}`),
			hello(`{"name":"a"}`), hello(`{"name":"a","attn_api_version":6}`), hello(`{"name":"a","attn_api_version":7}`),
			hello(`{"name":"a","attn_api_version":7,"generation":-1}`),
			hello(`{"name":"a","attn_api_version":7,"generation":3,"surfaces":null,"surface_timeouts_ms":null}`),
			hello(`{"name":"a","attn_api_version":7,"generation":3,"surfaces":["x"],"surface_timeouts_ms":{"x":1,"y":null}}`),
		},
		"surfaces": {
			`{}`, `{"surfaces":["", " "]}`, `{"surfaces":["worktree.create"," worktree.create ","worktree.delete","worktree.before_create","worktree.after_create"]}`,
			`{"surfaces":["worktree.capture","worktree.restore"]}`, `{"surfaces":["worktree.capture"]}`, `{"surfaces":["worktree.restore"]}`,
			`{"surfaces":["worktree.made","worktree.created"]}`, `{"surfaces":["Worktree.create"]}`,
			`{"surfaces":["worktree.create"],"timeouts":{"worktree.create":1}}`, `{"surfaces":["worktree.create"],"timeouts":{"worktree.create":1800000}}`,
			`{"surfaces":["worktree.create"],"timeouts":{"worktree.create":1800001}}`, `{"surfaces":["worktree.create"],"timeouts":{"worktree.create":0}}`,
			`{"surfaces":["worktree.create"],"timeouts":{"worktree.create":-5}}`, `{"surfaces":["worktree.create"],"timeouts":{"worktree.create":null}}`,
			`{"surfaces":["worktree.create"],"timeouts":{"worktree.delete":5}}`, `{"surfaces":["worktree.create"],"timeouts":{" worktree.create":5}}`,
		},
		"agent": {
			"", " ", "pi", " Pi ", "9lives", "-pi", "_pi", "p-i_9", "p i", "p.i", "é", "K", "pi\n",
		},
		"capabilities": {
			`{}`, `null`, `{"resume":true,"yolo":false,"initial_prompt":null}`, `{" Resume ":true}`, `{"fly":true}`, `{"fly":false}`,
			`{"attributed_input":true}`, `{"attributed_input":false}`, `{"attributed_input":true,"message_delivery":true}`,
			`{"safe_during_question":true,"message_delivery":false}`, `{"compaction":true}`, `{"compaction":true,"safe_during_question":true}`,
			`{"resume_availability":true,"classifier":true,"state_reporting":true,"pending_approval":true,"model_pin":true,"model_discovery":true,"effort_pin":true,"model_efforts":true,"launch_instructions":true,"pull_request_reporting":true,"agent_tools":true}`,
		},
		"skill_dirs": {
			`{}`, `{"default_home":".pi"}`, `{"default_home":"/opt/pi/"}`, `{"default_home":"."}`, `{"default_home":"../pi"}`, `{"default_home":".."}`,
			`{"default_home":"a/../../pi"}`, `{"default_home":"..pi"}`, `{"default_home":"a/.."}`, `{"home_env":"SET"}`,
			`{"home_env":"SET","default_home":".pi"}`, `{"home_env":"BLANK","default_home":".pi"}`, `{"home_env":"PADDED","default_home":".pi"}`,
			`{"home_env":"RELATIVE","default_home":".pi"}`, `{"home_env":"UNSET","default_home":".pi"}`, `{"home_env":"_A9","default_home":".pi"}`,
			`{"home_env":"9A","default_home":".pi"}`, `{"home_env":"A-B","default_home":".pi"}`, `{"home_env":"É","default_home":".pi"}`,
		},
		"log_value": {
			"", " ", "four", "five5", "five5 ", "sixsix", "éé1", "ééé",
		},
		"rebuildable": {
			`{}`, `{"path":"."}`, `{"path":".."}`, `{"path":"../deps"}`, `{"path":"/deps"}`, `{"path":".git"}`, `{"path":".git/hooks"}`, `{"path":"a/../.git"}`,
			`{"path":"..deps"}`, `{"path":".github"}`, `{"path":"deps"}`, `{"path":"deps/"}`, `{"path":"deps/one"}`, `{"path":"linked"}`, `{"path":"linked/one"}`,
			`{"path":"gone"}`, `{"path":"gone/below"}`, `{"path":"copied"}`, `{"path":"copied/below"}`, `{"path":"copied","from":"ROOT/source"}`,
			`{"path":"changed","from":"ROOT/source"}`, `{"path":"gone","from":"ROOT/source"}`, `{"path":"copied","from":"ROOT/gone"}`,
			`{"path":"copied","from":"source"}`, `{"path":"copied","from":"ROOT/checkout/copied"}`, `{"path":"linked/one","from":"ROOT/source"}`,
		},
	}
	values := map[string]map[string]string{}
	for rule, answer := range daemon.PluginRules(t, root) {
		values[rule] = map[string]string{}
		for _, question := range questions[rule] {
			values[rule][question] = answer(question)
		}
	}
	rustvalues.Matches(t, "../../rust/attnd/testdata/plugins.json", values)
}
