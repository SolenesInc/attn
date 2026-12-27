package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"maps"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
)

const syntheticUser = "sdk-parity"

const entrypoint = "attn"

// sdkEntrypoint is the entrypoint the SDK sets when its caller sets none.
const sdkEntrypoint = "sdk-ts"

type refusingProxy struct {
	server *http.Server
	addr   string
	mu     sync.Mutex
	log    *os.File
}

func startRefusingProxy(logPath string) (*refusingProxy, error) {
	log, err := os.Create(logPath)
	if err != nil {
		return nil, err
	}
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		log.Close()
		return nil, err
	}
	p := &refusingProxy{addr: listener.Addr().String(), log: log}
	p.server = &http.Server{Handler: http.HandlerFunc(p.refuse)}
	go p.server.Serve(listener)
	return p, nil
}

func (p *refusingProxy) refuse(w http.ResponseWriter, r *http.Request) {
	p.mu.Lock()
	fmt.Fprintf(p.log, "%s %s\n", r.Method, r.Host)
	p.mu.Unlock()
	http.Error(w, "sdk-parity refuses every host", http.StatusForbidden)
}

func (p *refusingProxy) Close() error {
	p.server.Close()
	return p.log.Close()
}

func refusedHosts(logPath string) ([]string, error) {
	lines, err := readLines(logPath)
	if err != nil {
		return nil, err
	}
	var hosts []string
	for _, line := range lines {
		if strings.TrimSpace(line) != "" {
			hosts = append(hosts, line)
		}
	}
	return hosts, nil
}

// runsDir is outside HOME because the CLI reads every .claude folder above its cwd as a project's:
// a run under ~/.cache saw the user's own ~/.claude skills in its initialize answer.
func runsDir() string {
	return filepath.Join(os.TempDir(), "attn-sdk-parity", "runs")
}

func baseEnv(root, apiURL, proxyAddr, pathDirs string) []string {
	home := filepath.Join(root, "home")
	proxy := "http://" + proxyAddr
	return []string{
		"PATH=" + pathDirs,
		"HOME=" + home,
		"USER=" + syntheticUser,
		"CLAUDE_CONFIG_DIR=" + filepath.Join(home, ".claude"),
		"ANTHROPIC_CONFIG_DIR=" + filepath.Join(home, ".anthropic"),
		"ANTHROPIC_BASE_URL=" + apiURL,
		"ANTHROPIC_API_KEY=" + fakeclaudeapi.APIKey,
		"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
		"DISABLE_AUTOUPDATER=1",
		"HTTPS_PROXY=" + proxy,
		"HTTP_PROXY=" + proxy,
		"https_proxy=" + proxy,
		"http_proxy=" + proxy,
		"NO_PROXY=127.0.0.1,localhost",
		"no_proxy=127.0.0.1,localhost",
		"CLAUDE_CODE_ENTRYPOINT=" + entrypoint,
	}
}

// attnChatAgentEnv stands for the ATTN_ variables launchenv.Agent gives every chat agent, with fixed values; the
// credential is the one the attn MCP server's Bearer header expands.
var attnChatAgentEnv = []string{
	"ATTN_INSIDE_APP=1",
	"ATTN_AGENT=claude",
	"ATTN_TERMINAL_ID=chat/sdk-parity",
	"ATTN_AGENT_CREDENTIAL=sdk-parity-credential",
}

// familyEnv is the base environment of a family's runs: attn-chat runs add the variables of attn's chat agents.
func familyEnv(family string, base []string) []string {
	if family != "attn-chat" {
		return base
	}
	return append(slices.Clone(base), attnChatAgentEnv...)
}

// isolationKeys are the base variables an env option must keep, as "$parent:<name>": without them the CLI would
// read the user's own HOME and reach hosts the proxy does not refuse. The entrypoint and USER are free to change.
func isolationKeys() []string {
	var keys []string
	for _, kv := range baseEnv("", "", "", "") {
		key, _, _ := strings.Cut(kv, "=")
		if key != "CLAUDE_CODE_ENTRYPOINT" && key != "USER" {
			keys = append(keys, key)
		}
	}
	return keys
}

// parentEnv is the environment the driver runs in: base with a scenario's parentEnv set over it. It may replace the
// entrypoint or USER, never an isolation key.
func parentEnv(base []string, extra map[string]string) ([]string, error) {
	env := slices.Clone(base)
	for _, key := range slices.Sorted(maps.Keys(extra)) {
		if slices.Contains(isolationKeys(), key) {
			return nil, fmt.Errorf("parentEnv.%s would replace an isolation variable of the base environment", key)
		}
		env = slices.DeleteFunc(env, func(kv string) bool { return strings.HasPrefix(kv, key+"=") })
		env = append(env, key+"="+extra[key])
	}
	return env, nil
}

func nodeBinary() (string, error) {
	real, err := exec.Command("node", "-p", "process.execPath").Output()
	if err != nil {
		return "", fmt.Errorf("node -p process.execPath: %w", err)
	}
	return strings.TrimSpace(string(real)), nil
}

func basePath() (string, error) {
	node, err := nodeBinary()
	if err != nil {
		return "", err
	}
	return filepath.Dir(node) + ":/usr/local/bin:/usr/bin:/bin", nil
}

func isolatedVersion(cli string) (string, error) {
	root, err := os.MkdirTemp("", "sdk-parity-version-")
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(root)
	if err := os.MkdirAll(filepath.Join(root, "home", ".claude"), 0o700); err != nil {
		return "", err
	}
	refusedLog := filepath.Join(root, "refused-hosts.log")
	proxy, err := startRefusingProxy(refusedLog)
	if err != nil {
		return "", err
	}
	defer proxy.Close()
	path, err := basePath()
	if err != nil {
		return "", err
	}
	cmd := exec.Command(cli, "--version")
	cmd.Env = baseEnv(root, "http://127.0.0.1:9", proxy.addr, path)
	cmd.Dir = root
	out, err := cmd.Output()
	if err != nil {
		return "", fmt.Errorf("%s --version: %w", cli, err)
	}
	if refused, err := refusedHosts(refusedLog); err != nil || len(refused) > 0 {
		return "", fmt.Errorf("%s --version tried to reach %v (%v)", cli, refused, err)
	}
	version, _, _ := strings.Cut(strings.TrimSpace(string(out)), " ")
	return version, nil
}

type pin struct {
	SDK   string `json:"sdk"`
	CLI   string `json:"cli"`
	Floor string `json:"floor,omitempty"`
}

var repoRoot = sync.OnceValue(func() string {
	out, err := exec.Command("git", "rev-parse", "--show-toplevel").Output()
	if err != nil {
		fail("sdk-parity runs inside the attn repository: " + err.Error())
	}
	return strings.TrimSpace(string(out))
})

func corpusDir() string {
	return filepath.Join(repoRoot(), "internal", "sdkparity", "corpus")
}

func readPin() (pin, error) {
	data, err := os.ReadFile(filepath.Join(corpusDir(), "pin.json"))
	if err != nil {
		return pin{}, err
	}
	var p pin
	return p, json.Unmarshal(data, &p)
}

func readLines(path string) ([]string, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	var lines []string
	scanner := bufio.NewScanner(file)
	scanner.Buffer(make([]byte, 0, 1<<20), 1<<30)
	for scanner.Scan() {
		lines = append(lines, scanner.Text())
	}
	return lines, scanner.Err()
}
