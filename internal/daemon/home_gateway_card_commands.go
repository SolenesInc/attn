package daemon

import (
	"cmp"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/whatsnew"
)

type cardArgs map[string]any

func (a cardArgs) text(name string) string {
	text, _ := a[name].(string)
	return text
}

func (a cardArgs) given(name string) *string {
	if text, is := a[name].(string); is {
		return &text
	}
	return nil
}

func (a cardArgs) whole(name string) *int {
	if number, is := a[name].(float64); is && number == float64(int(number)) {
		return protocol.Ptr(int(number))
	}
	return nil
}

func (a cardArgs) flag(name string) *bool {
	if on, is := a[name].(bool); is {
		return &on
	}
	return nil
}

type cardCall struct {
	d       *Daemon
	profile string
	name    string
	request string
	args    cardArgs
}

func (c cardCall) needs(name, what string) (string, error) {
	if value := c.args.text(name); value != "" {
		return value, nil
	}
	return "", fmt.Errorf("attn.run(%q) needs %s, %s", c.name, name, what)
}

// A cardCommand is one of attn's commands that a card runs on the home as the person: message is
// what the desktop app sends the home for it.
type cardCommand struct {
	message func(cardCall) (any, error)
	// confirm is what attn asks the person first, for every module that is not one of attn's own.
	confirm func(cardCall) (homegateway.HomeGatewayCardConfirm, error)
	// always asks for attn's own modules too.
	always     bool
	opens      func(cardCall, cardAnswer) homegateway.HomeGatewayCardOpens
	unanswered bool
}

type cardAnswer struct {
	Event     string  `json:"event"`
	Cmd       string  `json:"cmd"`
	RequestID string  `json:"request_id"`
	Outcome   string  `json:"outcome"`
	Reason    *string `json:"reason"`
	Success   *bool   `json:"success"`
	Error     *string `json:"error"`
	SessionID string  `json:"session_id"`
}

func (a cardAnswer) err() error {
	failed := a.Outcome == string(protocol.CommandOutcomeRefused) || (a.Outcome == "" && a.Success != nil && !*a.Success)
	if failed {
		return errors.New(cmp.Or(protocol.Deref(a.Reason), protocol.Deref(a.Error), "attn refused it"))
	}
	return nil
}

