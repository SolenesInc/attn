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
	Routine  int       `json:"routine"`
	Name     string    `json:"name"`
	Change   string    `json:"change"`
	Version  int       `json:"version"`
	By       bot.Maker `json:"by"`
	Reverted bool      `json:"reverted"`
	seq, at  int64
}

func (c placedChange) byOthers() bool {
	return c.By != bot.ByBot && c.Change != "made"
}

func (c placedChange) madeByOthers() bool {
	return c.By != bot.ByBot && c.Change == "made"
}

func (d *Daemon) othersChangedRoutine(ctx context.Context, botChat *chatlog.Chat, routine int, since int64) (talkPart, error) {
	cards, err := placedChanges(ctx, botChat, routineChangeCardsOf(routine))
	if err != nil {
		return talkPart{}, err
	}
	others := slices.DeleteFunc(slices.Clone(cards), func(card placedChange) bool { return card.at <= since || !card.byOthers() })
	change, err := d.standingChange(cards, others)
	if err != nil || change == nil {
		return talkPart{}, err
	}
	return talkPart{seq: others[len(others)-1].seq, text: prompts.RenderText("automation", "routine-changed", change)}, nil
}

// othersChangedRoutines are the notes on what others changed in the bot's routines after the entry at told of its chat, one
// for each routine, and the entry of the newest change of any, 0 when there is none.
func (d *Daemon) othersChangedRoutines(ctx context.Context, b bot.Bot, told *int64) (notes []string, newest int64, err error) {
	log, err := d.chatLog()
	if err != nil {
		return nil, 0, err
	}
	cards, err := placedChanges(ctx, log.Chat(b.SessionID), routineChangeCards)
	if err != nil || len(cards) == 0 {
		return nil, 0, err
	}
	newest = cards[len(cards)-1].seq
	if told == nil {
		return nil, newest, nil
	}
	var changed []int
	for _, card := range cards {
		if card.seq > *told && card.byOthers() && !slices.Contains(changed, card.Routine) {
			changed = append(changed, card.Routine)
		}
	}
	for _, routine := range changed {
		note, err := d.routineNote(slices.DeleteFunc(slices.Clone(cards), func(card placedChange) bool { return card.Routine != routine }), *told)
		if err != nil {
			return nil, 0, err
		}
		if note != "" {
			notes = append(notes, note)
		}
	}
	return notes, newest, nil
}

func (d *Daemon) routineNote(cards []placedChange, told int64) (string, error) {
	untold := slices.DeleteFunc(slices.Clone(cards), func(card placedChange) bool { return card.seq <= told })
	if made := slices.IndexFunc(untold, placedChange.madeByOthers); made >= 0 {
		untold = untold[made:]
		known := slices.IndexFunc(untold, func(card placedChange) bool { return card.By == bot.ByBot })
		if known < 0 {
			return "", nil
		}
		untold = untold[known:]
	}
	change, err := d.standingChange(cards, slices.DeleteFunc(untold, func(card placedChange) bool { return !card.byOthers() }))
	if err != nil || change == nil {
		return "", err
	}
	change["definition"] = cards[len(cards)-1].Name
	return prompts.RenderText("automation", "routine-note", change), nil
}

func placedChanges(ctx context.Context, botChat *chatlog.Chat, prefix string) ([]placedChange, error) {
	placed, err := botChat.EntriesWithPrefix(ctx, chatlog.CardEntry+prefix)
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

// standingChange is what the changes by others did to a routine that still holds, nil for nothing. Cards are all the changes
// of the routine.
func (d *Daemon) standingChange(cards, others []placedChange) (prompts.Values, error) {
	if len(others) == 0 {
		return nil, nil
	}
	oldestFirst, err := d.store.ListAutomationVersions(others[0].Routine)
	if err != nil {
		return nil, err
	}
	slices.Reverse(oldestFirst)
	authors := map[int]bot.Maker{}
	for _, card := range cards {
		authors[card.Version] = card.By
	}
	own := func(version store.AutomationVersion) bool {
		author, known := authors[version.Revision]
		return !known || author == bot.ByBot
	}
	if newest := len(oldestFirst) - 1; newest >= 0 && oldestFirst[newest].Removed && own(oldestFirst[newest]) {
		return nil, nil
	}
	first := slices.IndexFunc(oldestFirst, func(v store.AutomationVersion) bool { return v.Revision == others[0].Version })
	if first < 1 {
		return prompts.Values{"something_removed": "true"}, nil
	}
	var versions []textdiff.Version
	for _, version := range oldestFirst[first-1:] {
		versions = append(versions, textdiff.Version{Text: versionText(version), Own: own(version)})
	}
	removed, added := textdiff.Standing(versions)
	if len(removed)+len(added) == 0 {
		return nil, nil
	}
	revertOfTheBots := len(others) == 1 && others[0].Reverted && others[0].By == bot.ByUser &&
		authors[oldestFirst[first-1].Revision] == bot.ByBot
	return prompts.Values{
		"reverted": strconv.FormatBool(revertOfTheBots), "removed": strings.Join(removed, "\n"), "added": strings.Join(added, "\n"),
		"something_removed": strconv.FormatBool(len(removed) > 0),
	}, nil
}

func versionText(version store.AutomationVersion) string {
	if version.Removed {
		return ""
	}
	spec := routineSpec(store.AutomationDefinition{SpecJSON: version.SpecJSON})
	return spec.Name + " · " + triggerWords(spec) + "\n" + spec.Prompt
}
