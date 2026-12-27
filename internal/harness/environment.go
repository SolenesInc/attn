package harness

import (
	"os"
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

func ChatAnchor(s SessionID) TerminalID { return TerminalID(chatAnchorPrefix + string(s)) }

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

func UserEnv(h Host) []string {
	if h == nil {
		return os.Environ()
	}
	return launchenv.MergeEnvironment(os.Environ(), h.LoginEnv())
}
