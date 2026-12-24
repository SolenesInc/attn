package daemon

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

const (
	botNotFound     = "not_found"
	botBadName      = "bad_name"
	botExists       = "exists"
	botNothingToSet = "nothing_to_set"
	botNoneBefore   = "nothing_to_revert"
	botNotNewest    = "not_newest"
	botsModule      = "bots"
	botChangeScreen = "change"
	botRunScreen    = "run"
	botAskScreen    = "question"
	botAskCards     = "ask/"
)

type botChange struct {
	store.BotChange
	model  string
	effort string
	from   protocol.SessionID
}

func (d *Daemon) botCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"bot ls":     command.Typed(d.runBotLs),
		"bot show":   command.Typed(d.runBotShow),
		"bot new":    command.Typed(d.runBotNew),
		"bot set":    command.Typed(d.runBotSet),
		"bot revert": command.Typed(d.runBotRevert),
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
	bots, err := d.store.ForProfile(profile).Bots()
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
	versions, err := d.profileStore(profile).BotVersions(b.ID)
	if err != nil {
		return nil, err
	}
	wire := d.botWire(b)
	wire.Versions = botVersionsWire(versions)
	return wire, nil
}

func (d *Daemon) runBotNew(ctx context.Context, c command.Caller, a command.BotNewArgs) (any, error) {
	profile, err := d.botsProfile(c)
	if err != nil {
		return nil, err
	}
	b, err := d.newBot(profile, a.Name)
	if err != nil {
		return nil, err
	}
	wire := d.botWire(b)
	end, ended, err := d.newestEnd(ctx, protocol.SessionID(b.SessionID))
	if err != nil {
		d.logf("bots: read whether %s started: %v", b.Name, err)
	}
	if ended && end.NotStarted {
		wire.StartError = protocol.Ptr(cmp.Or(end.Message, end.Why()))
	}
	return wire, nil
}

func (d *Daemon) runBotSet(ctx context.Context, c command.Caller, a command.BotSetArgs) (any, error) {
	profile, err := d.botsProfile(c)
	if err != nil {
		return nil, err
	}
	change := botChange{BotChange: store.BotChange{Description: a.Description, Instructions: a.Instructions}, model: a.Model, effort: a.Effort, from: c.Session}
	if a.Name != "" {
		change.Name = &a.Name
	}
	b, err := d.setBot(ctx, profile, a.Bot, change)
	if err != nil {
		return nil, err
	}
	return d.botWire(b), nil
}

