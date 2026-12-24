package daemon

import (
	"context"
	"encoding/json"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/textdiff"
)

type placedChange struct {
	Change   string    `json:"change"`
	Version  int       `json:"version"`
	By       bot.Maker `json:"by"`
	Reverted bool      `json:"reverted"`
	seq, at  int64
}

func (c placedChange) byOthers() bool {
	return c.By != bot.ByBot && c.Change != "made"
}

func (d *Daemon) othersChangedRoutine(ctx context.Context, botChat *chatlog.Chat, routine int, since int64) (talkPart, error) {
	cards, err := placedChanges(ctx, botChat, routine)
	if err != nil {
		return talkPart{}, err
	}
	var others []placedChange
	for _, card := range cards {
		if card.at > since && card.byOthers() {
			others = append(others, card)
		}
	}
	if len(others) == 0 {
		return talkPart{}, nil
	}
	versions, err := d.store.ListAutomationVersions(routine)
	if err != nil {
		return talkPart{}, err
	}
	slices.Reverse(versions)
	return talkPart{seq: others[len(others)-1].seq, text: othersChangedText(cards, others, versions)}, nil
}

func placedChanges(ctx context.Context, botChat *chatlog.Chat, routine int) ([]placedChange, error) {
	placed, err := botChat.EntriesWithPrefix(ctx, chatlog.CardEntry+routineChangeCardsOf(routine))
	if err != nil {
		return nil, err
	}
	var changes []placedChange
	for _, entry := range placed.Entries {
		card, ok := entry.Data.(chatlog.Card)
		if !ok {
			continue
		}
		change := placedChange{seq: entry.Seq, at: card.At}
		if err := json.Unmarshal(card.Subject, &change); err != nil {
			return nil, err
		}
		changes = append(changes, change)
	}
	return changes, nil
}

func othersChangedText(cards, others []placedChange, oldestFirst []store.AutomationVersion) string {
	authors := map[int]bot.Maker{}
	for _, card := range cards {
		authors[card.Version] = card.By
	}
	first := slices.IndexFunc(oldestFirst, func(v store.AutomationVersion) bool { return v.Revision == others[0].Version })
	if first < 1 {
		return prompts.RenderText("automation", "routine-changed", prompts.Values{"something_removed": "true"})
	}
	var versions []textdiff.Version
	for _, version := range oldestFirst[first-1:] {
		author, known := authors[version.Revision]
		versions = append(versions, textdiff.Version{Text: versionText(version), Own: !known || author == bot.ByBot})
	}
	removed, added := textdiff.Standing(versions)
	if len(removed)+len(added) == 0 {
		return ""
	}
	revertOfTheBots := len(others) == 1 && others[0].Reverted && others[0].By == bot.ByUser &&
		authors[oldestFirst[first-1].Revision] == bot.ByBot
	return prompts.RenderText("automation", "routine-changed", prompts.Values{
		"reverted": strconv.FormatBool(revertOfTheBots), "removed": strings.Join(removed, "\n"), "added": strings.Join(added, "\n"),
		"something_removed": strconv.FormatBool(len(removed) > 0),
	})
}

func versionText(version store.AutomationVersion) string {
	if version.Removed {
		return ""
	}
	spec := routineSpec(store.AutomationDefinition{SpecJSON: version.SpecJSON})
	return spec.Name + " · " + triggerWords(spec) + "\n" + spec.Prompt
}
