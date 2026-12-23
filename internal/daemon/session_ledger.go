package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const sessionListReopenConcurrency = 4

func ledgerQuery(msg *protocol.SessionListMessage, wantFacets bool) (store.SessionLedgerQuery, error) {
	scope := store.SessionLedgerLive
	switch {
	case protocol.Deref(msg.All):
		scope = store.SessionLedgerAll
	case protocol.Deref(msg.Closed):
		scope = store.SessionLedgerClosed
	}

	before := strings.TrimSpace(protocol.Deref(msg.Before))
	query := store.SessionLedgerQuery{
		Scope:      scope,
		Limit:      protocol.Deref(msg.Limit),
		Before:     before,
		ProfileID:  strings.TrimSpace(protocol.Deref(msg.ProfileID)),
		Repository: strings.TrimSpace(protocol.Deref(msg.Repository)),
		Facets:     wantFacets && before == "",
	}

	since, err := ledgerInstantArg("since", protocol.Deref(msg.Since))
	if err != nil {
		return store.SessionLedgerQuery{}, err
	}
	until, err := ledgerInstantArg("until", protocol.Deref(msg.Until))
	if err != nil {
		return store.SessionLedgerQuery{}, err
	}
	if !since.IsZero() && !until.IsZero() && !until.After(since) {
		return store.SessionLedgerQuery{}, fmt.Errorf("since %s is not before until %s; the window is half-open and would hold nothing",
			since.Format(time.RFC3339), until.Format(time.RFC3339))
	}
	query.Since, query.Until = since, until
	return query, nil
}

func ledgerInstantArg(name, raw string) (time.Time, error) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return time.Time{}, nil
	}
	at, err := time.Parse(time.RFC3339, raw)
	if err != nil {
		return time.Time{}, fmt.Errorf("%s %q is not an RFC3339 instant like 2026-09-05T00:00:00Z", name, raw)
	}
	return at, nil
}

func (d *Daemon) resolveLedgerProfile(requested string) (string, error) {
	if profileID := strings.TrimSpace(requested); profileID != "" {
		return profileID, nil
	}
	profile, err := d.store.MostRecentlyUsedProfile()
	if err != nil {
		d.logf("session ledger profile lookup failed: %v", err)
		return "", errors.New("session ledger unavailable")
	}
	return profile.ID, nil
}

func (d *Daemon) sessionLedgerPage(msg *protocol.SessionListMessage, wantFacets bool) (*protocol.SessionListResult, error) {
	req := *msg
	profileID, err := d.resolveLedgerProfile(protocol.Deref(req.ProfileID))
	if err != nil {
		return nil, err
	}
	req.ProfileID = protocol.Ptr(profileID)
	query, err := ledgerQuery(&req, wantFacets)
	if err != nil {
		return nil, err
	}

	page, err := d.profileStore(profileID).SessionLedger(query)
	if err != nil {
		var unknownCursor *store.ErrUnknownLedgerCursor
		var tooLarge *store.ErrLedgerLimitTooLarge
		if errors.As(err, &unknownCursor) || errors.As(err, &tooLarge) {
			return nil, err
		}
		d.logf("session ledger read failed: %v", err)
		return nil, errors.New("session ledger unavailable")
	}

	d.decorateLedgerEntriesWithUsage(page.Entries)
	d.decorateLedgerEntriesHidden(page.Entries)
	for i := range page.Entries {
		d.decorateLedgerEntryWithTitle(&page.Entries[i])
	}
	result := &protocol.SessionListResult{Entries: page.Entries, Omitted: page.Omitted, Facets: page.Facets}
	if result.Entries == nil {
		result.Entries = []protocol.SessionLedgerEntry{}
	}
	if page.NextBefore != "" {
		result.NextBefore = protocol.Ptr(page.NextBefore)
	}
	if protocol.Deref(msg.Reopen) {
		result.Reopen = d.reopenVerdictsForPage(result.Entries)
	}
	return result, nil
}

