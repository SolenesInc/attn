package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const (
	askRepliesForgetKind     = "ask_replies_forget"
	askRepliesForgetInterval = time.Hour
	askRepliesForgetTimeout  = time.Minute
	askReplyShownFor         = 24 * time.Hour
)

func (d *Daemon) asksSettingOn() bool {
	return d.on(setting.AsksEnabled)
}

func (d *Daemon) launchedWithAsks(sessionID protocol.SessionID) bool {
	if intent, ok := d.store.LaunchIntent(sessionID); ok {
		return intent.Asks
	}
	return d.asksSettingOn()
}

func (d *Daemon) askOpen(msg *protocol.AskOpenMessage) (protocol.Ask, error) {
	session, err := d.askingSession(protocol.TrimID(msg.SessionID))
	if err != nil {
		return protocol.Ask{}, err
	}
	openedAt := d.clock.Wall()
	parts, err := ask.Parse(msg.Markdown, openedAt)
	if err != nil {
		return protocol.Ask{}, err
	}
	images, err := parseAskImages(msg.Images)
	if err != nil {
		return protocol.Ask{}, err
	}
	to, err := d.askAddressOf(session, strings.TrimSpace(protocol.Deref(msg.SeedID)))
	if err != nil {
		return protocol.Ask{}, err
	}
	if key, _ := to.Member(); !key.IsZero() {
		if _, retired := d.retiredCrewMember(key.String()); retired {
			return protocol.Ask{}, protocol.Refuse(protocol.RefusalWrongState, "you are retired, so the user takes no new asks from you; file your letter with `{attn handoff}`")
		}
	}
	re, err := d.askThread(session.ID, strings.TrimSpace(protocol.Deref(msg.Re)))
	if err != nil {
		return protocol.Ask{}, err
	}
	host := d.store.StoredHost(session.Host)
	subject := ask.Subject(protocol.Deref(msg.Subject), parts)
	writtenSubject := ""
	if strings.TrimSpace(protocol.Deref(msg.Subject)) != "" {
		writtenSubject = subject
	}
	references, err := d.askReferences(writtenSubject, msg.Markdown, ask.Place{Host: host, BaseDir: msg.BaseDir}, msg.BaseDir, "")
	if err != nil {
		return protocol.Ask{}, err
	}
	id, err := ask.NewID()
	if err != nil {
		return protocol.Ask{}, err
	}
	stored := store.Ask{
		Re:         re,
		ID:         id,
		SessionID:  session.ID,
		To:         to,
		Subject:    subject,
		Markdown:   msg.Markdown,
		BaseDir:    msg.BaseDir,
		Host:       host,
		Cwd:        session.Directory,
		References: references,
		CreatedAt:  openedAt.UTC().Format(time.RFC3339Nano),
	}
	opened, err := d.describeAsk(stored, parts)
	if err != nil {
		return protocol.Ask{}, err
	}
	if err := writeAskImages(id, images); err != nil {
		return protocol.Ask{}, fmt.Errorf("keep the ask's images: %v", err)
	}
	fact := busFact(FactAskOpened, id)
	err = d.store.AddAsk(stored, defaultDueAt(opened.wire), fact)
	if err != nil {
		d.forgetAskImages([]string{id})
	}
	switch {
	case errors.Is(err, store.ErrAskerGone):
		return protocol.Ask{}, errSessionNotLive(session.ID)
	case errors.Is(err, store.ErrAskSeedClosed):
		seedID, _ := to.TenderOf()
		return protocol.Ask{}, fmt.Errorf("%s closed before the ask was saved; ask again", seedID)
	case err != nil:
		return protocol.Ask{}, err
	}
	d.announceCommitted()
	if ask.AwaitsAnswer(parts) {
		if b, ok := d.botOfSession(session.ID); ok {
			d.placeBotQuestion(b, opened.wire)
		}
	}
	return opened.wire, nil
}

func (d *Daemon) askThread(sessionID protocol.SessionID, earlierID string) (*protocol.AskThread, error) {
	if earlierID == "" {
		return nil, nil
	}
	profileID, err := d.store.SessionProfileID(sessionID)
	if err != nil {
		return nil, errSessionNotLive(sessionID)
	}
	stored, err := d.profileStore(profileID).GetAsk(earlierID)
	if errors.Is(err, store.ErrAskGone) {
		return &protocol.AskThread{AskID: earlierID}, nil
	}
	if profiles.CodeOf(err) == profiles.CodeCrossProfile {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "%s is not an ask of this session or of an agent it oversees, so a new ask cannot follow it; ask without naming an earlier ask", earlierID)
	}
	if err != nil {
		return nil, err
	}
	earlier, err := d.readAsk(stored)
	if err != nil {
		return nil, err
	}
	if d.askReach(sessionID, d.askAddressHeldBy(sessionID), earlier) == askOutOfReach {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "%s is not an ask of this session or of an agent it oversees, so a new ask cannot follow it; ask without naming an earlier ask", earlierID)
	}
	thread := &protocol.AskThread{AskID: earlier.stored.ID, Subject: protocol.Ptr(earlier.stored.Subject)}
	if reply := earlier.wire.Reply; reply != nil && !protocol.Deref(reply.Dismissed) {
		answer, err := ask.Answered(earlier.wire)
		if err != nil {
			return nil, err
		}
		thread.Answer, thread.AnsweredAt = protocol.Ptr(answer), protocol.Ptr(reply.AnsweredAt)
	}
	return thread, nil
}

func (d *Daemon) handleAskOpen(conn net.Conn, msg *protocol.AskOpenMessage) {
	opened, err := d.askOpen(msg)
	if err != nil {
		_ = json.NewEncoder(conn).Encode(command.Response(nil, command.AsRefusal(err)))
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, AskOpenResult: &opened})
}

