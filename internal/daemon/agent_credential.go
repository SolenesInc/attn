package daemon

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

const agentKeyFile = "agent-key"

const agentKeyBytes = 32

type agentKey []byte

func (d *Daemon) agentKey() (agentKey, error) {
	d.agentKeyMu.Lock()
	defer d.agentKeyMu.Unlock()
	if d.loadedAgentKey != nil {
		return d.loadedAgentKey, nil
	}
	key, replaced, err := loadAgentKey(filepath.Join(d.dataRoot, agentKeyFile))
	if err != nil {
		return nil, fmt.Errorf("attn cannot read its key for agent tools: %w", err)
	}
	if replaced {
		d.logf("agent tools: %s held no key, so attn replaced it with a new one", agentKeyFile)
	}
	d.loadedAgentKey = key
	return key, nil
}

func loadAgentKey(path string) (key agentKey, replaced bool, err error) {
	data, err := os.ReadFile(path)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return nil, false, err
	}
	found := err == nil
	if found {
		if secret, err := hex.DecodeString(strings.TrimSpace(string(data))); err == nil && len(secret) == agentKeyBytes {
			return secret, false, nil
		}
	}
	key, err = writeAgentKey(path)
	return key, found, err
}

func writeAgentKey(path string) (agentKey, error) {
	key := make(agentKey, agentKeyBytes)
	if _, err := rand.Read(key); err != nil {
		return nil, err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return nil, err
	}
	draft, err := os.CreateTemp(filepath.Dir(path), agentKeyFile+".*")
	if err != nil {
		return nil, err
	}
	defer os.Remove(draft.Name())
	_, err = draft.WriteString(hex.EncodeToString(key))
	if err = errors.Join(err, draft.Sync(), draft.Close()); err != nil {
		return nil, err
	}
	return key, os.Rename(draft.Name(), path)
}

type agentCredentialKind byte

const (
	credentialTerminal agentCredentialKind = 't'
	credentialServer   agentCredentialKind = 's'
	credentialChat     agentCredentialKind = 'c'
)

type agentCredential struct {
	kind agentCredentialKind
	name string
}

func (k agentKey) sign(c agentCredential) string {
	subject := string(c.kind) + "." + c.name
	mac := hmac.New(sha256.New, k)
	mac.Write([]byte(subject))
	return subject + "." + hex.EncodeToString(mac.Sum(nil))
}

func (k agentKey) verify(token string) (agentCredential, error) {
	subject, signature, signed := cutLast(token, ".")
	kind, name, named := strings.Cut(subject, ".")
	c := agentCredential{name: name}
	if len(kind) == 1 {
		c.kind = agentCredentialKind(kind[0])
	}
	if !signed || !named || name == "" || (c.kind != credentialTerminal && c.kind != credentialServer && c.kind != credentialChat) {
		return agentCredential{}, fmt.Errorf("the bearer token, %d bytes, is not an agent credential", len(token))
	}
	if want := k.sign(c); !hmac.Equal([]byte(want[len(subject)+1:]), []byte(signature)) {
		return agentCredential{}, fmt.Errorf("the bearer token for %s is not signed by this daemon's agent key", subject)
	}
	return c, nil
}

func cutLast(s, sep string) (string, string, bool) {
	i := strings.LastIndex(s, sep)
	if i < 0 {
		return s, "", false
	}
	return s[:i], s[i+len(sep):], true
}

func (d *Daemon) agentToolsURL() string {
	return "http://" + net.JoinHostPort("127.0.0.1", config.WSPort()) + "/mcp"
}

func (d *Daemon) agentTools(t harness.TerminalID) *harness.AgentTools {
	return d.agentToolsFor(agentCredential{kind: credentialTerminal, name: string(protocol.TrimID(protocol.TerminalID(t)))})
}

func (d *Daemon) agentToolsServed() bool {
	_, err := d.agentKey()
	return err == nil
}

func (d *Daemon) carriesAgentTools(agent string, kind harness.Kind) bool {
	return d.agentToolsServed() && d.factsOrNone(agent, kind).AgentTools
}

func (d *Daemon) sessionCarriesAgentTools(id protocol.SessionID) bool {
	intent, launched := d.store.LaunchIntent(id)
	return launched && intent.AgentTools && d.agentToolsServed()
}

func (d *Daemon) addressCarriesAgentTools(a who.Address) bool {
	holder, memberID, err := d.inboxRecipient(a)
	if err != nil {
		return false
	}
	if holder != nil {
		return d.sessionCarriesAgentTools(holder.ID)
	}
	if memberID == "" {
		return false
	}
	member, _, err := d.crewMember(memberID)
	return err == nil && d.carriesAgentTools(member.Harness(), member.SessionKind())
}

func (d *Daemon) agentToolsFor(c agentCredential) *harness.AgentTools {
	key, err := d.agentKey()
	if err != nil {
		return nil
	}
	return &harness.AgentTools{URL: d.agentToolsURL(), Credential: key.sign(c)}
}
