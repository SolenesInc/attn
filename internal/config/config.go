package config

import (
	"encoding/json"
	"errors"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"testing"
)

type configFile struct {
	DBPath     string `json:"db_path"`
	SocketPath string `json:"socket_path"`
}

var (
	loadedConfig configFile
	configLoaded bool
	configMu     sync.RWMutex
)

func ensureConfigLoaded() {
	configMu.RLock()
	loaded := configLoaded
	configMu.RUnlock()
	if !loaded {
		loadConfig()
	}
}

func loadConfig() {
	configMu.Lock()
	defer configMu.Unlock()

	loadedConfig = configFile{}
	configLoaded = true

	configPath := os.Getenv("ATTN_CONFIG_PATH")
	if configPath == "" {
		configPath = filepath.Join(attnDir(), "config.json")
	}

	data, err := os.ReadFile(configPath)
	if err != nil {
		return
	}

	json.Unmarshal(data, &loadedConfig)
}

func ReloadForTesting() {
	loadConfig()
}

var instanceNamePattern = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^[a-z0-9][a-z0-9-]{0,15}$`)
})

func Instance() string {
	raw := strings.TrimSpace(os.Getenv("ATTN_INSTANCE"))
	if raw == "" {
		return ""
	}
	normalized := strings.ToLower(raw)
	if !instanceNamePattern().MatchString(normalized) {
		return ""
	}
	return normalized
}

func ValidateInstance() error {
	raw := os.Getenv("ATTN_INSTANCE")
	if err := ValidateInstanceName(raw); err != nil {
		return fmt.Errorf("invalid ATTN_INSTANCE=%q: must match ^[a-z0-9][a-z0-9-]{0,15}$", strings.TrimSpace(raw))
	}
	return nil
}

func InstanceLabel() string {
	if p := Instance(); p != "" {
		return p
	}
	return "default"
}

func ValidateInstanceName(name string) error {
	trimmed := strings.TrimSpace(name)
	if trimmed == "" {
		return nil
	}
	normalized := strings.ToLower(trimmed)
	if !instanceNamePattern().MatchString(normalized) {
		return fmt.Errorf("invalid instance name %q: must match ^[a-z0-9][a-z0-9-]{0,15}$", name)
	}
	return nil
}

func NormalizeInstanceName(name string) (string, error) {
	if err := ValidateInstanceName(name); err != nil {
		return "", err
	}
	canonical := strings.ToLower(strings.TrimSpace(name))
	if canonical == "default" {
		canonical = ""
	}
	return canonical, nil
}

func attnDir() string {
	if override := strings.TrimSpace(os.Getenv("ATTN_DATA_DIR")); override != "" {
		return filepath.Clean(override)
	}
	requireExplicitDataDirUnderTest()
	return defaultAttnDir(Instance())
}

func requireExplicitDataDirUnderTest() {
	if testing.Testing() && strings.TrimSpace(os.Getenv("ATTN_DATA_DIR")) == "" {
		panic("config: ATTN_DATA_DIR is not set under go test — tests must never resolve the real data dir. " +
			"Call config.ScopeTestEnvironment(dir) (or testworld.Main(m)) in TestMain, or t.Setenv per-test. " +
			"Never redirect HOME to work around this.")
	}
}

func ScopeTestEnvironment(dataDir string) {
	if !testing.Testing() {
		panic("config.ScopeTestEnvironment is test-only")
	}
	os.Setenv("ATTN_DATA_DIR", dataDir)
	os.Unsetenv("ATTN_DB_PATH")
	os.Unsetenv("ATTN_SOCKET_PATH")
	os.Unsetenv("ATTN_CONFIG_PATH")
	os.Unsetenv("ATTN_PLUGIN_DIR")
	os.Unsetenv("ATTN_CLIENT_TOKEN")
	os.Unsetenv("ATTN_PPROF")
	os.Unsetenv(AnalyticsIngestURLEnv)
	os.Unsetenv(TypeSafeURLEnv)
	os.Unsetenv(BroutListenEnv)
	os.Setenv(TestKeychainEnv, NoKeychain)
	unsetInheritedCaller()
	unsetInheritedGitConfig()
}

func unsetInheritedCaller() {
	for _, name := range SessionScopedEnv {
		os.Unsetenv(name)
	}
}

func unsetInheritedGitConfig() {
	os.Unsetenv("GIT_CONFIG_PARAMETERS")
	for _, entry := range os.Environ() {
		name, _, _ := strings.Cut(entry, "=")
		if name == "GIT_CONFIG_COUNT" || strings.HasPrefix(name, "GIT_CONFIG_KEY_") || strings.HasPrefix(name, "GIT_CONFIG_VALUE_") {
			os.Unsetenv(name)
		}
	}
}

func defaultAttnDir(instance string) string {
	home, err := os.UserHomeDir()
	base := "/tmp/.attn"
	if err == nil {
		base = filepath.Join(home, ".attn")
	}
	if instance != "" {
		return base + "-" + instance
	}
	return base
}

// TestKeychainEnv points the daemon at a test's fake keychain by its URL, or at none with NoKeychain, so a test never
// reaches the machine's own keychain.
const (
	TestKeychainEnv = "ATTN_TEST_KEYCHAIN"
	NoKeychain      = "none"
)

const (
	AnalyticsIngestURLEnv = "ATTN_ANALYTICS_INGEST_URL"
	CloudURLEnv           = "ATTN_CLOUD_URL"
	TypeSafeURLEnv        = "ATTN_TYPESAFE_URL"
	BroutListenEnv        = "ATTN_BROUT_LISTEN"
	PairingLifetimeEnv    = "ATTN_PAIRING_LIFETIME"
)

func DataDir() string {
	return attnDir()
}

func ConfigPath() string {
	if envPath := strings.TrimSpace(os.Getenv("ATTN_CONFIG_PATH")); envPath != "" {
		return filepath.Clean(envPath)
	}
	return filepath.Join(attnDir(), "config.json")
}

func PluginDir() string {
	if envPath := strings.TrimSpace(os.Getenv("ATTN_PLUGIN_DIR")); envPath != "" {
		return envPath
	}
	return filepath.Join(attnDir(), "plugins")
}

func DataDirForInstance(instance string) string {
	home, err := os.UserHomeDir()
	base := "/tmp/.attn"
	if err == nil {
		base = filepath.Join(home, ".attn")
	}
	p := strings.ToLower(strings.TrimSpace(instance))
	if p == "" || p == "default" {
		return base
	}
	if !instanceNamePattern().MatchString(p) {
		return base
	}
	return base + "-" + p
}

func SocketPathForInstance(instance string) string {
	return filepath.Join(DataDirForInstance(instance), "attn.sock")
}

func DBPath() string {
	if envPath := os.Getenv("ATTN_DB_PATH"); envPath != "" {
		return envPath
	}

	ensureConfigLoaded()
	configMu.RLock()
	configPath := loadedConfig.DBPath
	configMu.RUnlock()
	if configPath != "" {
		return configPath
	}

	return filepath.Join(attnDir(), "home.db")
}

func SocketPath() string {
	if envPath := os.Getenv("ATTN_SOCKET_PATH"); envPath != "" {
		return envPath
	}

	ensureConfigLoaded()
	configMu.RLock()
	configPath := loadedConfig.SocketPath
	configMu.RUnlock()
	if configPath != "" {
		return configPath
	}

	return filepath.Join(attnDir(), "attn.sock")
}

const (
	sessionHomeEnv   = "ATTN_SESSION_HOME"
	sessionBinaryEnv = "ATTN_SESSION_BINARY"
)

var SessionScopedEnv = []string{
	sessionHomeEnv, sessionBinaryEnv,
	"ATTN_TERMINAL_ID", "ATTN_SESSION_ID", "ATTN_AGENT", "ATTN_INSIDE_APP", "ATTN_WRAPPER_PATH",
	"ATTN_AGENT_CREDENTIAL", "ATTN_CLAUDE_MOD_SOCKET", "ATTN_RUNTIME_LIFECYCLE",
	"ATTN_HOST", "ATTN_PTY_HOST_NAME", "ATTN_CODEX_SHARED_PROFILE", "ATTN_OPENCODE_PROFILE",
}

func CanonicalRuntimePath(path string) (string, error) {
	trimmed := strings.TrimSpace(path)
	if trimmed == "" {
		return "", nil
	}
	absolute, err := filepath.Abs(trimmed)
	if err != nil {
		return "", err
	}
	absolute = filepath.Clean(absolute)

	existing := absolute
	var missing []string
	for {
		resolved, err := filepath.EvalSymlinks(existing)
		if err == nil {
			for i := len(missing) - 1; i >= 0; i-- {
				resolved = filepath.Join(resolved, missing[i])
			}
			return filepath.Clean(resolved), nil
		}
		if !errors.Is(err, os.ErrNotExist) {
			return "", err
		}
		parent := filepath.Dir(existing)
		if parent == existing {
			return absolute, nil
		}
		missing = append(missing, filepath.Base(existing))
		existing = parent
	}
}

func WSPort() string {
	port := strings.TrimSpace(os.Getenv("ATTN_WS_PORT"))
	if port != "" {
		return port
	}
	return WSPortForInstance(Instance())
}

func instanceFNV(instance string) uint32 {
	h := fnv.New32a()
	h.Write([]byte(instance))
	return h.Sum32()
}

func BrowserHostToken() string {
	if token := strings.TrimSpace(os.Getenv("ATTN_BROWSER_HOST_TOKEN")); token != "" {
		return token
	}
	data, err := os.ReadFile(filepath.Join(attnDir(), "browser-host-token"))
	if err != nil {
		return ""
	}
	return strings.TrimSpace(string(data))
}

const DefaultPprofPort = 6060