func (d *Daemon) askAmend(msg *protocol.AskAmendMessage) (protocol.Ask, error) {
	shown, _, err := d.reachableOpenAsk(protocol.TrimID(msg.SessionID), msg.AskID)
	if err != nil {
		return protocol.Ask{}, err
	}
	if strings.TrimSpace(msg.Markdown) == "" {
		return protocol.Ask{}, protocol.Refuse(protocol.RefusalInvalidInput, "the amendment has no markdown; write what changed")
	}
	parts, err := ask.Parse(msg.Markdown, d.clock.Wall())
	if err != nil {
		return protocol.Ask{}, err
	}
	if len(ask.Questions(parts)) > 0 {
		return protocol.Ask{}, protocol.Refuse(protocol.RefusalInvalidInput, "an amendment adds markdown and cannot hold a question block, so %s keeps the questions the user is answering; to ask something new, open another ask with `{attn ask}`", shown.stored.ID)
	}
	if !slices.Equal(ask.ImagePaths(parts, msg.BaseDir), ask.ImagePaths(parts, shown.stored.BaseDir)) {
		return protocol.Ask{}, protocol.Refuse(protocol.RefusalInvalidInput, "the user's view resolves the ask's images against %s, where %s was opened; name each image of the amendment by its absolute path", shown.stored.BaseDir, shown.stored.ID)
	}
	held := len(shown.stored.Markdown)
	for _, amendment := range shown.stored.Amendments {
		held += len(amendment.Markdown)
	}
	if held+len(msg.Markdown) > ask.MaxMarkdownBytes {
		return protocol.Ask{}, protocol.Refuse(protocol.RefusalInvalidInput, "an ask holds at most %d KiB of markdown, its amendments included; %s holds %d bytes, and this amendment adds %d. Close it and open another ask",
			ask.MaxMarkdownBytes>>10, shown.stored.ID, held, len(msg.Markdown))
	}
	references, err := d.askReferences("", msg.Markdown, ask.Place{Host: shown.stored.Host, BaseDir: shown.stored.BaseDir}, msg.BaseDir, shown.stored.ID)
	if err != nil {
		return protocol.Ask{}, err
	}
	images, err := parseAskImages(msg.Images)
	if err != nil {
		return protocol.Ask{}, err
	}
	if err := refuseImagesThatReplaceSavedOnes(shown.stored.ID, images); err != nil {
		return protocol.Ask{}, err
	}
	if err := refuseImagesPastTheAsksLimit(shown.stored.ID, images); err != nil {
		return protocol.Ask{}, err
	}
	added, err := addAskImages(shown.stored.ID, images)
	if err != nil {
		return protocol.Ask{}, fmt.Errorf("keep the amendment's images: %v", err)
	}
	pausepoint.At(pausepoint.AskAmendmentImagesWritten)
	fact := busFact(FactAskAmended, shown.stored.ID)
	ps := d.profileStore(shown.profileID)
	err = ps.AmendAsk(shown.stored.ID, store.AskAmendment{Markdown: msg.Markdown, AmendedAt: d.clock.Wall(), References: references}, fact)
	if errors.Is(err, store.ErrAskNotOpen) {
		if err := removeAddedAskImages(shown.stored.ID, added); err != nil {
			d.logf("asks: removing the images of an amendment that %s no longer takes: %v", shown.stored.ID, err)
		}
		return protocol.Ask{}, errAskGone
	}
	if err != nil {
		return protocol.Ask{}, err
	}
	d.announceCommitted()
	stored, err := ps.GetAsk(shown.stored.ID)
	if err != nil {
		return protocol.Ask{}, err
	}
	amended, err := d.readAsk(stored)
	if err != nil {
		return protocol.Ask{}, err
	}
	return amended.wire, nil
}

func (d *Daemon) handleAskAmend(conn net.Conn, msg *protocol.AskAmendMessage) {
	amended, err := d.askAmend(msg)
	if err != nil {
		_ = json.NewEncoder(conn).Encode(command.Response(nil, command.AsRefusal(err)))
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, AskAmendResult: &amended})
}

func (d *Daemon) askAddressOf(session *protocol.Session, ref string) (who.Address, error) {
	seedID := ref
	if ref != "" {
		var err error
		if seedID, err = d.resolveSeedRef(ref, session.ProfileID); err != nil {
			return who.Address{}, err
		}
	}
	if seedID == "" {
		if stake, ok := d.gardenDispatchCrown(session.ID); ok && stake != "" && d.holdsInbox(session.ID, who.ToTenderOf(stake)) {
			return who.ToTenderOf(stake), nil
		}
		return d.inboxAddressOf(session.ID), nil
	}
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return who.Address{}, err
	}
	if seed.ProfileID != session.ProfileID {
		return who.Address{}, d.requireSeedInProfile(seed.ID, session.ProfileID, false)
	}
	to := who.ToTenderOf(seed.ID)
	if d.holdsInbox(session.ID, to) {
		return to, nil
	}
	if !seed.Tender.IsZero() {
		return who.Address{}, fmt.Errorf("%s is being tended by %s, and an ask is about a seed you tend; ask without naming a seed", seed.ID, d.partyName(seed.Tender))
	}
	return who.Address{}, protocol.Refuse(protocol.RefusalWrongState, "nobody is tending %s, and an ask is about a seed you tend; tend it first ({attn seed tend %s}), or ask without naming a seed", seed.ID, seed.ID)
}

func (d *Daemon) holdsInbox(sessionID protocol.SessionID, a who.Address) bool {
	holder := d.inboxHolder(a)
	return holder != nil && holder.ID == sessionID
}

func (d *Daemon) askAddressHeldBy(sessionID protocol.SessionID) func(who.Address) bool {
	roles := d.inboxRoleAddresses(sessionID)
	return func(to who.Address) bool {
		if _, seed := to.TenderOf(); seed {
			return d.holdsInbox(sessionID, to)
		}
		return slices.Contains(roles, to)
	}
}

func (d *Daemon) askingSession(sessionID protocol.SessionID) (*protocol.Session, error) {
	profileID, err := d.store.SessionProfileID(sessionID)
	var session *protocol.Session
	if err == nil {
		session = d.profileStore(profileID).GetSession(sessionID)
	}
	if sessionID == "" || session == nil {
		return nil, errSessionNotLive(sessionID)
	}
	if !d.launchedWithAsks(sessionID) {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "asks are off for this session because it launched without them; ask in the conversation instead, and run `{attn turn open}` if a notification started your run")
	}
	return session, nil
}

func errSessionNotLive(sessionID protocol.SessionID) error {
	return fmt.Errorf("session %q is not live in attn", sessionID)
}

type askReach int

const (
	askOutOfReach askReach = iota
	askHeld
	askOverseen
	askOfSameBot
)

func (d *Daemon) askReach(sessionID protocol.SessionID, held func(who.Address) bool, a shownAsk) askReach {
	switch {
	case held(a.stored.To), d.askerOf(a.stored) == who.Session(sessionID):
		return askHeld
	case a.profileID != "" && (gardenStanding{daemon: d, profileID: a.profileID}).Oversees(who.Session(sessionID).Actor(), d.askerOf(a.stored)):
		return askOverseen
	}
	return askOutOfReach
}

func (d *Daemon) askerOf(a store.Ask) who.Party {
	if seedID, ok := a.To.TenderOf(); ok {
		seed, _, err := d.readSeed(seedID)
		if err != nil {
			return who.Party{}
		}
		if !seed.Tender.IsZero() {
			return seed.Tender
		}
		return who.Session(a.SessionID)
	}
	if key, ok := a.To.Member(); ok {
		return who.Member(key)
	}
	return who.Session(a.SessionID)
}

func (d *Daemon) registerAskCommands(commands *commandRegistry) {
	onSocket(commands, protocol.CmdAskOpen, servedInRecovery, d.handleAskOpen)
	onSocket(commands, protocol.CmdAskAmend, servedInRecovery, d.handleAskAmend)
	onApp(commands, protocol.CmdAskAnswer, func(client *wsClient, msg *protocol.AskAnswerMessage) way {
		if stored, err := d.clientStore(client).GetOpenAsk(strings.TrimSpace(msg.AskID)); err == nil {
			if holder := d.inboxHolder(d.replyAddress(stored)); holder != nil {
				return d.besideClientInOrderWhenRemote(holder.ID)
			}
		}
		return holdsClient(client, msg)
	}, servedInRecovery, d.handleAskAnswer)
	onApp(commands, protocol.CmdAskFollowUp, func(client *wsClient, msg *protocol.AskFollowUpMessage) way {
		if stored, err := d.clientStore(client).GetAsk(strings.TrimSpace(msg.AskID)); err == nil {
			if holder := d.inboxHolder(d.replyAddress(stored)); holder != nil {
				return d.besideClientInOrderWhenRemote(holder.ID)
			}
		}
		return holdsClient(client, msg)
	}, servedInRecovery, d.handleAskFollowUp)
	onApp(commands, protocol.CmdAskDismiss, func(client *wsClient, msg *protocol.AskDismissMessage) way {
		if stored, err := d.clientStore(client).GetOpenAsk(strings.TrimSpace(msg.AskID)); err == nil {
			return d.besideClientInOrderWhenRemote(stored.SessionID)
		}
		return holdsClient(client, msg)
	}, servedInRecovery, d.handleAskDismiss)
	onApp(commands, protocol.CmdAskGet, besideClient, servedInRecovery, d.handleAskGet).quiet()
	onApp(commands, protocol.CmdFileOpen, besideClient, servedInRecovery, d.handleFileOpen).quiet()
	onAppCall(commands, protocol.CmdFileBring, besideClient, servedInRecovery, d.handleFileBring).quiet()
	onApp(commands, protocol.CmdAskSeedMentions, besideClient, servedInRecovery, d.handleAskSeedMentions).quiet()
}

