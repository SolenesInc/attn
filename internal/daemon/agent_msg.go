package daemon

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/sessionref"
	"github.com/victorarias/attn/internal/who"
)

const (
	agentMessageDedupeWindow = 10 * time.Second
	agentMessageRateWindow   = 30 * time.Second
	agentMessageRateLimit    = 8
	agentMessageQueueCap     = 50
)

func agentMessageGuardVerdict(counts inbox.PeerGuardCounts) string {
	switch {
	case counts.DuplicateFromSender:
		return fmt.Sprintf(
			"you already sent that exact text to this session within the last %s; say something new, or wait for a reply",
			agentMessageDedupeWindow)
	case counts.FromSenderInWindow >= agentMessageRateLimit:
		return fmt.Sprintf(
			"rate limit: %d messages per %s to one session, and you have sent %d; slow down",
			agentMessageRateLimit, agentMessageRateWindow, counts.FromSenderInWindow)
	case counts.UnreadForRecipient >= agentMessageQueueCap:
		return fmt.Sprintf(
			"that session has %d unread messages and the queue cap is %d; it has to read some before more arrive",
			counts.UnreadForRecipient, agentMessageQueueCap)
	}
	return ""
}

func (d *Daemon) runAgentMsg(ctx context.Context, c command.Caller, a command.AgentMsgArgs) (any, error) {
	var (
		sender      *protocol.Session
		senderID    protocol.SessionID
		profileID   string
		senderActor who.Actor
	)
	if c.Principal == command.PrincipalClient {
		if c.Profile == "" {
			return nil, command.Refuse("not_allowed", "external client caller has no bound profile")
		}
		if a.AsUser {
			return nil, command.Refuse("as_user_forbidden", "external clients cannot send messages as the user")
		}
		profileID = c.Profile
		senderActor = who.Client(c.ClientID)
	} else {
		if c.Session == "" {
			return nil, command.Refuse(command.CodeNoSender, "no sender: this shell is not an attn session, so pass --source-session <id> (`{attn agent list}` names the sessions)")
		}
		scope := c.Profile
		if scope == "" {
			scope, _ = d.store.SessionProfileID(c.Session)
		}
		sender = d.profileStore(scope).GetSession(c.Session)
		if sender == nil {
			return nil, senderRefusal(string(c.Session), "sender")
		}
		senderID = sender.ID
		profileID = sender.ProfileID
		senderActor = d.partyOfSession(sender.ID).Actor()
	}
	msg := agentMsgTarget(a.Target)
	switch {
	case a.Steer && a.Interrupt:
		return nil, command.Refuse(command.CodeSteerAndInterrupt, "--steer goes into the running turn and --interrupt stops it; pass one")
	case a.Steer && a.AsUser:
		return nil, command.Refuse(command.CodeAsUserWithSteer, "a steer reaches the recipient as a note from attn, never as the user's words")
	}

	content := strings.TrimSpace(a.Text)
	result := &protocol.AgentMsgResult{Status: protocol.AgentMsgStatusRefused}
	switch {
	case content == "":
		result.Detail = "the message is empty; there is nothing to deliver"
	case len(content) > protocol.AgentMessageMaxChars:
		result.Detail = fmt.Sprintf(
			"message is %d bytes and the limit is %d; send the gist and point at the rest",
			len(content), protocol.AgentMessageMaxChars)
	}
	if result.Detail != "" {
		return result, nil
	}

	targetRef := protocol.SessionID(msg.TargetSessionID)
	var address who.Address
	if seedID := strings.TrimSpace(protocol.Deref(msg.TargetSeedID)); seedID != "" {
		if err := d.requireSeedInProfile(seedID, profileID, false); err != nil {
			return nil, command.Refuse("cross_profile", "%s", hidingOtherProfiles(senderActor, err).Error())
		}
		seed, _, err := d.readSeed(seedID)
		if err != nil {
			return nil, command.Refuse("seed_not_found", "%s", err.Error())
		}
		address = who.ToTenderOf(seed.ID)
	} else {
		notFound := func() error {
			return command.Refuse("session_or_crew_member_not_found", "no session or crew member matches %q; `{attn agent list}` names sessions and `{attn crew list}` names members", protocol.TrimID(targetRef))
		}
		member, found, memberErr := d.crewMemberIn(profileID, string(targetRef))
		if found {
			address = who.Member(member.Key).Address()
		} else {
			target, err := d.resolveLiveTargetSession(string(targetRef), profileID)
			if err != nil {
				if memberErr != nil {
					return nil, memberErr
				}
				if errors.Is(err, errSessionNotFound) {
					return nil, notFound()
				}
				return nil, command.Refuse(command.CodeAmbiguousSession, "%s", ambiguousSessionMessage(string(targetRef), err, "%q matches more than one session; give more of the full id (`{attn agent list --json}` carries full ids)"))
			}
			if target.ProfileID != profileID {
				return nil, notFound()
			}
			address = d.inboxAddressOf(target.ID)
		}
	}
	if key, _ := address.Member(); !key.IsZero() {
		if retired, ok := d.retiredCrewMember(key.String()); ok {
			result.Detail = retired.Name + " is retired"
			return result, nil
		}
	}
	target := d.inboxHolder(address)
	if target != nil {
		result.TargetSessionID = target.ID
		if senderID != "" && senderID == target.ID {
			result.Detail = "that is this session; a message to yourself is not a conversation"
			return result, nil
		}
		if a.AsUser && !sessionReadsInboxDoorbells(target) {
			return nil, command.Refuse(command.CodeAsUserToShellPane, "%s is a shell pane: no agent there takes the user's words, and `{attn agent inbox}` never shows them", sessionDisplayName(target))
		}
	}
	now := d.clock.Wall()
	counts, err := d.store.PeerMessageGuardCounts(senderActor, address, content, now.Add(-agentMessageDedupeWindow), now.Add(-agentMessageRateWindow))
	if err != nil {
		d.logf("agent msg guard counts: %v", err)
		return nil, err
	}
	if verdict := agentMessageGuardVerdict(counts); verdict != "" {
		result.Detail = verdict
		return result, nil
	}
	message := inbox.Message{ID: uuid.NewString(), Sender: senderActor, Body: content, CreatedAt: now.UTC().Format(time.RFC3339Nano), AsUser: a.AsUser}
	switch {
	case a.Steer:
		message.Turn = protocol.PeerTurnSteer
	case a.Interrupt:
		message.Turn = protocol.PeerTurnInterrupt
	}
	beforeSave := d.clock.Now()
	err = d.store.PutPeerMessage(message, address)
	pausepoint.Done(pausepoint.PeerMessageSaved, err)
	if err != nil {
		return nil, err
	}
	receipt := d.deliverSavedInbox(address, message.ID, beforeSave)
	result.MessageID = receipt.ItemID
	result.Status = protocol.AgentMsgStatusQueued
	if receipt.Rang {
		result.Status = protocol.AgentMsgStatusNotified
	}
	result.Detail = receipt.Detail
	holder := d.inboxHolder(address)
	if holder != nil {
		result.TargetSessionID = holder.ID
	}
	if key, member := address.Member(); receipt.Rang && member {
		result.Detail = "notified " + d.crewMemberName(key.String())
	}
	if receipt.Rang && holder != nil {
		result.Detail += d.overtimeNote(holder.ID)
	}
	if a.AsUser {
		result.AsUser = protocol.Ptr(true)
	}
	if message.Turn != "" && holder != nil {
		if status, detail, settled := d.peerTurnResult(message, receipt, holder); settled {
			result.Status, result.Detail = status, detail
		}
	}
	return result, nil
}