func (d *Daemon) runBotRevert(_ context.Context, c command.Caller, a command.BotRevertArgs) (any, error) {
	profile, err := d.botsProfile(c)
	if err != nil {
		return nil, err
	}
	b, err := d.revertBot(profile, a.Bot, a.What, int(protocol.Deref(a.Version)), c.Session)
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
	bots, err := d.store.ForProfile(profile).Bots()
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
	bots, err := d.store.ForProfile(profile).Bots()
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
	change.By = d.changeAuthorOf(current, change.from)
	if change.Name != nil {
		name, err := bot.ParseName(*change.Name)
		if err != nil {
			return bot.Bot{}, botNameRefusal(err)
		}
		bots, err := d.store.ForProfile(profile).Bots()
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
	saved, err := d.profileStore(profile).SetBot(current.ID, change.BotChange, busFact(FactBotChanged, current.ID), busFact(FactSessionRenamed, current.SessionID))
	if err != nil {
		return bot.Bot{}, botNameRefusal(err)
	}
	if saved.Written {
		d.announceCommitted()
		if saved.Bot.Name != current.Name {
			d.linkRenamed(protocol.SessionID(saved.Bot.SessionID), saved.Bot.Name)
		}
	}
	for _, version := range saved.Versions {
		d.placeBotChange(saved.Bot, version)
	}
	return saved.Bot, nil
}

func (d *Daemon) revertBot(profile, ref, what string, only int, from protocol.SessionID) (bot.Bot, error) {
	current, err := d.botNamed(profile, ref)
	if err != nil {
		return bot.Bot{}, err
	}
	reverted, version, err := d.profileStore(profile).RevertBot(current.ID, what, only, d.changeAuthorOf(current, from), busFact(FactBotChanged, current.ID))
	switch {
	case errors.Is(err, store.ErrBotNothingToRevert):
		return bot.Bot{}, command.Refuse(botNoneBefore, "attn keeps no %s of %s from before the newest change", what, current.Name)
	case errors.Is(err, store.ErrBotVersionSuperseded):
		return bot.Bot{}, command.Refuse(botNotNewest, "version %d is not the newest version of the %s of %s", only, what, current.Name)
	case err != nil:
		return bot.Bot{}, err
	}
	d.announceCommitted()
	d.placeBotChange(reverted, version)
	return reverted, nil
}

func (d *Daemon) botNotes(ctx context.Context, session protocol.SessionID, told harness.BotTold) ([]string, harness.BotTold) {
	b, ok := d.botRunning(session)
	if !ok {
		return nil, told
	}
	var notes []string
	if note, _, err := d.othersChangedInstructions(b, told.Instructions); err != nil {
		d.logf("bots: read what changed in the instructions of %s since version %d: %v", b.ID, *told.Instructions, err)
	} else {
		told.Instructions = &b.InstructionsVersion
		if note != "" {
			notes = append(notes, note)
		}
	}
	if b.SessionID != string(session) {
		return notes, told
	}
	if changed, newest, err := d.othersChangedRoutines(ctx, b, told.RoutineChanges); err != nil {
		d.logf("bots: read what changed in the routines of %s: %v", b.ID, err)
	} else {
		told.RoutineChanges = &newest
		notes = append(notes, changed...)
	}
	return notes, told
}

// othersChangedInstructions is the note on what others changed in the bot's instructions since version had, "" for none,
// and the version that their newest change made.
func (d *Daemon) othersChangedInstructions(b bot.Bot, had *int) (note string, newest int, err error) {
	if had == nil || *had == b.InstructionsVersion {
		return "", 0, nil
	}
	versions, err := d.store.BotVersions(b.ID)
	if err != nil {
		return "", 0, err
	}
	kept := slices.DeleteFunc(versions, func(v bot.Version) bool { return v.What != bot.Instructions })
	slices.Reverse(kept)
	unread, ok := bot.UnreadChange(kept, *had)
	if !ok {
		return "", 0, nil
	}
	return prompts.RenderText("session", "instructions-note", prompts.Values{
		"reverted": strconv.FormatBool(unread.Reverted), "unlisted": strconv.FormatBool(unread.Unlisted),
		"removed": strings.Join(unread.Removed, "\n"), "added": strings.Join(unread.Added, "\n"),
	}), unread.Newest, nil
}

func (d *Daemon) placeBotQuestion(b bot.Bot, asked protocol.Ask) {
	if err := d.placeBotCard(b, botAskScreen, botAskCards+asked.ID, map[string]any{"ask": asked.ID}, "Asked you: "+ask.Plain(asked.Subject)); err != nil {
		d.logf("bots: place the card of the ask %s of %s: %v", asked.ID, b.ID, err)
		return
	}
	d.showOpenQuestion(b)
}

func (d *Daemon) placeBotCard(b bot.Bot, screen, key string, subject map[string]any, text string) error {
	_, err := Call[protocol.ChatPlaceResult](d.life.Context(), d.router(), protocol.ChatPlaceMessage{
		Cmd:       protocol.CmdChatPlace,
		SessionID: protocol.SessionID(b.SessionID),
		Key:       optional(key),
		Module:    botsModule,
		Screen:    screen,
		Subject:   subject,
		Text:      text,
	})
	return err
}

func (d *Daemon) placeBotChange(b bot.Bot, version bot.Version) {
	err := d.placeBotCard(b, botChangeScreen, "", map[string]any{"bot": b.ID, "what": version.What, "version": version.Version}, version.Title)
	if err != nil {
		d.logf("bots: place the card of version %d of the %s of %s: %v", version.Version, version.What, b.ID, err)
	}
}

func (d *Daemon) removeBot(profile, ref string) (bot.Bot, error) {
	b, err := d.botNamed(profile, ref)
	if err != nil {
		return bot.Bot{}, err
	}
	if err := d.removeRoutinesOf(b); err != nil {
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

func (d *Daemon) registerBotCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdBotVersionsGet, besideClient, servedInRecovery, d.handleBotVersionsGet).quiet()
	onApp(commands, protocol.CmdBotNew, besideClient, servedInRecovery, d.handleBotMessage)
	onApp(commands, protocol.CmdBotSet, besideClient, servedInRecovery, d.handleBotMessage)
	onApp(commands, protocol.CmdBotRevert, besideClient, servedInRecovery, d.handleBotMessage)
	onApp(commands, protocol.CmdBotRemove, besideClient, servedInRecovery, d.handleBotMessage)
	onApp(commands, protocol.CmdRoutineNew, besideClient, servedInRecovery, d.handleRoutineMessage)
	onApp(commands, protocol.CmdRoutineSet, besideClient, servedInRecovery, d.handleRoutineMessage)
	onApp(commands, protocol.CmdRoutineRemove, besideClient, servedInRecovery, d.handleRoutineMessage)
	onApp(commands, protocol.CmdRoutineRun, besideClient, servedInRecovery, d.handleRoutineMessage)
	onApp(commands, protocol.CmdRoutineRevert, besideClient, servedInRecovery, d.handleRoutineMessage)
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
	case *protocol.BotRevertMessage:
		requestID = m.RequestID
		act = func() error {
			_, err := d.revertBot(profile, m.Bot, string(m.What), protocol.Deref(m.Version), "")
			return err
		}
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

func (d *Daemon) handleBotVersionsGet(client *wsClient, msg *protocol.BotVersionsGetMessage) {
	if d.botsRefusal() != nil {
		return
	}
	versions, err := d.profileStore(client.selectedProfile()).BotVersions(msg.Bot)
	if err != nil {
		d.logf("bots: read the versions of %s: %v", msg.Bot, err)
		return
	}
	d.sendToClient(client, protocol.BotVersionsMessage{Event: protocol.EventBotVersions, Bot: msg.Bot, Versions: botVersionsWire(versions)})
}

func botVersionsWire(versions []bot.Version) []protocol.BotVersion {
	out := make([]protocol.BotVersion, 0, len(versions))
	for _, v := range versions {
		out = append(out, protocol.BotVersion{What: protocol.BotText(v.What), Version: v.Version, Title: v.Title, Text: v.Text, RestoredFrom: v.RestoredFrom, SavedAt: v.SavedAt})
	}
	return out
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

type botSessions struct {
	bots     map[protocol.SessionID]string
	routines map[protocol.SessionID]int
}

func (s botSessions) decorate(session *protocol.Session) {
	session.Bot, session.Routine = nil, nil
	if id, ok := s.bots[session.ID]; ok {
		session.Bot = protocol.Ptr(id)
	}
	if id, ok := s.routines[session.ID]; ok {
		session.Routine = protocol.Ptr(id)
	}
}

func (d *Daemon) botSessions() botSessions {
	bySession := botSessions{bots: map[protocol.SessionID]string{}, routines: map[protocol.SessionID]int{}}
	if d.store == nil {
		return bySession
	}
	bots, err := d.store.AllBots()
	if err != nil {
		d.logf("bots: read every bot: %v", err)
	}
	for _, b := range bots {
		bySession.bots[protocol.SessionID(b.SessionID)] = b.ID
	}
	chats, err := d.store.RoutineChats()
	if err != nil {
		d.logf("routines: read the routine chats: %v", err)
	}
	for _, chat := range chats {
		bySession.routines[chat.Session] = chat.Routine
	}
	return bySession
}

func (d *Daemon) botsFor(profile string) []protocol.Bot {
	if d.botsRefusal() != nil || profile == "" {
		return nil
	}
	bots, err := d.store.ForProfile(profile).Bots()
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
	d.wsHub.PublishPerProfile(func(profileID string) (any, bool) {
		return d.botsSnapshot(profileID), true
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
		DescriptionVersion:  b.DescriptionVersion,
		Folder:              d.botFolder(b),
		SessionID:           protocol.SessionID(b.SessionID),
	}
	if b.Description != "" {
		wire.Description = protocol.Ptr(b.Description)
	}
	if b.LastLine.Text != "" {
		wire.LastLine = protocol.Ptr(b.LastLine.Text)
	}
	for _, m := range b.LastLine.Mentions {
		wire.LastLineMentions = append(wire.LastLineMentions, protocol.BotLineMention{At: m.At, Kind: protocol.BotLineMentionKind(m.Kind), ID: m.ID})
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
