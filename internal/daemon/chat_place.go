package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"strings"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) chatCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"chat place": command.Typed(d.runChatPlace),
	}
}

func (d *Daemon) runChatPlace(ctx context.Context, c command.Caller, a command.ChatPlaceArgs) (any, error) {
	profile, err := d.modulesProfile(c)
	if err != nil {
		return nil, err
	}
	chat, err := d.chatOf(c.Session)
	if err != nil {
		return nil, command.Refuse(modules.CodeNotFound, "chat place puts a card in the chat of the session running it, and %s is not an attn chat", c.Session)
	}
	module, screen, _ := strings.Cut(a.Card, "/")
	if err := d.chatScreen(profile, module, screen); err != nil {
		return nil, err
	}
	if err := d.subjectInProfile(profile, a.Subject); err != nil {
		return nil, err
	}
	id, err := chat.Place(ctx, c.Session, harness.Card{Module: module, Screen: screen, Subject: a.Subject, Text: a.Text})
	if err != nil {
		return nil, err
	}
	return protocol.ChatPlaceResult{ID: id}, nil
}

func (d *Daemon) chatScreen(profile, module, screen string) error {
	source, err := d.modules.Running(profile, module)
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
	for key, found := range map[string]func(string) bool{
		"ask":  func(id string) bool { return d.askInProfile(profile, id) },
		"seed": func(id string) bool { return d.seedInProfile(profile, id) },
		"bot":  func(string) bool { return false },
	} {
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
	stored, err := d.store.GetAsk(id)
	if errors.Is(err, store.ErrAskGone) || err != nil {
		return false
	}
	shown, err := d.readAsk(stored)
	return err == nil && askShownIn(profile, shown.profileID)
}

func (d *Daemon) seedInProfile(profile, id string) bool {
	seed, _, err := d.readSeed(id)
	return err == nil && seed.ProfileID == profile
}