func (d *Daemon) peerTurnResult(message inbox.Message, receipt inbox.Receipt, holder *protocol.Session) (protocol.AgentMsgStatus, string, bool) {
	asUser := inbox.UsersVoice(inbox.PeerMessage, &message)
	record, err := d.store.PeerMessageRecord(message.ID)
	switch {
	case err != nil:
		return "", "", false
	case record.DeliveredAs != "":
		status, detail := tookMidTurn(record.DeliveredAs, sessionDisplayName(holder), asUser)
		return status, detail, true
	case record.Held && record.Message.Turn != "":
		status, detail := tookMidTurn(record.Message.Turn, sessionDisplayName(holder), asUser)
		return status, detail, true
	case record.Message.Turn != "":
		return "", "", false
	case record.TurnLapse != "":
		return protocol.AgentMsgStatusQueued, record.TurnLapse, true
	case !receipt.Rang:
		return protocol.AgentMsgStatusQueued, fmt.Sprintf("queued (the recipient could not take the %s mid-turn%s", message.Turn, turnLapsedSuffix), true
	}
	return "", "", false
}

func tookMidTurn(turn protocol.PeerTurn, recipient string, asUser bool) (protocol.AgentMsgStatus, string) {
	if turn == protocol.PeerTurnSteer {
		return protocol.AgentMsgStatusSteered, recipient + " gets your message at its next step; its turn goes on"
	}
	if asUser {
		return protocol.AgentMsgStatusInterrupted, recipient + "'s turn stopped; your text starts its next turn as the user's words"
	}
	return protocol.AgentMsgStatusInterrupted, recipient + "'s turn stopped; your message starts its next turn"
}

