package daemon

import (
	"context"
	"encoding/json"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) chatCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"chat place": command.Typed(d.runChatPlace),
	}
}

func (d *Daemon) runChatPlace(ctx context.Context, c command.Caller, a command.ChatPlaceArgs) (any, error) {
	module, screen, _ := strings.Cut(a.Card, "/")
	profile, err := d.namedModule(c, module)
	if err != nil {
		return nil, err
	}
	if _, err := d.chatOf(c.Session); err != nil {
		return nil, command.Refuse(modules.CodeNotFound, "chat place puts a card in the chat of the session running it, and %s is not an attn chat", c.Session)
	}
	if err := d.chatScreen(profile, module, screen); err != nil {
		return nil, err
	}
	if err := d.subjectInProfile(profile, a.Subject); err != nil {
		return nil, err
	}
	msg := protocol.ChatPlaceMessage{Cmd: protocol.CmdChatPlace, SessionID: c.Session, Module: module, Screen: screen, Text: a.Text}
	if len(a.Subject) > 0 {
		msg.Subject = a.Subject
	}
	return Call[protocol.ChatPlaceResult](ctx, d.router(), msg)
}

func (d *Daemon) placeChatCard(ctx context.Context, msg protocol.ChatPlaceMessage) (protocol.ChatPlaceResult, error) {
	chat, err := d.chatOf(msg.SessionID)
	if err != nil {
		return protocol.ChatPlaceResult{}, err
	}
	var subject json.RawMessage
	if msg.Subject != nil {
		if subject, err = json.Marshal(msg.Subject); err != nil {
			return protocol.ChatPlaceResult{}, err
		}
	}
	id, err := chat.Place(ctx, msg.SessionID, harness.Card{Key: protocol.Deref(msg.Key), Module: msg.Module, Screen: msg.Screen, Subject: subject, Text: msg.Text})
	return protocol.ChatPlaceResult{ID: id}, err
}

func (d *Daemon) chatScreen(profile, module, screen string) error {
	source, err := d.home.modules.Running(profile, module)
	if err != nil {
		return refusedModule(err)
	}
	for _, s := range source.Manifest.Screens {
		if s.Name != screen {
			continue
		}
		if s.Place != modules.PlaceChat {
			return command.Refuse(modules.CodeNotFound, "the screen %s/%s has place %s, and a card needs a screen with place chat", module, screen, s.Place)
		}
		return nil
	}
	return command.Refuse(modules.CodeNotFound, "the module %s has no screen %s", module, screen)
}

func (d *Daemon) subjectInProfile(profile string, raw json.RawMessage) error {
	if len(raw) == 0 {
		return nil
	}
	var subject map[string]json.RawMessage
	if err := json.Unmarshal(raw, &subject); err != nil {
		return command.Usage("{subject} is a JSON object")
	}
	for _, k := range []struct {
		key   string
		found func(string) bool
	}{
		{"ask", func(id string) bool { return d.askInProfile(profile, id) }},
		{"seed", func(id string) bool { return d.seedInProfile(profile, id) }},
		{"bot", func(id string) bool { return d.botInProfile(profile, id) }},
	} {
		key, found := k.key, k.found
		value, named := subject[key]
		if !named {
			continue
		}
		var id string
		if err := json.Unmarshal(value, &id); err != nil || id == "" {
			return command.Usage("{subject}'s %s is the id of %s %s", key, article(key), key)
		}
		if !found(id) {
			return command.Refuse(modules.CodeNotFound, "your profile has no %s %s", key, id)
		}
	}
	return nil
}

func article(key string) string {
	if key == "ask" {
		return "an"
	}
	return "a"
}

func (d *Daemon) askInProfile(profile, id string) bool {
	stored, err := d.store.ForProfile(profile).GetAsk(id)
	if err != nil {
		return false
	}
	shown, err := d.readAsk(stored)
	return err == nil && askShownIn(profile, shown.profileID)
}

func (d *Daemon) botInProfile(profile, id string) bool {
	bots, err := d.store.ForProfile(profile).Bots()
	return err == nil && slices.ContainsFunc(bots, func(b bot.Bot) bool { return b.ID == id })
}

func (d *Daemon) seedInProfile(profile, id string) bool {
	seed, _, err := d.readSeed(id)
	return err == nil && seed.ProfileID == profile
}