var cardCommands = map[string]cardCommand{
	"pr.refresh": {message: func(cardCall) (any, error) { return protocol.RefreshPRsMessage{Cmd: protocol.CmdRefreshPRs}, nil }},
	"pr.open": {unanswered: true, opens: func(c cardCall, _ cardAnswer) homegateway.HomeGatewayCardOpens {
		pr, _ := c.pullRequest()
		return homegateway.HomeGatewayCardOpens{Url: &pr.URL}
	}, message: func(c cardCall) (any, error) {
		pr, err := c.pullRequest()
		return protocol.PRVisitedMessage{Cmd: protocol.CmdPRVisited, ID: pr.ID}, err
	}},
	"pr.approve": {confirm: func(c cardCall) (homegateway.HomeGatewayCardConfirm, error) {
		pr, err := c.pullRequest()
		return approvePrompt(pr), err
	}, message: func(c cardCall) (any, error) {
		pr, err := c.pullRequest()
		return protocol.ApprovePRMessage{Cmd: protocol.CmdApprovePR, ID: pr.ID}, err
	}},
	"pr.merge": {always: true, confirm: func(c cardCall) (homegateway.HomeGatewayCardConfirm, error) {
		pr, err := c.pullRequest()
		return homegateway.HomeGatewayCardConfirm{Title: fmt.Sprintf("Merge PR #%d?", pr.Number), Lead: "This will merge the pull request and delete the branch.", Yes: "Merge"}, err
	}, message: func(c cardCall) (any, error) {
		pr, err := c.pullRequest()
		return protocol.MergePRMessage{Cmd: protocol.CmdMergePR, ID: pr.ID, Method: "squash"}, err
	}},
	"pr.mute": {unanswered: true, message: func(c cardCall) (any, error) {
		pr, err := c.pullRequest()
		return protocol.MutePRMessage{Cmd: protocol.CmdMutePR, ID: pr.ID}, err
	}},
	"pr.muteAuthor": {unanswered: true, message: func(c cardCall) (any, error) {
		author, err := c.needs("author", "the GitHub login")
		return protocol.MuteAuthorMessage{Cmd: protocol.CmdMuteAuthor, Author: author}, err
	}},
	"pr.muteRepo": {unanswered: true, message: func(c cardCall) (any, error) {
		repo, err := c.needs("repo", "owner/name")
		return protocol.MuteRepoMessage{Cmd: protocol.CmdMuteRepo, Repo: repo}, err
	}},
	"seed.wakeNow": {message: func(c cardCall) (any, error) { return c.endWait(protocol.SeedWaitEndActionWakeNow) }},
	"seed.cancelWait": {always: true, confirm: func(c cardCall) (homegateway.HomeGatewayCardConfirm, error) {
		seed, tender, err := c.waitingSeed()
		return homegateway.HomeGatewayCardConfirm{Title: "Cancel wait", Lead: fmt.Sprintf("Cancel the wait on %s? Nothing wakes %s then.", seed, tender), Yes: "Cancel wait"}, err
	}, message: func(c cardCall) (any, error) { return c.endWait(protocol.SeedWaitEndActionCancel) }},
	"seed.resumeHere": {message: func(c cardCall) (any, error) {
		seed, _, err := c.waitingSeed()
		return protocol.SeedResumeMessage{Cmd: protocol.CmdSeedResume, SeedID: seed, RequestID: &c.request}, err
	}},
	"whatsNew.dismiss": {message: func(c cardCall) (any, error) {
		return protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, RequestID: &c.request, Key: setting.WhatsNewDismissed.Key, Value: whatsnew.Release}, nil
	}},
	"chat.model": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		if session.Kind != protocol.SessionKindChat {
			return nil, fmt.Errorf("%s is not a chat", c.agentName(session))
		}
		harness, effort := optionalText(c.args.text("harness")), optionalText(c.args.text("effort"))
		if harness == nil && effort == nil && c.args.text("model") == "" {
			return nil, c.opensAMenu("harness, model or effort")
		}
		return protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: c.request, SessionID: session.ID, Harness: harness, Model: c.args.text("model"), Effort: effort}, nil
	}},
	"session.settle": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		if can, _ := c.queueActions(session); !can {
			return nil, fmt.Errorf("%s owes no turn to settle", c.agentName(session))
		}
		return protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: session.ID, RequestID: &c.request}, nil
	}},
	"session.snooze": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		if _, can := c.queueActions(session); !can {
			return nil, fmt.Errorf("snoozing %s needs the attention queue flow, and an agent that is not snoozed", c.agentName(session))
		}
		until, err := c.until()
		if until == nil {
			return nil, cmp.Or(err, c.opensAMenu("until"))
		}
		return protocol.SnoozeTurnMessage{Cmd: protocol.CmdSnoozeTurn, SessionID: session.ID, Until: until.Format(time.RFC3339Nano), RequestID: &c.request}, nil
	}},
	"session.unsnooze": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		if !c.snoozed(session) {
			return nil, fmt.Errorf("%s is not snoozed", c.agentName(session))
		}
		return protocol.WakeTurnMessage{Cmd: protocol.CmdWakeTurn, SessionID: session.ID, RequestID: &c.request}, nil
	}},
	"session.priority": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		on := !protocol.Deref(session.Priority)
		if asked := c.args.flag("on"); asked != nil {
			on = *asked
		}
		return protocol.SetSessionPriorityMessage{Cmd: protocol.CmdSetSessionPriority, SessionID: session.ID, Priority: on, RequestID: &c.request}, nil
	}},
	"session.rename": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		label := c.args.given("name")
		if label == nil {
			return nil, c.opensAMenu("name")
		}
		return protocol.RenameSessionMessage{Cmd: protocol.CmdRenameSession, SessionID: session.ID, Label: *label, RequestID: &c.request}, nil
	}},
	"session.reload": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		return protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: session.ID, Cols: 80, Rows: 24, RequestID: &c.request}, nil
	}},
	"session.close": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		if member := protocol.Deref(session.CrewMember); member != "" {
			name := cmp.Or(protocol.Deref(session.CrewMemberName), member)
			return nil, fmt.Errorf("%s is protected — ask %s to close to end its session", name, name)
		}
		return protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: session.ID, RequestID: &c.request}, nil
	}},
	"session.cancelCountdown": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		return protocol.CancelCountdownMessage{Cmd: protocol.CmdCancelCountdown, SessionID: session.ID, RequestID: &c.request}, nil
	}},
	"session.wait": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		if _, err := c.needs("until", "when "+c.agentName(session)+" is next looked at"); err != nil {
			return nil, err
		}
		until, err := c.until()
		if err != nil {
			return nil, err
		}
		return protocol.WaitSessionMessage{Cmd: protocol.CmdWaitSession, SessionID: session.ID, Until: *until, RequestID: &c.request}, nil
	}},
	"session.phoneNotifications": {message: func(c cardCall) (any, error) {
		session, err := c.agent()
		if err != nil {
			return nil, err
		}
		until, err := c.until()
		if err != nil {
			return nil, err
		}
		switch level := c.args.text("level"); level {
		case "default":
			return protocol.SessionPushBellClearMessage{Cmd: protocol.CmdSessionPushBellClear, SessionID: session.ID, RequestID: c.request}, nil
		case "all", "attention", "none":
			return protocol.SessionPushBellSetMessage{Cmd: protocol.CmdSessionPushBellSet, SessionID: session.ID, Level: protocol.PhonePushLevel(level), Until: instantText(until), RequestID: c.request}, nil
		}
		return nil, errors.New("level is all, attention, none or default")
	}},
	"crew.start": {opens: func(_ cardCall, answer cardAnswer) homegateway.HomeGatewayCardOpens {
		return homegateway.HomeGatewayCardOpens{Session: optionalText(answer.SessionID)}
	}, message: func(c cardCall) (any, error) {
		member, err := c.member()
		return protocol.CrewStartMessage{Cmd: protocol.CmdCrewStart, Member: member, RequestID: &c.request, NoFocus: protocol.Ptr(true)}, err
	}},
	"crew.close": {message: func(c cardCall) (any, error) {
		member, err := c.member()
		return protocol.CrewCloseMessage{Cmd: protocol.CmdCrewClose, Member: member, RequestID: &c.request}, err
	}},
	"bot.new": {opens: func(c cardCall, _ cardAnswer) homegateway.HomeGatewayCardOpens {
		return homegateway.HomeGatewayCardOpens{Session: c.chatOfBot("name")}
	}, message: func(c cardCall) (any, error) {
		if c.args.text("name") == "" {
			return nil, c.opensAMenu("name")
		}
		return protocol.BotNewMessage{Cmd: protocol.CmdBotNew, Name: c.args.text("name"), RequestID: c.request}, nil
	}},
	"bot.set": {message: func(c cardCall) (any, error) {
		bot, err := c.needs("bot", "the bot's id or name")
		message := protocol.BotSetMessage{Cmd: protocol.CmdBotSet, Bot: bot, Name: c.args.given("name"), Description: c.args.given("description"), Instructions: c.args.given("instructions"), RequestID: c.request}
		if err == nil && message.Name == nil && message.Description == nil && message.Instructions == nil {
			err = errors.New("pass at least one of name, description or instructions")
		}
		return message, err
	}},
	"bot.revert": {message: func(c cardCall) (any, error) {
		bot, err := c.needs("bot", "the bot's id or name")
		if err != nil {
			return nil, err
		}
		what, err := c.needs("what", "instructions or description")
		return protocol.BotRevertMessage{Cmd: protocol.CmdBotRevert, Bot: bot, What: protocol.BotText(what), Version: c.args.whole("version"), RequestID: c.request}, err
	}},
	"bot.remove": {always: true, confirm: func(c cardCall) (homegateway.HomeGatewayCardConfirm, error) {
		ref, err := c.needs("bot", "the bot's id or name")
		if err != nil {
			return homegateway.HomeGatewayCardConfirm{}, err
		}
		bot, err := c.d.botNamed(c.profile, ref)
		return homegateway.HomeGatewayCardConfirm{Title: "Remove " + bot.Name + "?", Lead: fmt.Sprintf("Removes %s and closes its chat. Its folder (%s) stays in your Notebook.", bot.Name, bot.Folder), Yes: "Remove bot"}, err
	}, message: func(c cardCall) (any, error) {
		return protocol.BotRemoveMessage{Cmd: protocol.CmdBotRemove, Bot: c.args.text("bot"), RequestID: c.request}, nil
	}},
	"routine.new": {message: func(c cardCall) (any, error) {
		bot, name, prompt := c.args.text("bot"), c.args.text("name"), c.args.text("prompt")
		if bot == "" || name == "" || prompt == "" {
			return nil, errors.New("attn.run(\"routine.new\") needs bot, the bot's id or name, name and prompt")
		}
		return protocol.RoutineNewMessage{Cmd: protocol.CmdRoutineNew, Bot: bot, Name: name, Prompt: prompt, Cron: c.args.given("cron"), At: c.args.given("at"), TimeZone: c.args.given("time_zone"), CatchUp: c.catchUp(), RequestID: c.request}, nil
	}},
	"routine.set": {message: func(c cardCall) (any, error) {
		routine, err := c.routine()
		return protocol.RoutineSetMessage{
			Cmd: protocol.CmdRoutineSet, Routine: routine, Revision: c.args.whole("revision"), Name: c.args.given("name"), Prompt: c.args.given("prompt"), Enabled: c.args.flag("enabled"),
			Cron: c.args.given("cron"), At: c.args.given("at"), TimeZone: c.args.given("time_zone"), CatchUp: c.catchUp(), RequestID: c.request,
		}, err
	}},
	"routine.remove": {message: func(c cardCall) (any, error) {
		routine, err := c.routine()
		return protocol.RoutineRemoveMessage{Cmd: protocol.CmdRoutineRemove, Routine: routine, Revision: c.args.whole("revision"), RequestID: c.request}, err
	}},
	"routine.run": {message: func(c cardCall) (any, error) {
		routine, err := c.routine()
		return protocol.RoutineRunMessage{Cmd: protocol.CmdRoutineRun, Routine: routine, RequestID: c.request}, err
	}},
	"routine.revert": {message: func(c cardCall) (any, error) {
		routine, err := c.routine()
		return protocol.RoutineRevertMessage{Cmd: protocol.CmdRoutineRevert, Routine: routine, Revision: c.args.whole("revision"), RequestID: c.request}, err
	}},
}

