package harness

import (
	"os"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/launchenv"
)

const ServerCallerPrefix = "server-env:"

type CallerEnv struct {
	Scope        string
	Conversation string
}

type ServerCaller struct{ Variable, Scope, Conversation string }

func (c ServerCaller) Terminal() TerminalID {
	variable := c.Variable
	if c.Scope != "" {
		variable += "@" + c.Scope
	}
	return TerminalID(ServerCallerPrefix + variable + ":" + c.Conversation)
}

const chatAnchorPrefix = "chat/"

// ChatAnchor names chat s where a terminal names a terminal session: its monitor's key and its agent's caller id.
func ChatAnchor(s SessionID) TerminalID { return TerminalID(chatAnchorPrefix + string(s)) }

func ChatOfAnchor(t TerminalID) (SessionID, bool) {
	s, ok := strings.CutPrefix(string(t), chatAnchorPrefix)
	return SessionID(s), ok && s != ""
}

func ParseServerCaller(t TerminalID) (ServerCaller, bool) {
	rest, ok := strings.CutPrefix(strings.TrimSpace(string(t)), ServerCallerPrefix)
	if !ok {
		return ServerCaller{}, false
	}
	named, conversation, ok := strings.Cut(rest, ":")
	if !ok {
		return ServerCaller{}, false
	}
	variable, scope, _ := strings.Cut(named, "@")
	return ServerCaller{Variable: variable, Scope: scope, Conversation: conversation}, true
}

func CallerEnvKeys(callers ...CallerEnv) []string {
	var keys []string
	add := func(k string) {
		if k != "" && !slices.Contains(keys, k) {
			keys = append(keys, k)
		}
	}
	for _, c := range callers {
		add(c.Scope)
		add(c.Conversation)
	}
	return keys
}

func TerminalFromEnv(callers ...CallerEnv) TerminalID {
	id, _ := ResolveTerminalFromEnv(callers...)
	return id
}

func ResolveTerminalFromEnv(callers ...CallerEnv) (TerminalID, error) {
	if id := os.Getenv("ATTN_TERMINAL_ID"); id != "" {
		return TerminalID(id), nil
	}
	for _, c := range callers {
		if c.Scope == "" || c.Conversation == "" {
			continue
		}
		if scope := os.Getenv(c.Scope); scope != "" {
			conversation := strings.TrimSpace(os.Getenv(c.Conversation))
			if conversation == "" {
				return "", nil
			}
			return ServerCaller{Variable: c.Conversation, Scope: scope, Conversation: conversation}.Terminal(), nil
		}
	}
	return TerminalID(os.Getenv("ATTN_SESSION_ID")), nil
}

// UserEnv is the environment a program the user starts from their shell sees: attn's own, under the login shell's,
// as a session gets it. A daemon started by launchd, systemd or attn daemon ensure has only its birth environment, so
// what the user's shell profile sets reaches the daemon's own reads through here.
func UserEnv(h Host) []string {
	if h == nil {
		return os.Environ()
	}
	return launchenv.MergeEnvironment(os.Environ(), h.LoginEnv())
}
