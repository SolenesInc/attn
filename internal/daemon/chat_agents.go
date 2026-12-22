package daemon

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtin"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
)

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

var pluginConfigFacts = bus.Filter{
	FactPluginInstalled,
	FactPluginUninstalled,
	FactPluginPriorityChanged,
	FactPluginConnected,
	FactPluginDisconnected,
	FactPluginHealthChanged,
}

func (d *Daemon) subscribeChatConfigFacts() {
	unsubBot := d.eventBus.Subscribe(bus.Filter{FactBotChanged}, func(ev bus.Event) {
		d.syncBotChatDesired(ev.Subject)
	})
	unsubPlugins := d.eventBus.Subscribe(pluginConfigFacts, func(bus.Event) {
		d.syncAllChatsDesired()
		for _, a := range d.adapters() {
			a.SettingChanged(harness.PluginConfigChangedKey)
		}
	})
	unsubInstructions := d.eventBus.Subscribe(bus.Filter{FactSettingChanged, FactCrewBound, FactCrewReleased, FactCrewUpdated, FactDocumentChanged}, func(ev bus.Event) {
		switch ev.Name {
		case FactSettingChanged:
			if !instructionSettingKey(ev.Subject) {
				return
			}
		case FactDocumentChanged:
			if !strings.HasPrefix(ev.Subject, docstore.Target(garden.Namespace, garden.CollectionBeds)+"/") {
				return
			}
		}
		d.syncAllChatsDesired()
	})
	d.chatConfigUnsubscribe = func() {
		unsubBot()
		unsubPlugins()
		unsubInstructions()
	}
}

func (d *Daemon) unsubscribeChatConfigFacts() {
	if d.chatConfigUnsubscribe != nil {
		d.chatConfigUnsubscribe()
		d.chatConfigUnsubscribe = nil
	}
}

func (d *Daemon) syncBotChatDesired(botID string) {
	if d.store == nil || botID == "" {
		return
	}
	bots, err := d.store.AllBots()
	if err != nil {
		d.logf("bots: read bots to sync %s: %v", botID, err)
		return
	}
	for _, b := range bots {
		if b.ID == botID {
			d.syncChatDesired(protocol.SessionID(b.SessionID))
		}
	}
	chats, err := d.store.RoutineChats()
	if err != nil {
		d.logf("routines: read the routine chats of %s to sync: %v", botID, err)
		return
	}
	for _, chat := range chats {
		if chat.Bot == botID {
			d.syncChatDesired(chat.Session)
		}
	}
}

func (d *Daemon) syncAllChatsDesired() {
	if d.store == nil {
		return
	}
	for _, s := range d.store.List("") {
		if s.Kind == harness.Chat && d.sessionHost(s.ID) == "" {
			d.syncChatDesired(s.ID)
		}
	}
}

func (d *Daemon) syncChatDesired(session protocol.SessionID) {
	if session == "" || d.sessionHost(session) != "" {
		return
	}
	chat, err := d.chatOf(session)
	if err != nil {
		return
	}
	if err := chat.Sync(d.life.Context(), session); err != nil {
		d.logf("chat %s: sync desired config: %v", session, err)
	}
}