func (d *Daemon) handleSessionList(call socketCall, msg *protocol.SessionListMessage) {
	conn, callerProfile := call.conn, call.profile
	req := *msg
	if strings.TrimSpace(protocol.Deref(req.ProfileID)) == "" && callerProfile != "" {
		req.ProfileID = protocol.Ptr(callerProfile)
	}
	result, err := d.sessionLedgerPage(&req, false)
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, SessionListResult: result})
}

func (d *Daemon) reopenVerdictsForPage(entries []protocol.SessionLedgerEntry) []protocol.SessionReopenEntry {
	verdicts := make([]*protocol.SessionReopenEntry, len(entries))
	pending := make(chan int, len(entries))
	for i, entry := range entries {
		if protocol.Deref(entry.ClosedAt) != "" {
			pending <- i
		}
	}
	close(pending)
	workers := make([]func(), min(sessionListReopenConcurrency, len(pending)))
	for i := range workers {
		workers[i] = func() {
			for index := range pending {
				entry := entries[index]
				verdict, err := d.resolveReopen(context.Background(), entry)
				if err != nil {
					d.logf("session list: resolve reopen eligibility for session %s: %v", entry.ID, err)
					continue
				}
				verdicts[index] = &protocol.SessionReopenEntry{SessionID: entry.ID, Reopen: *verdict.toProtocol()}
			}
		}
	}
	runJoined(workers...)
	resolved := make([]protocol.SessionReopenEntry, 0, len(verdicts))
	for _, verdict := range verdicts {
		if verdict != nil {
			resolved = append(resolved, *verdict)
		}
	}
	return resolved
}

func (d *Daemon) handleSessionShow(call socketCall, msg *protocol.SessionShowMessage) {
	conn, callerProfile := call.conn, call.profile
	match, err := d.resolveSession(string(msg.SessionID), callerProfile)
	if err != nil {
		d.sendError(conn, sessionRefusal(string(msg.SessionID), err, errSessionNotFound).Error())
		return
	}
	var entry *protocol.SessionLedgerEntry
	if callerProfile != "" {
		entry = d.profileStore(callerProfile).SessionLedgerEntry(match.ID())
	} else {
		entry = d.store.SessionLedgerEntry(match.ID())
	}
	if entry == nil {
		d.sendError(conn, command.CodeSessionNotFound)
		return
	}
	result := &protocol.SessionShowResult{Entry: *entry}
	d.decorateLedgerEntryWithUsage(&result.Entry)
	d.decorateLedgerEntryHidden(&result.Entry)
	d.decorateLedgerEntryWithTitle(&result.Entry)
	verdict, err := d.resolveReopen(context.Background(), *entry)
	if err != nil {
		d.logf("session show: resolve reopen eligibility for session %s: %v", entry.ID, err)
	} else {
		result.Reopen = verdict.toProtocol()
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, SessionShowResult: result})
}

func (d *Daemon) registerSessionLedgerCommands(commands *commandRegistry) {
	onSocketCall(commands, protocol.CmdSessionList, servedInRecovery, d.handleSessionList)
	onSocketCall(commands, protocol.CmdSessionShow, servedInRecovery, d.handleSessionShow)
	onSocket(commands, protocol.CmdSessionReopen, servedInRecovery, d.handleSessionReopen)
	onApp(commands, protocol.CmdRetryLaunch, besideClient, refusedInRecovery, d.handleRetryLaunchWS)
	onApp(commands, protocol.CmdSessionList, besideClient, servedInRecovery, d.sendSessionListWSResult)
	onApp(commands, protocol.CmdSessionShow, besideClient, servedInRecovery, d.sendSessionShowWSResult)
	onApp(commands, protocol.CmdResolveSessions, besideClient, servedInRecovery, d.sendResolveSessionsWSResult)
	onApp(commands, protocol.CmdSessionReopen, besideClient, servedInRecovery, d.sendSessionReopenWSResult)
	onApp(commands, protocol.CmdTerminalReadText, besideClient, servedInRecovery, d.sendTerminalReadTextWSResult).quiet()
}

