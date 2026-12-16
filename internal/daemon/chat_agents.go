package daemon

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/harness/builtin"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
)

// chatAgents are the chat log and the harness hosts of the daemon's chats over ACP. Neither exists until a chat
// asks for it, which only happens while chat_agents_enabled is on.
type chatAgents struct {
	mu        sync.Mutex
	hosts     *harnesshost.Hosts
	log       *chatlog.Log
	switchMu  sync.Mutex
	switching map[protocol.SessionID]chan struct{}
}

func chatLogPath() string { return filepath.Join(filepath.Dir(config.DBPath()), chatlog.FileName) }

func (d *Daemon) chats() builtin.Chats {
	return builtin.Chats{Hosts: d.chatHosts, Log: d.chatLog}
}

func (d *Daemon) chatLog() (*chatlog.Log, error) {
	c := &d.chatAgents
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.log == nil {
		log, err := chatlog.Open(chatLogPath())
		if err != nil {
			return nil, err
		}
		c.log = log
	}
	return c.log, nil
}

// chatsHolding are the open chats whose agent runs conversation as its own session. A chat's agent runs on after
// chat_agents_enabled is turned off, so it reads the chat log whenever one exists, and a home that never ran a chat
// never opens one.
func (d *Daemon) chatsHolding(conversation string) []protocol.SessionID {
	if conversation == "" {
		return nil
	}
	if _, err := os.Stat(chatLogPath()); err != nil {
		return nil
	}
	log, err := d.chatLog()
	if err != nil {
		d.logf("find the chats holding conversation %s: %v", conversation, err)
		return nil
	}
	chats, err := log.Holding(d.life.Context(), conversation)
	if err != nil {
		d.logf("find the chats holding conversation %s: %v", conversation, err)
		return nil
	}
	var open []protocol.SessionID
	for _, chat := range chats {
		if d.store.Get(protocol.SessionID(chat)) != nil {
			open = append(open, protocol.SessionID(chat))
		}
	}
	return open
}

func (d *Daemon) chatHosts() (*harnesshost.Hosts, error) {
	c := &d.chatAgents
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.hosts == nil {
		artifact, err := d.harnessHostArtifact()
		if err != nil {
			return nil, err
		}
		c.hosts = harnesshost.New(harnesshost.Config{DataRoot: d.dataRoot, DaemonInstanceID: d.daemonInstanceID, Artifact: artifact})
	}
	return c.hosts, nil
}

// harnessHostArtifact is the attn-pty-host build that new harness hosts run: the shared PTY host's checked build.
func (d *Daemon) harnessHostArtifact() (ptyhost.Artifact, error) {
	if d.sharedPTYHost != nil {
		return d.sharedPTYHost.LaunchArtifact(d.life.Context())
	}
	if path := strings.TrimSpace(d.harnessHostBinary); path != "" {
		id, err := ptyhost.HashArtifact(path)
		return ptyhost.Artifact{ID: id, Path: path}, err
	}
	return ptyhost.Artifact{}, errors.New("no checked attn-pty-host build to run chats' agents in")
}

func (d *Daemon) closeChatAgents() {
	c := &d.chatAgents
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.hosts != nil {
		c.hosts.Close()
	}
	if c.log != nil {
		if err := c.log.Close(); err != nil {
			d.logf("close the chat log: %v", err)
		}
	}
}