func (d *Daemon) handleAskGet(client *wsClient, msg *protocol.AskGetMessage) {
	profileID := client.selectedProfile()
	read := protocol.AskReadMessage{Event: protocol.EventAskRead, AskID: msg.AskID}
	stored, err := d.profileStore(profileID).GetAsk(msg.AskID)
	if err == nil {
		var shown shownAsk
		if shown, err = d.readAsk(stored); err == nil && askShownIn(profileID, shown.profileID) {
			read.Ask = &shown.wire
		}
	}
	if err != nil && !errors.Is(err, store.ErrAskGone) {
		d.logf("asks: read %s: %v", msg.AskID, err)
	}
	d.sendToClient(client, read)
}

func (d *Daemon) askList(sessionID protocol.SessionID) (*protocol.AskListResult, error) {
	profileID, err := d.store.SessionProfileID(sessionID)
	if err != nil || d.profileStore(profileID).GetSession(sessionID) == nil {
		return nil, errSessionNotLive(sessionID)
	}
	result := &protocol.AskListResult{Enabled: d.launchedWithAsks(sessionID), Asks: []protocol.Ask{}, Overseen: []protocol.OverseenAsk{}}
	held := d.askAddressHeldBy(sessionID)
	for _, a := range d.asks() {
		if a.stored.Reply != nil {
			continue
		}
		switch d.askReach(sessionID, held, a) {
		case askHeld:
			result.Asks = append(result.Asks, a.wire)
		case askOverseen:
			result.Overseen = append(result.Overseen, protocol.OverseenAsk{Ask: a.wire, From: d.actorView(d.askerOf(a.stored).Actor())})
		}
	}
	return result, nil
}

func (d *Daemon) reachableOpenAsk(sessionID protocol.SessionID, askID string) (shownAsk, askReach, error) {
	shown, reach, err := d.reachableAsk(sessionID, askID)
	if err == nil && reach == askOfSameBot {
		return shownAsk{}, askOutOfReach, errAskUnreachable(askID)
	}
	if err == nil && shown.stored.Reply != nil {
		return shownAsk{}, askOutOfReach, protocol.Refuse(protocol.RefusalWrongState, "%s is no longer open; read what became of it with `{attn ask show %s}`", askID, askID)
	}
	return shown, reach, err
}

func errAskUnreachable(askID string) error {
	return fmt.Errorf("%s is not an open ask of this session or of an agent it oversees, nor one that closed in the last day", askID)
}

func (d *Daemon) reachableAsk(sessionID protocol.SessionID, askID string) (shownAsk, askReach, error) {
	unreachable := errAskUnreachable(askID)
	profileID, err := d.store.SessionProfileID(sessionID)
	if err != nil {
		return shownAsk{}, askOutOfReach, unreachable
	}
	stored, err := d.profileStore(profileID).GetAsk(strings.TrimSpace(askID))
	if err != nil {
		return shownAsk{}, askOutOfReach, unreachable
	}
	shown, err := d.readAsk(stored)
	if err != nil {
		return shownAsk{}, askOutOfReach, err
	}
	reach := d.askReach(sessionID, d.askAddressHeldBy(sessionID), shown)
	if reach == askOutOfReach && d.sameBotRuns(sessionID, shown.stored.SessionID) {
		return shown, askOfSameBot, nil
	}
	if reach == askOutOfReach {
		return shownAsk{}, askOutOfReach, unreachable
	}
	return shown, reach, nil
}

func (d *Daemon) askShow(sessionID protocol.SessionID, askID string) (*protocol.AskShowResult, error) {
	shown, reach, err := d.reachableAsk(sessionID, askID)
	if err != nil {
		return nil, err
	}
	outcome, err := ask.Outcome(shown.wire)
	if err != nil {
		return nil, err
	}
	return &protocol.AskShowResult{
		Ask: shown.wire, Markdown: shown.stored.Markdown, Outcome: optionalText(outcome), From: d.actorView(d.askerOf(shown.stored).Actor()), Held: reach == askHeld, Overseen: optionalTrue(reach == askOverseen),
	}, nil
}

func (d *Daemon) askClose(sessionID protocol.SessionID, askID, reason string) (*protocol.AskCloseResult, error) {
	shown, reach, err := d.reachableOpenAsk(sessionID, askID)
	if err != nil {
		return nil, err
	}
	reason = strings.TrimSpace(reason)
	if reach == askOverseen && reason == "" {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "%s is not your ask. Say why you withdraw it, and attn tells its asker: {attn ask close %s -m \"<why>\"}",
			shown.stored.ID, shown.stored.ID)
	}
	if err := d.profileStore(shown.profileID).CloseAsk(shown.stored.ID, busFact(FactAskClosed, shown.stored.ID)); err != nil {
		return nil, err
	}
	if reach == askOverseen {
		d.tellWithdrawnAsk(sessionID, shown.stored, reason)
	}
	d.announceClosedAsks([]string{shown.stored.ID})
	return &protocol.AskCloseResult{ID: shown.stored.ID}, nil
}

func (d *Daemon) askListForProfile(profileID string) (*protocol.AskListResult, error) {
	if profileID == "" {
		return nil, errors.New("no profile selected")
	}
	result := &protocol.AskListResult{Enabled: true, Asks: []protocol.Ask{}, Overseen: []protocol.OverseenAsk{}}
	for _, a := range d.asks() {
		if a.stored.Reply != nil || !askShownIn(profileID, a.profileID) {
			continue
		}
		result.Asks = append(result.Asks, a.wire)
	}
	return result, nil
}

func (d *Daemon) openAskInProfile(profileID, askID string) (shownAsk, error) {
	unreachable := fmt.Errorf("%s is not an open ask in this profile", askID)
	stored, err := d.profileStore(profileID).GetOpenAsk(strings.TrimSpace(askID))
	if err != nil {
		return shownAsk{}, unreachable
	}
	shown, err := d.readAsk(stored)
	if err != nil {
		return shownAsk{}, err
	}
	if !askShownIn(profileID, shown.profileID) {
		return shownAsk{}, unreachable
	}
	return shown, nil
}

func (d *Daemon) askShowForProfile(profileID, askID string) (*protocol.AskShowResult, error) {
	shown, err := d.openAskInProfile(profileID, askID)
	if err != nil {
		return nil, err
	}
	return &protocol.AskShowResult{
		Ask: shown.wire, Markdown: shown.stored.Markdown, From: d.actorView(d.askerOf(shown.stored).Actor()), Held: false,
	}, nil
}