func approvePrompt(pr protocol.PR) homegateway.HomeGatewayCardConfirm {
	target, where := "the pull request in "+pr.Repo, "GitHub"
	if title := strings.TrimSpace(pr.Title); title != "" {
		target = fmt.Sprintf("“%s” in %s", title, pr.Repo)
	}
	if host := strings.ToLower(strings.TrimSpace(pr.Host)); host != "" && host != "github.com" {
		where = fmt.Sprintf("GitHub (%s)", host)
	}
	return homegateway.HomeGatewayCardConfirm{Title: fmt.Sprintf("Approve PR #%d?", pr.Number), Lead: fmt.Sprintf("This will approve %s. Your approval will show on %s.", target, where), Yes: "Approve"}
}

func (c cardCall) opensAMenu(pass string) error {
	return fmt.Errorf("attn.run(%q) without %s opens a menu of the desktop app; on the phone, pass %s", c.name, pass, pass)
}

func (c cardCall) pullRequest() (protocol.PR, error) {
	id, err := c.needs("id", "the pull request's id")
	if err != nil {
		return protocol.PR{}, err
	}
	if pr := c.d.store.GetPR(id); pr != nil {
		return *pr, nil
	}
	return protocol.PR{}, fmt.Errorf("no pull request %s", id)
}