func (d *Daemon) sendSessionListWSResult(client *wsClient, msg *protocol.SessionListMessage) {
	req := *msg
	if strings.TrimSpace(protocol.Deref(req.ProfileID)) == "" {
		if selected := client.selectedProfile(); selected != "" {
			req.ProfileID = protocol.Ptr(selected)
		}
	}
	result, err := d.sessionLedgerPage(&req, true)
	reply := protocol.SessionListResultMessage{
		Event:     protocol.EventSessionListResult,
		RequestID: protocol.Deref(msg.RequestID),
		Success:   err == nil,
		Result:    result,
	}
	if err != nil {
		reply.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, reply)
}

func (d *Daemon) sendSessionReopenWSResult(client *wsClient, msg *protocol.SessionReopenMessage) {
	action := protocol.SessionReopenAction("")
	if msg.Action != nil {
		action = *msg.Action
	}
	reply := protocol.SessionReopenResultMessage{
		Event:     protocol.EventSessionReopenResult,
		RequestID: protocol.Deref(msg.RequestID),
	}
	outcome, err := d.reopenSession(msg.SessionID, action, nil)
	var refused *reopenRefusedError
	if errors.As(err, &refused) {
		reply.Reopen = refused.verdict.toProtocol()
	}
	if err != nil {
		reply.Error = protocol.Ptr(err.Error())
	} else {
		reply.Success = true
		reply.Result = sessionReopenResult(outcome)
	}
	d.sendToClient(client, reply)
}

func (d *Daemon) sendSessionShowWSResult(client *wsClient, msg *protocol.SessionShowMessage) {
	reply := protocol.SessionShowResultMessage{
		Event:     protocol.EventSessionShowResult,
		RequestID: protocol.Deref(msg.RequestID),
	}
	if entry := d.clientStore(client).SessionLedgerEntry(protocol.TrimID(msg.SessionID)); entry != nil {
		d.decorateLedgerEntryWithUsage(entry)
		d.decorateLedgerEntryHidden(entry)
		d.decorateLedgerEntryWithTitle(entry)
		reply.Success = true
		reply.Entry = entry
	} else {
		reply.Error = protocol.Ptr(fmt.Sprintf("this daemon never ran session %s", protocol.TrimID(msg.SessionID)))
	}
	d.sendToClient(client, reply)
}

func (d *Daemon) sendResolveSessionsWSResult(client *wsClient, msg *protocol.ResolveSessionsMessage) {
	reply := protocol.ResolveSessionsResultMessage{
		Event:     protocol.EventResolveSessionsResult,
		RequestID: protocol.Deref(msg.RequestID),
		Success:   true,
		Found:     []protocol.ResolvedSession{},
	}
	for _, ref := range msg.Refs {
		match, err := d.resolveSession(ref, client.selectedProfile())
		switch {
		case errors.Is(err, errSessionNotFound), errors.Is(err, errAmbiguousSession):
		case err != nil:
			reply.Success, reply.Error = false, protocol.Ptr(err.Error())
		case match.Closed != nil:
			d.decorateLedgerEntryWithUsage(match.Closed)
			d.decorateLedgerEntryWithTitle(match.Closed)
			reply.Found = append(reply.Found, protocol.ResolvedSession{Ref: ref, Closed: *match.Closed})
		}
	}
	d.sendToClient(client, reply)
}

func projectSessionClosed(d *Daemon, event bus.Event) {
	entry, ok := decodeFact[protocol.SessionLedgerEntry](d, event)
	if !ok {
		return
	}
	d.wsHub.PublishToProfile(entry.ProfileID, &protocol.WebSocketEvent{
		Event:              protocol.EventSessionClosed,
		SessionLedgerEntry: &entry,
	})
}
