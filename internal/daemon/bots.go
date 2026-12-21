package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

const (
	botNotFound     = "not_found"
	botBadName      = "bad_name"
	botExists       = "exists"
	botNothingToSet = "nothing_to_set"
)

type botChange struct {
	store.BotChange
	model  string
	effort string
}

func (d *Daemon) botCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"bot ls":     command.Typed(d.runBotLs),
		"bot show":   command.Typed(d.runBotShow),
		"bot new":    command.Typed(d.runBotNew),
		"bot set":    command.Typed(d.runBotSet),
		"bot remove": command.Typed(d.runBotRemove),
	}
}

func (d *Daemon) botsRefusal() error {
	for _, needed := range []*setting.Setting{setting.BotsEnabled, setting.ChatAgentsEnabled, setting.ModulesEnabled} {
		if !d.on(needed) {
			return needed.Refusal()
		}
	}
	return nil
}

func (d *Daemon) botsProfile(c command.Caller) (string, error) {
	if err := d.botsRefusal(); err != nil {
		return "", err
	}
	profile, err := d.resolveGardenProfile(c.Session, c.Profile, "")
	return profile.ID, err
}

func (d *Daemon) runBotLs(_ context.Context, c command.Caller, _ command.BotLsArgs) (any, error) {
	profile, err := d.botsProfile(c)
	if err != nil {
		return nil, err
	}
	bots, err := d.store.Bots(profile)
	if err != nil {
		return nil, err
	}
	return protocol.BotListResult{Bots: d.botsWire(bots)}, nil
}

func (d *Daemon) runBotShow(_ context.Context, c command.Caller, a command.BotShowArgs) (any, error) {
	profile, err := d.botsProfile(c)
	if err != nil {
		return nil, err
	}
	b, err := d.botNamed(profile, a.Bot)
	if err != nil {
		return nil, err
	}
	return d.botWire(b), nil
}

func (d *Daemon) runBotNew(_ context.Context, c command.Caller, a command.BotNewArgs) (any, error) {
	profile, err := d.botsProfile(c)
	if err != nil {
		return nil, err
	}
	b, err := d.newBot(profile, a.Name)
	if err != nil {
		return nil, err
	}
	return d.botWire(b), nil
}

func (d *Daemon) runBotSet(ctx context.Context, c command.Caller, a command.BotSetArgs) (any, error) {
	profile, err := d.botsProfile(c)
	if err != nil {
		return nil, err
	}
	change := botChange{BotChange: store.BotChange{Description: a.Description, Instructions: a.Instructions}, model: a.Model, effort: a.Effort}
	if a.Name != "" {
		change.Name = &a.Name
	}
	b, err := d.setBot(ctx, profile, a.Bot, change)
	if err != nil {
		return nil, err
	}
	return d.botWire(b), nil
}

func (d *Daemon) runBotRemove(_ context.Context, c command.Caller, a command.BotRemoveArgs) (any, error) {
	profile, err := d.botsProfile(c)
	if err != nil {
		return nil, err
	}
	b, err := d.removeBot(profile, a.Bot)
	if err != nil {
		return nil, err
	}
	return protocol.BotRemoveResult{Bot: b.ID}, nil
}

func (d *Daemon) botNamed(profile, ref string) (bot.Bot, error) {
	bots, err := d.store.Bots(profile)
	if err != nil {
		return bot.Bot{}, err
	}
	b, ok := bot.Resolve(ref, bots)
	if !ok {
		return bot.Bot{}, command.Refuse(botNotFound, "this profile has no bot %s", strings.TrimSpace(ref))
	}
	return b, nil
}

func botNameRefusal(err error) error {
	switch {
	case errors.Is(err, bot.ErrBadName):
		return command.Refuse(botBadName, "%s", strings.TrimPrefix(err.Error(), bot.ErrBadName.Error()+": "))
	case errors.Is(err, store.ErrBotNameTaken):
		return command.Refuse(botExists, "%s", strings.TrimPrefix(err.Error(), store.ErrBotNameTaken.Error()+": "))
	}
	return err
}