func (c cardCall) waitingSeed() (id, tender string, err error) {
	if id, err = c.needs("id", "the seed's id"); err != nil {
		return "", "", err
	}
	facts := c.facts()
	facts.sessions, facts.seeds = c.d.sessionsForProfile(c.profile, false), c.d.cardSeeds(c.profile)
	if seed := facts.seed(id); seed != nil && openWait(*seed) != nil {
		return id, facts.waiterName(*seed), nil
	}
	return "", "", fmt.Errorf("%s is not a growing seed that waits", id)
}

func (c cardCall) endWait(action protocol.SeedWaitEndAction) (any, error) {
	seed, _, err := c.waitingSeed()
	return protocol.SeedWaitEndMessage{Cmd: protocol.CmdSeedWaitEnd, SeedID: seed, Action: action, RequestID: c.request}, err
}

func (c cardCall) facts() *moduleFacts {
	return &moduleFacts{profileID: c.profile, harnesses: c.d.harnessCatalog()}
}

func (c cardCall) agentName(session *protocol.Session) string { return c.facts().displayName(session) }

func (c cardCall) agent() (*protocol.Session, error) {
	id, err := c.needs("id", "the agent's id")
	if err != nil {
		return nil, err
	}
	stored := c.d.profileStore(c.profile).GetSession(protocol.SessionID(id))
	if stored == nil {
		return nil, fmt.Errorf("no agent %s in this profile", id)
	}
	session := c.d.sessionForBroadcast(stored)
	recovers := c.name == "session.close" && session.State == protocol.SessionStateRecoverable
	if host := protocol.Deref(session.Host); host != "" && !recovers && !c.d.machineReached(host) {
		return nil, fmt.Errorf("%s is on a machine attn cannot reach", c.agentName(session))
	}
	return session, nil
}