func (d *Daemon) askCloseForProfile(profileID, askID, reason string, by who.Actor) (*protocol.AskCloseResult, error) {
	shown, err := d.openAskInProfile(profileID, askID)
	if err != nil {
		return nil, err
	}
	if reason = strings.TrimSpace(reason); reason == "" {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "say why you withdraw %s in {reason}, and attn tells its asker", shown.stored.ID)
	}
	if err := d.profileStore(profileID).CloseAsk(shown.stored.ID, busFact(FactAskClosed, shown.stored.ID)); err != nil {
		return nil, err
	}
	d.tellWithdrawnAskAs(by, "", shown.stored, reason)
	d.announceClosedAsks([]string{shown.stored.ID})
	return &protocol.AskCloseResult{ID: shown.stored.ID}, nil
}

func (d *Daemon) tellWithdrawnAsk(overseer protocol.SessionID, withdrawn store.Ask, reason string) {
	d.tellWithdrawnAskAs(d.partyOfSession(overseer).Actor(), overseer, withdrawn, reason)
}

func (d *Daemon) tellWithdrawnAskAs(by who.Actor, overseer protocol.SessionID, withdrawn store.Ask, reason string) {
	text := fmt.Sprintf("%s withdrew the ask %s (%q) from the user, so no answer will come. Why: %s",
		d.actorView(by).Name, withdrawn.ID, withdrawn.Subject, reason)
	if seedID, ok := withdrawn.To.TenderOf(); ok {
		if _, err := d.appendSeedNote(seedID, text, by, garden.NoteKindNote, nil, false, overseer); err != nil {
			d.logf("asks: noting the withdrawal of %s on %s: %v", withdrawn.ID, seedID, err)
		}
	}
	beforeSave := d.clock.Now()
	message := inbox.Message{ID: uuid.NewString(), Sender: by, Body: text, CreatedAt: d.clock.Wall().UTC().Format(time.RFC3339Nano)}
	if _, client := by.Client(); client {
		message.AsUser = true
		message.Body = fmt.Sprintf("I withdrew the ask %s (%q), so no answer will come. Why: %s", withdrawn.ID, withdrawn.Subject, reason)
	}
	to := d.replyAddress(withdrawn)
	if err := d.store.PutPeerMessage(message, to); err != nil {
		d.logf("asks: telling %s that %s was withdrawn: %v", to, withdrawn.ID, err)
		return
	}
	d.deliverSavedInbox(to, message.ID, beforeSave)
}

func (d *Daemon) seedOpenAsks(seedID string) []protocol.SeedOpenAsk {
	asks, err := d.store.OpenAsksTo(who.ToTenderOf(seedID))
	if err != nil {
		d.logf("asks: reading the open asks about %s: %v", seedID, err)
	}
	open := make([]protocol.SeedOpenAsk, 0, len(asks))
	for _, a := range asks {
		open = append(open, protocol.SeedOpenAsk{ID: a.ID, Subject: a.Subject, CreatedAt: a.CreatedAt, NeedsNoAnswer: optionalTrue(!awaitsAnswer(a))})
	}
	return open
}