func (d *Daemon) newBot(profile, raw string) (bot.Bot, error) {
	name, err := bot.ParseName(raw)
	if err != nil {
		return bot.Bot{}, botNameRefusal(err)
	}
	bots, err := d.store.Bots(profile)
	if err != nil {
		return bot.Bot{}, err
	}
	if held, taken := bot.Resolve(name, bots); taken {
		return bot.Bot{}, command.Refuse(botExists, "the bot %s has that name", held.Name)
	}
	root, _, err := d.ensureNotebookScaffold(profile)
	if err != nil {
		return bot.Bot{}, fmt.Errorf("prepare the Notebook for the bot folder: %w", err)
	}
	folder, err := bot.ReserveFolder(filepath.Join(root, bot.FoldersDir), name)
	if err != nil {
		return bot.Bot{}, fmt.Errorf("make the bot folder: %w", err)
	}
	session := protocol.SessionID(uuid.NewString())
	made := bot.Bot{ID: bot.NewID(), ProfileID: profile, Name: name, Folder: filepath.Base(folder), SessionID: string(session)}
	_, rejection := d.runSpawnPipelineReporting(&protocol.SpawnSessionMessage{
		Cmd:       protocol.CmdSpawnSession,
		ID:        session,
		Cwd:       folder,
		ProfileID: profile,
		Kind:      protocol.Ptr(protocol.SessionKindChat),
		Cols:      80,
		Rows:      24,
		Label:     protocol.Ptr(name),
	}, internalSpawnPolicy{bot: &made})
	if rejection != nil {
		_ = os.Remove(folder)
		d.publishFact(FactBotChanged, made.ID, nil)
		return bot.Bot{}, botNameRefusal(rejection.reason())
	}
	return made, nil
}

func (d *Daemon) setBot(ctx context.Context, profile, ref string, change botChange) (bot.Bot, error) {
	if change.Name == nil && change.Description == nil && change.Instructions == nil && change.model == "" && change.effort == "" {
		return bot.Bot{}, command.Refuse(botNothingToSet, "pass at least one of name, description, instructions, model or effort")
	}
	current, err := d.botNamed(profile, ref)
	if err != nil {
		return bot.Bot{}, err
	}
	if change.Name != nil {
		name, err := bot.ParseName(*change.Name)
		if err != nil {
			return bot.Bot{}, botNameRefusal(err)
		}
		bots, err := d.store.Bots(profile)
		if err != nil {
			return bot.Bot{}, err
		}
		if held, taken := bot.Resolve(name, bots); taken && held.ID != current.ID {
			return bot.Bot{}, command.Refuse(botExists, "the bot %s has that name", held.Name)
		}
		change.Name = &name
	}
	if change.Description != nil {
		description := strings.TrimSpace(*change.Description)
		change.Description = &description
	}
	if change.model != "" || change.effort != "" {
		if _, err := d.chooseChatModel(ctx, protocol.ChatModelMessage{SessionID: protocol.SessionID(current.SessionID), Model: change.model, Effort: protocol.Ptr(change.effort)}); err != nil {
			return bot.Bot{}, err
		}
	}
	changed, written, err := d.store.SetBot(current.ID, change.BotChange, busFact(FactBotChanged, current.ID), busFact(FactSessionRenamed, current.SessionID))
	if err != nil {
		return bot.Bot{}, botNameRefusal(err)
	}
	if written {
		d.announceCommitted()
		if changed.Name != current.Name {
			d.linkRenamed(protocol.SessionID(changed.SessionID), changed.Name)
		}
	}
	return changed, nil
}

func (d *Daemon) removeBot(profile, ref string) (bot.Bot, error) {
	b, err := d.botNamed(profile, ref)
	if err != nil {
		return bot.Bot{}, err
	}
	session := protocol.SessionID(b.SessionID)
	closing, err := d.beginSessionClose(session, store.SessionClose{Reason: "the bot " + b.Name + " was removed"}, nil)
	if err != nil {
		return bot.Bot{}, err
	}
	d.finishSessionClose(session, closing)
	return b, nil
}