func (c cardCall) until() (*time.Time, error) {
	asked := c.args.text("until")
	if asked == "" {
		return nil, nil
	}
	at, err := sessionSnoozeInstant(asked, c.d.clock.Now())
	if err != nil {
		return nil, err
	}
	return &at, nil
}

func instantText(at *time.Time) *string {
	if at == nil {
		return nil
	}
	return protocol.Ptr(at.Format(time.RFC3339Nano))
}

func (c cardCall) catchUp() *protocol.RoutineCatchUp {
	return (*protocol.RoutineCatchUp)(c.args.given("catch_up"))
}

func (c cardCall) snoozed(session *protocol.Session) bool {
	until, err := time.Parse(time.RFC3339Nano, protocol.Deref(session.TurnSnoozedUntil))
	return err == nil && until.After(c.d.clock.Now())
}

func (c cardCall) queueActions(session *protocol.Session) (settle, snooze bool) {
	if c.snoozed(session) {
		return false, false
	}
	automations := protocol.Deref(session.AutomationsQueue)
	member := protocol.Deref(session.CrewMember) != ""
	queued := c.d.on(setting.QueueModeEnabled) && !protocol.Deref(session.CommandTerminal) && !automations &&
		!(session.Bot != nil && c.d.botsRefusal() == nil) && (!member || c.d.on(setting.QueueCrewEnabled))
	owes := protocol.Deref(session.TurnOwed) || (session.Attention != nil && fmt.Sprint(session.Attention.Verdict) == "finished")
	return owes && (queued || automations), queued
}

func (c cardCall) member() (string, error) {
	id, err := c.needs("member", "the crew member's id")
	if err != nil {
		return "", err
	}
	if !slices.ContainsFunc(c.d.crewForProfile(c.profile), func(m protocol.CrewMember) bool { return m.ID == id }) {
		return "", fmt.Errorf("no crew member %s in this profile", id)
	}
	return "member:" + id, nil
}

