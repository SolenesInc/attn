package opencode

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"

	"github.com/victorarias/attn/internal/harness"
)

const (
	ProfileEnv       = "ATTN_OPENCODE_PROFILE"
	ConversationEnv  = "OPENCODE_SESSION_ID"
	serverToolPrefix = "opencode:"
	conversationMeta = "ai.opencode/sessionID"
	// toolCallLimit is past the longest an attn tool waits for its answer, so OpenCode never gives up on a call attn still serves.
	toolCallLimit = 600_000
)

func toolSubject(profile string) string { return serverToolPrefix + profile }

func (adapter) OwnsCredential(subject string) bool {
	return strings.HasPrefix(subject, serverToolPrefix)
}

func (adapter) Authenticate(subject string, _ http.Header) (harness.SessionID, string, bool, error) {
	return "", "OpenCode server of profile " + strings.TrimPrefix(subject, serverToolPrefix), true, nil
}

func (a adapter) IdentifyCall(subject string, meta json.RawMessage) (harness.SessionID, string, *harness.Refusal) {
	profile := strings.TrimPrefix(subject, serverToolPrefix)
	var named map[string]any
	_ = json.Unmarshal(meta, &named)
	conversation, _ := named[conversationMeta].(string)
	if conversation = strings.TrimSpace(conversation); conversation == "" {
		return "", "OpenCode server of profile " + profile, &harness.Refusal{Code: "no_conversation", Message: "the call's _meta names no OpenCode conversation in " + conversationMeta, Fix: "Call the tool from an OpenCode conversation; OpenCode names it in _meta."}
	}
	who := "OpenCode conversation " + conversation
	session, _ := a.r.caller(profile, conversation)
	if session == "" {
		return "", who, &harness.Refusal{Code: "no_session", Message: fmt.Sprintf("no session of profile %s holds OpenCode conversation %s", profile, conversation), Fix: "Call the tool from a conversation that an attn session shows."}
	}
	return session, who, nil
}

func (a adapter) ResolveCaller(caller string) (harness.SessionID, harness.TerminalID, string, bool) {
	c, ok := harness.ParseServerCaller(harness.TerminalID(caller))
	if !ok || c.Variable != ConversationEnv || c.Scope == "" {
		return "", "", "", false
	}
	session, view := a.r.caller(c.Scope, strings.TrimSpace(c.Conversation))
	return session, view, c.Scope, true
}

// caller is the session that conversation, or the root it runs under, belongs to, and the terminal showing that root.
func (r *runtime) caller(profile, conversation string) (harness.SessionID, harness.TerminalID) {
	at, ok := r.server(profile).endpoint()
	if !ok || conversation == "" {
		return "", ""
	}
	root, err := rootOf(context.Background(), at, conversation, map[string]string{})
	if err != nil {
		r.host.Logf("opencode: find the conversation a tool call of %s in profile %s runs under: %v", conversation, profile, err)
		return "", ""
	}
	view := r.showing(profile, root)
	if view != "" {
		if s, ok := r.host.Sessions().Showing(view); ok && r.launched(s) {
			return s, view
		}
	}
	if s := r.host.Sessions().Holder(profile, root); s != "" && r.launched(s) {
		return s, view
	}
	return "", view
}

func (r *runtime) showing(profile, root string) harness.TerminalID {
	r.mu.Lock()
	defer r.mu.Unlock()
	for t, v := range r.views {
		if v.profile == profile && v.shows == root {
			return t
		}
	}
	return ""
}

// mcpServers are the plugins' MCP servers and attn's own tools as OpenCode's config names them. A plugin's ${NAME}
// stays a reference that OpenCode reads from its own environment, so no secret is written into the server's config.
func (r *runtime) mcpServers(profile string) map[string]any {
	servers := map[string]any{}
	for _, s := range r.host.PluginMCPServers() {
		if s.Name == "" || strings.EqualFold(s.Name, "attn") {
			continue
		}
		switch {
		case s.URL != "":
			servers[s.Name] = map[string]any{"type": "remote", "url": s.URL, "headers": envRefs(s.Headers)}
		case s.Command != "":
			servers[s.Name] = map[string]any{"type": "local", "command": append([]string{s.Command}, s.Args...), "environment": envRefs(s.Env)}
		}
	}
	if tools, ok := r.host.ServerTools(toolSubject(profile)); ok {
		servers["attn"] = map[string]any{"type": "remote", "url": tools.URL, "headers": map[string]string{"Authorization": "Bearer " + tools.Credential},
			"oauth": false, "codemode": false, "timeout": map[string]int{"execution": toolCallLimit}}
	}
	return servers
}

func envRefs(values map[string]string) map[string]string {
	out := make(map[string]string, len(values))
	for k, v := range values {
		out[k] = harness.ExpandEnvTemplate(v, func(name string) string { return "{env:" + name + "}" })
	}
	return out
}