type agentMsgTargets struct {
	TargetSessionID string
	TargetSeedID    *string
}

func agentMsgTarget(target string) agentMsgTargets {
	target = strings.TrimSpace(target)
	if garden.ValidateID(target) == nil {
		return agentMsgTargets{TargetSeedID: protocol.Ptr(target)}
	}
	return agentMsgTargets{TargetSessionID: target}
}

func senderRefusal(sender, role string) *command.Refusal {
	return command.Refuse(role+"_session_not_found", "the %s %q is not a session on this daemon", role, sender)
}

func agentMessageQueuedDetail(err error) string {
	if errors.Is(err, errInboxNoPromptReader) {
		return "queued (target is a shell pane, so attn will not type at it; the message waits for `attn agent inbox` there)"
	}
	if errors.Is(err, errInboxDoorbellOutstanding) {
		return "queued (target already has an inbox doorbell; this message is in the same unread batch)"
	}
	if errors.Is(err, errInboxDoorbellInFlight) {
		return "queued (target's inbox doorbell is already being placed)"
	}
	if errors.Is(err, sessionmonitor.ErrBlockedByApproval) {
		return "queued (target is waiting on an approval — lands when the approval clears)"
	}
	if errors.Is(err, sessionmonitor.ErrUserTyping) {
		return "queued (the user typed in the target moments ago; lands once they have stopped typing for a while)"
	}
	if errors.Is(err, sessionmonitor.ErrSessionStopped) {
		if after, held := sessionmonitor.RetryDelay(err); held {
			return fmt.Sprintf("queued (the user stopped the target; lands after the user's next prompt there, or in %s at most)", after.Round(time.Second))
		}
		return "queued (the user stopped the target; lands after the user's next prompt there)"
	}
	if errors.Is(err, sessionmonitor.ErrSessionClosing) {
		return "queued (target is compacting before it closes; lands once it has closed, and wakes it again if its seed waits)"
	}
	return queuedNotTakingInput
}

const turnLapsedSuffix = "; the message waits for the turn to end)"

func (d *Daemon) overtimeNote(recipient protocol.SessionID) string {
	view, ok := d.sessionRuntimeView(recipient)
	if !ok || !view.Overtime.V.Began() || sessionmonitor.PromptReady(view.State.V.State, view.State.V.Reason) {
		return ""
	}
	return "; it takes the message at its next step, because its run is in overtime"
}

const queuedNotTakingInput = "queued (target is not taking input right now — lands when it is running again; don't wait for a reply)"

func sessionDisplayName(session *protocol.Session) string {
	return displayName(session.ID, session.Label, protocol.Deref(session.Title))
}

func displayName(id protocol.SessionID, label, title string) string {
	if label := strings.TrimSpace(label); label != "" {
		return label
	}
	if title != "" {
		return title
	}
	return shortSessionID(id)
}

func shortSessionID(id protocol.SessionID) string {
	return sessionref.Short(id)
}