func (d *Daemon) handleAskAnswer(client *wsClient, msg *protocol.AskAnswerMessage) {
	result := protocol.AskAnswerResultMessage{Event: protocol.EventAskAnswerResult, RequestID: msg.RequestID, AskID: msg.AskID}
	if err := d.answerAsk(msg, client.selectedProfile(), who.User()); err != nil {
		d.logf("asks: answer to %s refused: %v", msg.AskID, err)
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

var errAskGone = errors.New("this ask was already answered or withdrawn")

type askValidationError struct{ err error }

func (e askValidationError) Error() string { return e.err.Error() }
func (e askValidationError) Unwrap() error { return e.err }

func (d *Daemon) answerAsk(msg *protocol.AskAnswerMessage, profileID string, by who.Actor) error {
	askID := strings.TrimSpace(msg.AskID)
	submission := strings.TrimSpace(protocol.Deref(msg.AnswerID))
	stored, err := d.profileStore(profileID).GetOpenAsk(askID)
	if errors.Is(err, store.ErrAskNotOpen) {
		if submission != "" && d.answerAlreadyCommitted(profileID, askID, submission) {
			return nil
		}
		return errAskGone
	}
	if profiles.CodeOf(err) == profiles.CodeCrossProfile {
		return errAskGone
	}
	if err != nil {
		return err
	}
	shown, err := d.readAsk(stored)
	if err != nil {
		return err
	}
	if !askShownIn(profileID, shown.profileID) {
		return errAskGone
	}
	to, err := d.answerAddress(profileID, stored, protocol.Deref(msg.ToChief))
	if err != nil {
		return err
	}
	if err := d.commitAnswer(profileID, stored, shown.wire, msg, to, by); err != nil {
		return err
	}
	d.kickInboxAfterCommit(to)
	d.announceCommitted()
	if holder := d.inboxHolder(d.replyAddress(stored)); holder != nil && holder.State != protocol.SessionStatePendingApproval {
		d.handBackTurn(holder.ID)
	}
	return nil
}

func askAnswerItemID(askID, submission string) string {
	return "ask-answer:" + askID + ":" + submission
}

func (d *Daemon) answerAlreadyCommitted(profileID, askID, submission string) bool {
	stored, err := d.profileStore(profileID).GetAsk(askID)
	if err != nil {
		return false
	}
	shown, err := d.readAsk(stored)
	if err != nil || !askShownIn(profileID, shown.profileID) {
		return false
	}
	_, exists, err := d.store.InboxItem(askAnswerItemID(stored.ID, submission))
	return err == nil && exists
}

func (d *Daemon) commitAnswer(profileID string, stored store.Ask, wire protocol.Ask, msg *protocol.AskAnswerMessage, to who.Address, by who.Actor) error {
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	ids := slices.Clone(msg.Attachments)
	for _, answer := range msg.Answers {
		ids = append(ids, answer.Attachments...)
	}
	files, err := d.answerFiles(profileID, stored.ID, ids)
	if err != nil {
		return err
	}
	names := d.answerArtifactNames(profileID, msg)
	text, err := ask.Reply(wire, msg.Answers, protocol.Deref(msg.Note), files, msg.ArtifactsSeen, names)
	if err != nil {
		return askValidationError{err: err}
	}
	reply := protocol.AskReply{Answers: msg.Answers, Note: msg.Note, Attachments: files}
	itemID := uuid.NewString()
	submission := strings.TrimSpace(protocol.Deref(msg.AnswerID))
	if submission != "" {
		itemID = askAnswerItemID(stored.ID, submission)
		if _, exists, err := d.store.InboxItem(itemID); err != nil {
			return err
		} else if exists {
			return nil
		}
	}
	answer := inbox.Item{ID: itemID, To: to, Kind: inbox.AskAnswer, Source: stored.ID, Text: d.addressedText(stored, to, text)}
	inBotChat := d.askedInBotChat(stored, to)
	if inBotChat {
		answer.Key = askAnsweredKey + stored.ID
		if answer.Text, err = ask.ReplyToBot(wire, msg.Answers, protocol.Deref(msg.Note), files, msg.ArtifactsSeen, names); err != nil {
			return err
		}
	}
	closedFact := busFact(FactAskClosed, stored.ID)
	if seedID, seed := stored.To.TenderOf(); seed {
		note := garden.Note{Seed: seedID, Kind: garden.NoteKindAnswer, Body: text}
		if _, client := by.Client(); client {
			note.Author = by
		}
		err = d.replyToAskWithNote(profileID, stored.ID, reply, &answer, note, closedFact)
	} else {
		err = d.profileStore(profileID).ReplyToAsk(stored.ID, reply, &answer, d.clock.Wall(), closedFact)
	}
	if errors.Is(err, store.ErrAskNotOpen) || errors.Is(err, store.ErrInboxItemExists) {
		if submission != "" && d.answerAlreadyCommitted(profileID, stored.ID, submission) {
			return nil
		}
		return errAskGone
	}
	if err != nil {
		return fmt.Errorf("save the answer: %w", err)
	}
	if inBotChat {
		d.userActedInChat(stored.SessionID)
	}
	return nil
}

func (d *Daemon) userActedInChat(session protocol.SessionID) {
	chat, err := d.chatOf(session)
	if err == nil {
		err = chat.UserActed(d.life.Context(), session)
	}
	if err != nil {
		d.logf("asks: end what waits for the user in chat %s: %v", session, err)
	}
}

// askedInBotChat reports whether a bot asked from its own chat and `to` is that chat.
func (d *Daemon) askedInBotChat(asked store.Ask, to who.Address) bool {
	_, bots := d.botOfSession(asked.SessionID)
	return bots && to == asked.To && d.holdsInbox(asked.SessionID, to)
}

func (d *Daemon) answerArtifactNames(profileID string, msg *protocol.AskAnswerMessage) map[string]string {
	named := slices.Clone(msg.ArtifactsSeen)
	for _, answer := range msg.Answers {
		if answer.Artifact != nil {
			named = append(named, *answer.Artifact)
		}
	}
	ps := d.profileStore(profileID)
	names := map[string]string{}
	for _, seen := range named {
		if artifact, err := ps.Artifact(seen.ArtifactID); err == nil {
			names[artifact.ID] = artifact.Name
		}
	}
	return names
}

func (d *Daemon) answerFiles(profileID, askID string, ids []string) ([]protocol.Attachment, error) {
	ps := d.profileStore(profileID)
	owner := protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAsk, ID: askID}
	files := make([]protocol.Attachment, 0, len(ids))
	for _, id := range ids {
		a, err := ps.Attachment(id)
		if err != nil {
			return nil, err
		}
		if a == nil || a.Owner != owner {
			return nil, fmt.Errorf("attachment %s was not uploaded for this ask", id)
		}
		if a.State != store.AttachmentReady {
			return nil, fmt.Errorf("attachment %s (%q) is %s, expected ready", id, a.Attachment.Name, a.State)
		}
		files = append(files, a.Attachment)
	}
	return files, nil
}

func (d *Daemon) replyToAskWithNote(profileID, askID string, reply protocol.AskReply, answer *inbox.Item, note garden.Note, extra ...store.BusEvent) error {
	_, _, err := d.mintAndWriteNote(note, false, "", func(write store.DocumentWrite, fact store.BusEvent, events []store.BusEvent, now time.Time) (store.DocumentWriteResult, []int64, error) {
		return d.profileStore(profileID).ReplyToAskWithNote(askID, reply, answer, write, fact, events, now, extra...)
	})
	return err
}

func (d *Daemon) handleAskDismiss(client *wsClient, msg *protocol.AskDismissMessage) {
	result := protocol.AskDismissResultMessage{Event: protocol.EventAskDismissResult, RequestID: msg.RequestID, AskID: msg.AskID}
	if err := d.dismissAsk(msg.AskID, client.selectedProfile()); err != nil {
		d.logf("asks: dismissing %s refused: %v", msg.AskID, err)
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

var errAskHasQuestions = errors.New("this ask has questions, so it takes an answer; it cannot be dismissed")

func (d *Daemon) dismissAsk(askID, profileID string) error {
	stored, err := d.profileStore(profileID).GetAsk(strings.TrimSpace(askID))
	if errors.Is(err, store.ErrAskGone) || profiles.CodeOf(err) == profiles.CodeCrossProfile {
		return errAskGone
	}
	if err != nil {
		return err
	}
	shown, err := d.readAsk(stored)
	switch {
	case err != nil:
		return err
	case !askShownIn(profileID, shown.profileID):
		return errAskGone
	case stored.Reply != nil && protocol.Deref(stored.Reply.Dismissed):
		return nil
	case stored.Reply != nil:
		return errAskGone
	case ask.AwaitsAnswer(shown.wire.Parts):
		return errAskHasQuestions
	}
	if err := d.commitDismissal(profileID, stored, shown.wire); err != nil {
		return err
	}
	d.announceCommitted()
	d.settleDismissedAsker(profileID, stored.SessionID)
	return nil
}

func (d *Daemon) commitDismissal(profileID string, stored store.Ask, wire protocol.Ask) error {
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	reply := protocol.AskReply{Answers: []protocol.AskAnswer{}, Dismissed: protocol.Ptr(true)}
	closedFact := busFact(FactAskClosed, stored.ID)
	var err error
	if seedID, seed := stored.To.TenderOf(); seed {
		note := garden.Note{Seed: seedID, Kind: garden.NoteKindNote, Body: ask.Dismissed(wire)}
		err = d.replyToAskWithNote(profileID, stored.ID, reply, nil, note, closedFact)
	} else {
		err = d.profileStore(profileID).ReplyToAsk(stored.ID, reply, nil, d.clock.Wall(), closedFact)
	}
	if errors.Is(err, store.ErrAskNotOpen) {
		return errAskGone
	}
	if err != nil {
		return fmt.Errorf("save the dismissal: %w", err)
	}
	return nil
}

func (d *Daemon) settleDismissedAsker(profileID string, asker protocol.SessionID) {
	session := d.profileStore(profileID).GetSession(asker)
	if session == nil || session.State == protocol.SessionStatePendingApproval {
		return
	}
	open, err := d.profileStore(profileID).OpenAsksFrom(asker)
	if err != nil {
		d.logf("asks: reading the other open asks of %s: %v", asker, err)
		return
	}
	if len(open) > 0 {
		return
	}
	if err := d.closeTurn(asker, sessionmonitor.Settle); err != nil {
		d.logf("asks: settling %s after its ask was dismissed: %v", asker, err)
	}
}

func (d *Daemon) handleAskFollowUp(client *wsClient, msg *protocol.AskFollowUpMessage) {
	result := protocol.AskFollowUpResultMessage{Event: protocol.EventAskFollowUpResult, RequestID: msg.RequestID, AskID: msg.AskID}
	if holder, err := d.followUpAsk(msg, client.selectedProfile()); err != nil {
		d.logf("asks: follow-up to %s refused: %v", msg.AskID, err)
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
		if holder != nil {
			result.Holder = protocol.Ptr(holder.ID)
		}
	}
	d.sendToClient(client, result)
}

var (
	errAskForgotten = errors.New("attn no longer keeps this ask, so it takes no follow-up")
	errAskStillOpen = errors.New("this ask is still open; answer it instead")
)

func (d *Daemon) followUpAsk(msg *protocol.AskFollowUpMessage, profileID string) (*protocol.Session, error) {
	stored, err := d.profileStore(profileID).GetAsk(strings.TrimSpace(msg.AskID))
	if errors.Is(err, store.ErrAskGone) || profiles.CodeOf(err) == profiles.CodeCrossProfile {
		return nil, errAskForgotten
	}
	if err != nil {
		return nil, err
	}
	shown, err := d.readAsk(stored)
	if err != nil {
		return nil, err
	}
	if !askShownIn(profileID, shown.profileID) {
		return nil, errAskForgotten
	}
	if stored.Reply == nil {
		return nil, errAskStillOpen
	}
	itemID := uuid.NewString()
	if submission := protocol.Deref(msg.FollowUpID); submission != "" {
		itemID = "ask-follow-up:" + stored.ID + ":" + submission
		if prior, exists, err := d.store.InboxItem(itemID); err != nil {
			return nil, err
		} else if exists {
			return d.inboxHolder(prior.To), nil
		}
	}
	to, err := d.answerAddress(profileID, stored, protocol.Deref(msg.ToChief))
	if err != nil {
		return nil, err
	}
	text, err := ask.FollowUp(shown.wire, msg.Text)
	if err != nil {
		return nil, err
	}
	followUp := inbox.Item{ID: itemID, To: to, Kind: inbox.AskAnswer, Source: stored.ID, Text: d.addressedText(stored, to, text)}
	inBotChat := d.askedInBotChat(stored, to)
	if inBotChat {
		if _, err := ask.FollowUpToBot(stored.Subject, msg.Text); err != nil {
			return nil, err
		}
		followUp.Key, followUp.Text = askFollowUpKey+itemID, strings.TrimSpace(msg.Text)
	}
	if seedID, seed := stored.To.TenderOf(); seed {
		note := garden.Note{Seed: seedID, Kind: garden.NoteKindAnswer, Body: text}
		_, _, err = d.mintAndWriteNote(note, false, "", func(write store.DocumentWrite, fact store.BusEvent, events []store.BusEvent, now time.Time) (store.DocumentWriteResult, []int64, error) {
			return d.store.PutInboxWithNote(followUp, write, fact, events, now)
		})
	} else {
		err = d.store.PutNewInbox(followUp, d.clock.Wall())
	}
	if errors.Is(err, store.ErrInboxItemExists) {
		return d.inboxHolder(to), nil
	}
	if err != nil {
		return nil, fmt.Errorf("save the follow-up: %w", err)
	}
	if inBotChat {
		d.userActedInChat(stored.SessionID)
	}
	d.kickInboxAfterCommit(to)
	holder := d.inboxHolder(to)
	if holder != nil && to == d.replyAddress(stored) && holder.State != protocol.SessionStatePendingApproval {
		d.handBackTurn(holder.ID)
	}
	return holder, nil
}

func (d *Daemon) answerAddress(profileID string, stored store.Ask, toChief bool) (who.Address, error) {
	if !toChief {
		return d.replyAddress(stored), nil
	}
	if !d.askStranded(stored, "") {
		return who.Address{}, protocol.Refuse(protocol.RefusalWrongState, "%s is not stranded: %s takes the answer, so send it there instead of to the Chief", stored.ID, d.askTaker(stored))
	}
	chief, ok := d.chiefParty(profileID)
	if !ok {
		return who.Address{}, protocol.Refuse(protocol.RefusalWrongState, "this profile has no Chief to take the answer to %s", stored.ID)
	}
	if member, _ := d.chiefMember(profileID); member.Harness() == "" && d.inboxHolder(chief.Address()) == nil {
		return who.Address{}, memberHasNoHarness(member)
	}
	return chief.Address(), nil
}

func (d *Daemon) replyAddress(a store.Ask) who.Address {
	seedID, toSeed := a.To.TenderOf()
	if !toSeed || awaitsAnswer(a) {
		return a.To
	}
	if seed, _, err := d.readSeed(seedID); err != nil || !seed.Tender.IsZero() {
		return a.To
	}
	if asker := d.inboxAddressOf(a.SessionID); d.inboxHolder(asker) != nil {
		return asker
	}
	return a.To
}

func (d *Daemon) askTaker(a store.Ask) string {
	if name, held := d.addresseeName(d.replyAddress(a)); held {
		return name
	}
	seedID, _ := a.To.TenderOf()
	return fmt.Sprintf("the tender of %s, whom an answer wakes from its wait", seedID)
}

func (d *Daemon) askerName(profileID string, id protocol.SessionID) string {
	ps := d.profileStore(profileID)
	if entry := ps.SessionLedgerEntry(id); ps.GetSession(id) == nil && entry != nil && entry.Label != "" {
		return fmt.Sprintf("%s (session %s)", entry.Label, shortSessionID(id))
	}
	return d.partyView(d.partyOfSession(id)).Name
}

func (d *Daemon) addressedText(stored store.Ask, to who.Address, text string) string {
	if to == d.replyAddress(stored) {
		return text
	}
	profileID := d.profileOfSession(stored.SessionID)
	values := prompts.Values{
		"asker":  d.askerName(profileID, stored.SessionID),
		"why":    d.whyStranded(stored, ""),
		"answer": text,
	}
	if seedID, seed := stored.To.TenderOf(); seed {
		values["seed_id"] = seedID
		if seed, _, err := d.readSeed(seedID); err == nil {
			values["seed_title"] = strconv.Quote(seed.Title)
		}
	}
	return prompts.RenderText("ask", "to-chief", values)
}

func (d *Daemon) askRepliesForgetHandler(_ context.Context, _ *jobs.Job) (any, error) {
	ids, err := d.store.ForgetRepliesBefore(d.clock.Wall().Add(-askReplyShownFor), FactAskClosed)
	if err != nil {
		return nil, fmt.Errorf("forgetting ask replies: %w", err)
	}
	d.cleanupClosedAsks(ids)
	d.announceCommitted()
	return map[string]any{"forgotten": len(ids)}, nil
}

type openAsksError struct {
	seedID string
	then   string
	asks   []store.Ask
}

func (e *openAsksError) Refusal() protocol.Refusal { return protocol.RefusalWrongState }

func (e *openAsksError) Error() string { return protocol.CLIText(e.Mentioned()) }

func (e *openAsksError) Mentioned() string {
	asks, reads := make([]string, len(e.asks)), make([]string, len(e.asks))
	for i, ask := range e.asks {
		asks[i] = fmt.Sprintf("%s (%q)", ask.ID, ask.Subject)
		reads[i] = fmt.Sprintf("`{attn ask show %s}`", ask.ID)
	}
	refusal := fmt.Sprintf("%s has %d open ask(s) to the user: %s. Read what each asks with %s before you choose. If the answer still matters, end your turn, and %s after you act on the answer, which comes to whoever tends the seed. If the answer no longer matters, withdraw the ask with `{attn ask close <id>}`, then %s",
		e.seedID, len(asks), strings.Join(asks, ", "), strings.Join(reads, ", "), e.then, e.then)
	if e.then == string(garden.VerbHarvest) {
		refusal += fmt.Sprintf(". If you do not tend the seed, `{attn seed tend %s}` first", e.seedID)
	}
	return refusal
}

func (d *Daemon) refuseReleaseWithOpenAsks(seedID, then string) error {
	asks, err := d.store.OpenAsksTo(who.ToTenderOf(seedID))
	if err != nil {
		return fmt.Errorf("reading the open asks about %s: %w", seedID, err)
	}
	asks = slices.DeleteFunc(asks, func(a store.Ask) bool { return !awaitsAnswer(a) })
	if len(asks) > 0 {
		return &openAsksError{seedID: seedID, then: then, asks: asks}
	}
	return nil
}

func (d *Daemon) openUnansweredAsksHeldBy(sessionID protocol.SessionID) ([]store.Ask, error) {
	if d == nil || d.store == nil || sessionID == "" {
		return nil, nil
	}
	asks, err := d.store.OpenAsks()
	if err != nil {
		return nil, err
	}
	held := d.askAddressHeldBy(sessionID)
	var open []store.Ask
	for _, a := range asks {
		if awaitsAnswer(a) && held(a.To) {
			open = append(open, a)
		}
	}
	return open, nil
}

func (d *Daemon) hasUnansweredAsks(sessionID protocol.SessionID) bool {
	asks, err := d.openUnansweredAsksHeldBy(sessionID)
	if err != nil {
		d.logf("asks: reading open asks of %s: %v", sessionID, err)
		return true
	}
	return len(asks) > 0
}

func awaitsAnswer(a store.Ask) bool {
	parts, err := ask.Read(a.Markdown, time.Time{})
	return err != nil || ask.AwaitsAnswer(parts)
}

func holdsItsSession(a store.Ask) bool {
	_, diesWithSession := a.To.Session()
	return a.Reply == nil && (diesWithSession || awaitsAnswer(a))
}

func undismissedNote(asks []store.Ask) string {
	var ids []string
	for _, a := range asks {
		if !awaitsAnswer(a) {
			ids = append(ids, a.ID)
		}
	}
	if len(ids) == 0 {
		return ""
	}
	return fmt.Sprintf(". The user has yet to dismiss %s, which needs no answer and goes away with this session", strings.Join(ids, ", "))
}

type heldAsksError struct {
	waitSeedID string
	asks       []store.Ask
}

func (e *heldAsksError) Refusal() protocol.Refusal { return protocol.RefusalWrongState }

func (e *heldAsksError) Error() string { return protocol.CLIText(e.Mentioned()) }

func (e *heldAsksError) Mentioned() string {
	asks := make([]string, len(e.asks))
	for i, ask := range e.asks {
		if seedID, ok := ask.To.TenderOf(); ok {
			asks[i] = fmt.Sprintf("%s (%q, about %s)", ask.ID, ask.Subject, seedID)
		} else {
			asks[i] = fmt.Sprintf("%s (%q)", ask.ID, ask.Subject)
		}
	}
	return fmt.Sprintf("this session has %d open ask(s) to the user: %s. A session that waits on the user stays open, so the user can find it: end your turn, and attn types the answer into this conversation. If the user told you to close and the ask is about %s, run `{attn seed wait %s -m \"…\" --in <duration> --stay}`, then `{attn agent close --self -m \"…\"}`",
		len(asks), strings.Join(asks, ", "), e.waitSeedID, e.waitSeedID) + undismissedNote(e.asks)
}

func (d *Daemon) refuseClosingWaitWithHeldAsks(sessionID protocol.SessionID, waitSeedID string) error {
	stored, err := d.store.Asks()
	if err != nil {
		return fmt.Errorf("reading the open asks of %s: %w", sessionID, err)
	}
	held := d.askAddressHeldBy(sessionID)
	var open []store.Ask
	for _, a := range stored {
		if holdsItsSession(a) && held(a.To) {
			open = append(open, a)
		}
	}
	if len(open) > 0 {
		return &heldAsksError{waitSeedID: waitSeedID, asks: open}
	}
	return nil
}

func (d *Daemon) closeSeedAsks(seed garden.Seed, by who.Actor) []protocol.SeedClosedAsk {
	to := who.ToTenderOf(seed.ID)
	asks, err := d.store.AsksTo(to)
	if err != nil {
		d.logf("asks: reading the asks to %s: %v", to, err)
		return nil
	}
	if seed.Status == garden.StatusHarvested {
		asks = slices.DeleteFunc(asks, func(a store.Ask) bool { return !awaitsAnswer(a) })
	}
	asks = slices.DeleteFunc(asks, func(a store.Ask) bool {
		_, bots := d.botOfSession(a.SessionID)
		return bots && a.Reply != nil
	})
	ids := make([]string, len(asks))
	for i, a := range asks {
		ids[i] = a.ID
	}
	if err := d.store.CloseAsks(ids, FactAskClosed); err != nil {
		d.logf("asks: closing the asks to %s: %v", to, err)
		return nil
	}
	d.announceClosedAsks(ids)
	var closed []protocol.SeedClosedAsk
	for _, a := range asks {
		if a.Reply == nil {
			closed = append(closed, protocol.SeedClosedAsk{ID: a.ID, Subject: a.Subject})
			d.tellAskerOfClosedSeed(a, seed, by)
		}
	}
	return closed
}

func (d *Daemon) tellAskerOfClosedSeed(withdrawn store.Ask, seed garden.Seed, by who.Actor) {
	if d.partyOfSession(withdrawn.SessionID).Actor() == by {
		return
	}
	to, reachable := d.workMailOf(withdrawn.SessionID)
	if !reachable {
		return
	}
	text := fmt.Sprintf("%s %s %s, which withdrew your ask %s (%q) from the user, so no answer will come.",
		d.actorView(by).Name, seed.Status, seed.ID, withdrawn.ID, withdrawn.Subject)
	item := inbox.Item{ID: uuid.NewString(), To: to, Kind: inbox.Notice, Source: askWithdrawnSource, Key: withdrawn.ID, Text: text}
	if _, err := d.store.PutInbox(item, d.clock.Wall()); err != nil {
		d.logf("asks: telling %s that %s was withdrawn: %v", withdrawn.SessionID, withdrawn.ID, err)
		return
	}
	d.kickInbox(to)
}

func (d *Daemon) askStranded(a store.Ask, closing protocol.SessionID) bool {
	return d.whyStranded(a, closing) != ""
}

func (d *Daemon) whyStranded(a store.Ask, closing protocol.SessionID) string {
	to := d.replyAddress(a)
	if _, member := to.Member(); member {
		return ""
	}
	if id, session := to.Session(); session {
		if id == closing || d.store.Get(id) == nil {
			return "the session that asked has closed"
		}
		return ""
	}
	seedID, _ := a.To.TenderOf()
	holder, memberID, err := d.inboxRecipient(a.To)
	switch {
	case err != nil:
		return fmt.Sprintf("attn cannot tell who tends %s: %v", seedID, err)
	case memberID != "", holder != nil && holder.ID != closing:
		return ""
	}
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return fmt.Sprintf("attn cannot read %s: %v", seedID, err)
	}
	wait, err := d.seedWait(seed)
	switch {
	case err != nil:
		return fmt.Sprintf("attn cannot read the wait of %s: %v", seedID, err)
	case wait == nil && seed.Tender.IsZero():
		return fmt.Sprintf("nobody tends %s", seedID)
	case wait == nil:
		return fmt.Sprintf("the session tending %s has closed, and the seed has no open wait", seedID)
	}
	if !d.tenderResumeOn(seed.ProfileID) {
		return fmt.Sprintf("%s waits, but garden.tender_resume=off resumes no closed tender", seedID)
	}
	if blocked := d.tenderResumeBlockedBy(seed.ID, wait); blocked != "" {
		return fmt.Sprintf("%s waits, but attn cannot resume its tender: %s", seedID, blocked)
	}
	return ""
}

type strandedAsksError struct{ asks []store.Ask }

func (e *strandedAsksError) Refusal() protocol.Refusal { return protocol.RefusalWrongState }

func (e *strandedAsksError) Error() string { return protocol.CLIText(e.Mentioned()) }

func (e *strandedAsksError) Mentioned() string {
	asks := make([]string, len(e.asks))
	for i, ask := range e.asks {
		if seedID, ok := ask.To.TenderOf(); ok {
			asks[i] = fmt.Sprintf("%s (%q, about %s)", ask.ID, ask.Subject, seedID)
		} else {
			asks[i] = fmt.Sprintf("%s (%q)", ask.ID, ask.Subject)
		}
	}
	return fmt.Sprintf("closing this session leaves %d open ask(s) to the user with no agent to take the answer: %s. A session that waits on the user stays open, so the user can find it: end your turn, and attn types the answer into this conversation. Withdraw an ask that no longer matters with `{attn ask close <id>}`",
		len(asks), strings.Join(asks, ", ")) + undismissedNote(e.asks)
}

func (d *Daemon) refuseStrandingSelfClose(sessionID protocol.SessionID) error {
	stored, err := d.store.Asks()
	if err != nil {
		return fmt.Errorf("reading the open asks of %s: %w", sessionID, err)
	}
	held := d.askAddressHeldBy(sessionID)
	var stranded []store.Ask
	for _, a := range stored {
		if holdsItsSession(a) && held(a.To) && d.askStranded(a, sessionID) {
			stranded = append(stranded, a)
		}
	}
	if len(stranded) > 0 {
		return &strandedAsksError{asks: stranded}
	}
	return nil
}

var askStrandingFacts = bus.Filter{
	FactSessionRegistered,
	FactSessionReregistered,
	FactSessionClosed,
	FactSessionUnregistered,
	FactDocumentChanged,
	FactSeedWaitViewChanged,
	FactSettingChanged,
}

func (d *Daemon) mayStrandShownAsks(ev bus.Event) bool {
	var shown bool
	var err error
	switch ev.Name {
	case FactDocumentChanged:
		seedID, seed := strings.CutPrefix(ev.Subject, docstore.Target(garden.Namespace, garden.CollectionSeeds)+"/")
		if !seed {
			return false
		}
		shown, err = d.store.HasAsksTo(who.ToTenderOf(seedID))
	case FactSeedWaitViewChanged:
		shown, err = d.store.HasAsksTo(who.ToTenderOf(ev.Subject))
	case FactSettingChanged:
		if ev.Subject != setting.GardenTenderResume.Key {
			return false
		}
		shown, err = d.store.HasAsks()
	default:
		shown, err = d.store.HasAsks()
	}
	if err != nil {
		d.logf("asks: reading whether %s changes a shown ask: %v", ev.Name, err)
	}
	return shown
}

func (d *Daemon) cleanupClosedAsks(ids []string) {
	if len(ids) == 0 {
		return
	}
	d.forgetAskImages(ids)
	d.removeDiscardedAskFiles(ids)
}

func (d *Daemon) announceClosedAsks(ids []string) {
	if len(ids) == 0 {
		return
	}
	d.cleanupClosedAsks(ids)
	d.announceCommitted()
}

func (d *Daemon) removeDiscardedAskFiles(ids []string) {
	pausepoint.At(pausepoint.AskFilesDiscarding)
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	discarded, err := d.store.DiscardedAttachmentsOf(protocol.AttachmentOwnerKindAsk, ids)
	if err != nil {
		d.logf("asks: reading the discarded files of %v: %v", ids, err)
		return
	}
	for _, a := range discarded {
		if err := d.removeAttachmentFiles(a); err != nil {
			d.logf("asks: removing the discarded file %s: %v", a.Attachment.ID, err)
		}
	}
}

func (d *Daemon) forgetAskImages(ids []string) {
	for _, id := range ids {
		if err := removeAskImages(id); err != nil {
			d.logf("asks: removing the images of %s: %v", id, err)
		}
	}
}

type shownAsk struct {
	stored    store.Ask
	wire      protocol.Ask
	profileID string
}

func (d *Daemon) asks() []shownAsk {
	stored, err := d.store.Asks()
	if err != nil {
		d.logf("asks: reading asks: %v", err)
		return nil
	}
	asks := make([]shownAsk, 0, len(stored))
	for _, a := range stored {
		shown, err := d.readAsk(a)
		if err != nil {
			d.logf("asks: ask %s cannot be shown: %v", a.ID, err)
			continue
		}
		asks = append(asks, shown)
	}
	return asks
}

func (d *Daemon) readAsk(a store.Ask) (shownAsk, error) {
	openedAt, err := time.Parse(time.RFC3339Nano, a.CreatedAt)
	if err != nil {
		return shownAsk{}, fmt.Errorf("ask %s opened at %q: %w", a.ID, a.CreatedAt, err)
	}
	parts, err := ask.Read(a.Markdown, openedAt)
	if err != nil {
		return shownAsk{}, err
	}
	return d.describeAsk(a, parts)
}

func (d *Daemon) describeAsk(a store.Ask, parts []protocol.AskPart) (shownAsk, error) {
	shown := shownAsk{stored: a, wire: protocol.Ask{
		ID:         a.ID,
		SessionID:  a.SessionID,
		Subject:    a.Subject,
		Parts:      parts,
		BaseDir:    a.BaseDir,
		Host:       d.store.WireHost(a.Host),
		Cwd:        optionalText(a.Cwd),
		References: d.wireReferences(a.References),
		CreatedAt:  a.CreatedAt,
		Re:         a.Re,
		Reply:      a.Reply,
	}}
	for _, amendment := range a.Amendments {
		shown.wire.Parts = append(shown.wire.Parts, protocol.AskPart{Markdown: protocol.Ptr(amendment.Markdown), AmendedAt: protocol.Ptr(amendment.AmendedAt)})
		shown.wire.References = append(shown.wire.References, d.wireReferences(amendment.References)...)
	}
	shown.wire.Commands = d.wireAskCommands(shown.wire)
	if d.askStranded(a, "") {
		shown.wire.Stranded = protocol.Ptr(true)
	}
	seedID, toSeed := a.To.TenderOf()
	memberKey, toMember := a.To.Member()
	switch {
	case toSeed:
		seed, _, err := d.readSeed(seedID)
		if err != nil {
			return shownAsk{}, err
		}
		shown.wire.SeedID, shown.wire.SeedTitle = protocol.Ptr(seed.ID), protocol.Ptr(seed.Title)
		if seed.StepSlug != "" {
			shown.wire.SeedSlug = protocol.Ptr(seed.StepSlug)
		}
		shown.profileID = seed.ProfileID
	case toMember:
		shown.wire.CrewMember = protocol.Ptr(memberKey.String())
		shown.profileID = d.crewProfileID(memberKey.String())
	default:
		if session := d.store.Get(a.SessionID); session != nil {
			shown.profileID = session.ProfileID
		}
	}
	if a.Reply != nil {
		files, err := d.store.OwnedAttachments(shown.profileID, protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAsk, ID: a.ID})
		if err != nil {
			return shownAsk{}, err
		}
		if len(files) > 0 {
			reply := *a.Reply
			reply.Attachments = files
			shown.wire.Reply = &reply
		}
	}
	return shown, nil
}

func (d *Daemon) projectAsks() {
	if d.store == nil || d.wsHub == nil {
		return
	}
	d.projectSnapshot(snapshotAsks, func() {
		asks := d.asks()
		d.wsHub.PublishPerProfile(func(profileID string) (any, bool) {
			return d.asksSnapshot(profileID, asks), true
		})
	})
}

func (d *Daemon) asksSnapshot(profileID string, asks []shownAsk) *protocol.AsksUpdatedMessage {
	message := &protocol.AsksUpdatedMessage{Event: protocol.EventAsksUpdated, ProfileID: profileID, Asks: []protocol.Ask{}}
	for _, a := range asks {
		if !askShownIn(profileID, a.profileID) {
			continue
		}
		message.Asks = append(message.Asks, a.wire)
	}
	return message
}

func askShownIn(profileID, askProfileID string) bool {
	return profileID != "" && askProfileID == profileID
}