func (c cardCall) routine() (int, error) {
	if routine := c.args.whole("routine"); routine != nil {
		return *routine, nil
	}
	return 0, fmt.Errorf("attn.run(%q) needs routine, the routine's id in automations", c.name)
}

func (c cardCall) chatOfBot(arg string) *string {
	bot, err := c.d.botNamed(c.profile, c.args.text(arg))
	if err != nil {
		return nil
	}
	return optionalText(string(bot.SessionID))
}

func (d *Daemon) runCardCommand(conn *homeGatewayConn, run homegateway.HomeGatewayModuleRun) homegateway.HomeGatewayModuleResult {
	if !d.on(setting.ModulesEnabled) {
		return ended(setting.ModulesEnabled.Refusal())
	}
	source, err := d.home.modules.Running(conn.phone.ProfileID, run.Module)
	if err != nil {
		return ended(refusedModule(err))
	}
	spec, serves := cardCommands[run.Command]
	switch {
	case !serves:
		return ended(fmt.Errorf("attn.run(%q) acts on the desktop app's window, so the phone does not run it", run.Command))
	case protocol.Deref(run.Unprompted):
		return ended(fmt.Errorf("attn.run(%q) needs a press or a key of the person", run.Command))
	}
	call := cardCall{d: d, profile: conn.phone.ProfileID, name: run.Command, request: "card-" + uuid.NewString(), args: cardArgs(run.Args)}
	if spec.confirm != nil && !protocol.Deref(run.Confirmed) && (spec.always || !shippedModule(source)) {
		confirm, err := spec.confirm(call)
		if err != nil {
			return ended(err)
		}
		return homegateway.HomeGatewayModuleResult{Confirm: &confirm}
	}
	message, err := spec.message(call)
	if err != nil {
		return ended(err)
	}
	var answer cardAnswer
	if message != nil {
		if answer, err = d.asThePerson(conn, message, call.request, !spec.unanswered); err != nil {
			return ended(err)
		}
		conn.cards.noteChanged(modules.ReservedName)
	}
	result := ended(nil)
	if spec.opens != nil {
		opens := spec.opens(call, answer)
		result.Opens = &opens
	}
	return result
}

// asThePerson sends the home one message as an app of the phone's profile does, and waits for the
// message that answers it: attn's commands have the same checks for a card on the phone and on the desktop.
func (d *Daemon) asThePerson(conn *homeGatewayConn, message any, request string, answered bool) (cardAnswer, error) {
	raw, err := json.Marshal(message)
	if err != nil {
		return cardAnswer{}, err
	}
	var sent struct {
		Cmd string `json:"cmd"`
	}
	_ = json.Unmarshal(raw, &sent)
	client := &wsClient{send: make(chan outboundMessage, 16), gone: make(chan struct{}), saidHello: true, clientKind: protocol.ClientKindNativeApp, caller: conn.caller, selectedProfileID: conn.phone.ProfileID}
	d.handleClientMessage(client, raw)
	if !answered {
		select {
		case refused := <-client.send:
			return cardAnswer{}, answerOf(refused).err()
		default:
			return cardAnswer{}, nil
		}
	}
	for {
		select {
		case out := <-client.send:
			answer := answerOf(out)
			switch {
			case answer.RequestID == request,
				answer.Event == protocol.EventCommandError && answer.Cmd == sent.Cmd,
				answer.Event == protocol.EventPRActionResult,
				answer.Event == protocol.EventRefreshPRsResult:
				return answer, answer.err()
			}
		case <-conn.ctx.Done():
			return cardAnswer{}, conn.ctx.Err()
		}
	}
}

func answerOf(out outboundMessage) cardAnswer {
	var answer cardAnswer
	_ = json.Unmarshal(out.payload, &answer)
	return answer
}