func (d *Daemon) handleBotMessage(client *wsClient, msg any) {
	profile := client.selectedProfile()
	var requestID string
	var act func() error
	switch m := msg.(type) {
	case *protocol.BotNewMessage:
		requestID = m.RequestID
		act = func() error { _, err := d.newBot(profile, m.Name); return err }
	case *protocol.BotSetMessage:
		requestID = m.RequestID
		change := botChange{BotChange: store.BotChange{Name: m.Name, Description: m.Description, Instructions: m.Instructions}}
		act = func() error { _, err := d.setBot(d.life.Context(), profile, m.Bot, change); return err }
	case *protocol.BotRemoveMessage:
		requestID = m.RequestID
		act = func() error { _, err := d.removeBot(profile, m.Bot); return err }
	}
	err := d.botsRefusal()
	if err == nil {
		err = act()
	}
	d.answerCommand(client, &requestID, err)
}

func (d *Daemon) botOfSession(id protocol.SessionID) (bot.Bot, bool) {
	if d.store == nil {
		return bot.Bot{}, false
	}
	b, ok, err := d.store.BotOfSession(id)
	if err != nil {
		d.logf("bots: read the bot of session %s: %v", id, err)
	}
	return b, ok
}

func (d *Daemon) decorateBot(session *protocol.Session, botBySession map[protocol.SessionID]string) {
	if session == nil {
		return
	}
	session.Bot = nil
	if id, ok := botBySession[session.ID]; ok {
		session.Bot = protocol.Ptr(id)
	}
}

func (d *Daemon) botsBySession() map[protocol.SessionID]string {
	bySession := map[protocol.SessionID]string{}
	if d.store == nil {
		return bySession
	}
	bots, err := d.store.AllBots()
	if err != nil {
		d.logf("bots: read every bot: %v", err)
	}
	for _, b := range bots {
		bySession[protocol.SessionID(b.SessionID)] = b.ID
	}
	return bySession
}

func (d *Daemon) botsFor(profile string) []protocol.Bot {
	if d.botsRefusal() != nil || profile == "" {
		return nil
	}
	bots, err := d.store.Bots(profile)
	if err != nil {
		d.logf("bots: read the bots of profile %s: %v", profile, err)
		return nil
	}
	return d.botsWire(bots)
}

func (d *Daemon) botsSnapshot(profile string) protocol.BotsUpdatedMessage {
	bots := d.botsFor(profile)
	if bots == nil {
		bots = []protocol.Bot{}
	}
	return protocol.BotsUpdatedMessage{Event: protocol.EventBotsUpdated, ProfileID: profile, Bots: bots}
}

func (d *Daemon) projectBots() {
	sent := map[string]protocol.BotsUpdatedMessage{}
	d.wsHub.ForEachClient(func(client *wsClient) {
		profile := client.selectedProfile()
		msg, read := sent[profile]
		if !read {
			msg = d.botsSnapshot(profile)
			sent[profile] = msg
		}
		d.sendToClient(client, msg)
	})
}

func (d *Daemon) botsWire(bots []bot.Bot) []protocol.Bot {
	out := make([]protocol.Bot, 0, len(bots))
	for _, b := range bots {
		out = append(out, d.botWire(b))
	}
	return out
}

func (d *Daemon) botWire(b bot.Bot) protocol.Bot {
	wire := protocol.Bot{
		ID:                  b.ID,
		ProfileID:           b.ProfileID,
		Name:                b.Name,
		Instructions:        b.Instructions,
		InstructionsVersion: b.InstructionsVersion,
		Folder:              d.botFolder(b),
		SessionID:           protocol.SessionID(b.SessionID),
	}
	if b.Description != "" {
		wire.Description = protocol.Ptr(b.Description)
	}
	if b.LastLine != "" {
		wire.LastLine = protocol.Ptr(b.LastLine)
	}
	return wire
}

func (d *Daemon) botFolder(b bot.Bot) string {
	root, err := d.notebookRoot(b.ProfileID)
	if err != nil {
		return ""
	}
	return filepath.Join(root, bot.FoldersDir, b.Folder)
}
