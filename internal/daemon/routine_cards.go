package daemon

import (
	"context"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const (
	routineChangeWhat  = "routine"
	routineChangeCards = "routine/"
	routineRunCards    = "run/"
	unstartedRunCards  = "run-not-started/"
)

func routineChangeCardsOf(routine int) string {
	return routineChangeCards + strconv.Itoa(routine) + "/"
}

func (d *Daemon) changeAuthorOf(b bot.Bot, session protocol.SessionID) bot.Maker {
	if session == "" {
		return bot.ByUser
	}
	if running, ok := d.botRunning(session); ok && running.ID == b.ID {
		return bot.ByBot
	}
	return bot.ByAgent
}

var routineChangeTitles = map[string]string{
	"made": "Made", "changed": "Changed", "removed": "Removed", "restored": "Restored",
}

func routineChangeOf(before *store.AutomationDefinition, after store.AutomationDefinition) (change string, changed bool) {
	switch {
	case before == nil:
		return "made", true
	case before.Revision == after.Revision:
		return "", false
	case after.DeletedAt != nil:
		return "removed", true
	case before.DeletedAt != nil:
		return "restored", true
	}
	return "changed", true
}

func (d *Daemon) placeRoutineChange(before *store.AutomationDefinition, after store.AutomationDefinition, made automationChange) {
	change, changed := routineChangeOf(before, after)
	botID := routineSpec(after).Bot
	if !changed || botID == "" {
		return
	}
	b, found, err := d.botWithID(botID)
	if err == nil && found {
		err = d.placeBotCard(b, botChangeScreen, routineChangeCardsOf(after.ID)+strconv.Itoa(after.Revision), map[string]any{
			"bot": b.ID, "what": routineChangeWhat, "routine": after.ID, "name": after.Name, "change": change, "version": after.Revision,
			"by": d.changeAuthorOf(b, made.by), "reverted": made.reverted,
		}, routineChangeTitles[change]+" the routine "+after.Name)
	}
	if err != nil {
		d.logf("routines: place the card of revision %d of %d: %v", after.Revision, after.ID, err)
	}
}

func (d *Daemon) routineRunFailedToStart(ctx context.Context, run *store.AutomationRun, reason string) error {
	definition, err := d.store.GetAutomationDefinitionIncludingDeleted(run.DefinitionID)
	if err != nil || definition == nil || d.botsRefusal() != nil {
		return err
	}
	b, found, err := d.botWithID(routineSpec(*definition).Bot)
	if err != nil || !found {
		return err
	}
	current, err := d.store.GetAutomationRun(run.ID)
	if err != nil || current == nil {
		return err
	}
	return d.announceFailedRun(ctx, b, *definition, *current, runFailure{notStarted: true, why: reason})
}

type runFailure struct {
	notStarted bool
	why        string
}

func (d *Daemon) announceFailedRun(ctx context.Context, b bot.Bot, definition store.AutomationDefinition, run store.AutomationRun, failure runFailure) error {
	due := d.routineRunDue(run).In(homeLocation())
	subject := map[string]any{
		"bot": b.ID, "routine": definition.ID, "name": definition.Name, "run": run.ID, "at": due.Format(time.RFC3339),
	}
	cards, line := routineRunCards, failure.why
	if failure.notStarted {
		cards, line = unstartedRunCards, "did not start: "+bot.FirstLine(failure.why)
		subject["not_started"], subject["error"] = true, failure.why
	} else {
		subject["line"] = line
		if run.SessionID != "" && d.store.Get(run.SessionID) != nil {
			subject["session"] = run.SessionID
		}
	}
	text := strings.Join([]string{definition.Name, due.Format(routineClock), line}, " · ")
	if err := d.placeBotCard(b, botRunScreen, cards+run.ID, subject, text); err != nil {
		return fmt.Errorf("place the card of the failed run %s: %w", run.ID, err)
	}
	session := protocol.SessionID(b.SessionID)
	d.keepBotLastLine(b, d.botLastSaid(ctx, session).row)
	if _, err := d.monitorCommand(session, "surface", time.Time{}, ""); err != nil {
		d.logf("routines: open the turn of %s for the failed run %s: %v", b.Name, run.ID, err)
	}
	return nil
}

func couldNotFinish(outcome string) bool {
	return outcome == string(chatlog.Failed) || outcome == string(chatlog.CutShort)
}
