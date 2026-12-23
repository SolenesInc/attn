package daemon

import (
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) crewDocumentMember(asker crewAsker, name string) (crew.Member, error) {
	member, err := d.crewAskedMember(asker, name)
	if err != nil {
		return crew.Member{}, err
	}
	if err := d.requireCrewFiles(member); err != nil {
		return crew.Member{}, err
	}
	return member, nil
}

func (d *Daemon) crewCharterRead(member crew.Member) (protocol.CrewCharterDocument, error) {
	content, hash, err := fsdoc.NewStore(member.HomeDir(d.dataRoot)).Read(crew.CharterFileName)
	if err != nil {
		return protocol.CrewCharterDocument{}, fmt.Errorf("reading %s's charter: %w", member.Name, err)
	}
	return protocol.CrewCharterDocument{Content: string(content), Token: hash}, nil
}

func (d *Daemon) crewCharterGet(asker crewAsker, name string) (*protocol.CrewCharterGetResult, error) {
	member, err := d.crewDocumentMember(asker, name)
	if err != nil {
		return nil, err
	}
	charter, err := d.crewCharterRead(member)
	if err != nil {
		return nil, err
	}
	return &protocol.CrewCharterGetResult{Member: member.ID, Charter: charter}, nil
}

func (d *Daemon) crewCharterSet(asker crewAsker, name, content, expectedToken string) (*protocol.CrewCharterSetResult, error) {
	d.home.crewCharterMu.Lock()
	defer d.home.crewCharterMu.Unlock()

	member, err := d.crewDocumentMember(asker, name)
	if err != nil {
		return nil, err
	}
	expectedToken = strings.TrimSpace(expectedToken)
	if expectedToken == "" {
		return nil, fmt.Errorf("saving %s's charter requires the content token that was read", member.Name)
	}
	hash, conflict, err := fsdoc.NewStore(member.HomeDir(d.dataRoot)).Write(crew.CharterFileName, []byte(content), expectedToken)
	if err != nil {
		return nil, fmt.Errorf("saving %s's charter: %w", member.Name, err)
	}
	if conflict != nil {
		current, err := d.crewCharterRead(member)
		if err != nil {
			return nil, err
		}
		return &protocol.CrewCharterSetResult{Member: member.ID, Conflict: true, Charter: current}, nil
	}
	return &protocol.CrewCharterSetResult{
		Member:  member.ID,
		Charter: protocol.CrewCharterDocument{Content: content, Token: hash},
	}, nil
}

func crewHandoffTime(filename string) (time.Time, error) {
	stampLength := len(time.Unix(0, 0).UTC().Format(crew.HandoffStampLayout))
	if len(filename) <= stampLength || filename[stampLength] != '-' || !strings.HasSuffix(filename, ".md") {
		return time.Time{}, fmt.Errorf("handoff filename %q does not carry a %s UTC date", filename, crew.HandoffStampLayout)
	}
	when, err := time.Parse(crew.HandoffStampLayout, filename[:stampLength])
	if err != nil {
		return time.Time{}, fmt.Errorf("handoff filename %q has an invalid date: %w", filename, err)
	}
	return when, nil
}

func (d *Daemon) crewHandoffsGet(asker crewAsker, name string) (*protocol.CrewHandoffsGetResult, error) {
	member, err := d.crewDocumentMember(asker, name)
	if err != nil {
		return nil, err
	}
	dir, err := d.validateCrewHandoffsDir(member)
	if err != nil {
		return nil, err
	}
	entries, err := os.ReadDir(dir)
	if os.IsNotExist(err) {
		return &protocol.CrewHandoffsGetResult{Member: member.ID, Handoffs: []protocol.CrewHandoffSummary{}}, nil
	}
	if err != nil {
		return nil, fmt.Errorf("reading %s's handoff history: %w", member.Name, err)
	}

	handoffs := make([]protocol.CrewHandoffSummary, 0, len(entries))
	for _, entry := range entries {
		if entry.IsDir() || strings.HasSuffix(entry.Name(), ".md.json") || strings.HasSuffix(entry.Name(), ".pending") {
			continue
		}
		occurredAt, err := crewHandoffTime(entry.Name())
		if err != nil {
			d.logf("crew: %s's handoffs dir holds %q, which is not a filed letter; skipping it", member.Name, entry.Name())
			continue
		}
		if err := d.validateCrewLetterPath(member, filepath.Join(dir, entry.Name())); err != nil {
			d.logf("crew: skipping %s's handoff %q: %v", member.Name, entry.Name(), err)
			continue
		}
		handoffs = append(handoffs, protocol.CrewHandoffSummary{Filename: entry.Name(), OccurredAt: occurredAt})
	}
	sort.Slice(handoffs, func(i, j int) bool { return handoffs[i].Filename > handoffs[j].Filename })
	return &protocol.CrewHandoffsGetResult{Member: member.ID, Handoffs: handoffs}, nil
}

func (d *Daemon) crewHandoffGet(asker crewAsker, name, filename string) (*protocol.CrewHandoffGetResult, error) {
	member, err := d.crewDocumentMember(asker, name)
	if err != nil {
		return nil, err
	}
	dir, err := d.validateCrewHandoffsDir(member)
	if err != nil {
		return nil, err
	}
	filename = strings.TrimSpace(filename)
	if filename == "" || filename != filepath.Base(filename) {
		return nil, fmt.Errorf("handoff %q is not a filename in %s's handoff history", filename, member.Name)
	}
	occurredAt, err := crewHandoffTime(filename)
	if err != nil {
		return nil, fmt.Errorf("reading %s's handoff %s: %w", member.Name, filename, err)
	}
	if err := d.validateCrewLetterPath(member, filepath.Join(dir, filename)); err != nil {
		return nil, err
	}
	content, token, err := fsdoc.NewStore(dir).ReadWithLimit(filename, crew.MaxHandoffFileBytes)
	if err != nil {
		return nil, fmt.Errorf("reading %s's handoff %s: %w", member.Name, filename, err)
	}
	return &protocol.CrewHandoffGetResult{Member: member.ID, Handoff: protocol.CrewHandoffDocument{
		Filename: filename, OccurredAt: occurredAt, Content: string(content), Token: token,
	}}, nil
}

func (d *Daemon) handleCrewCharterGet(call socketCall, msg *protocol.CrewCharterGetMessage) {
	conn, callerProfile := call.conn, call.profile
	result, err := d.crewCharterGet(askerInProfile(msg.SourceSessionID, msg.ProfileID, callerProfile), msg.Member)
	if err != nil {
		d.sendCrewError(conn, "read charter", err)
		return
	}
	d.sendGardenResponse(conn, protocol.Response{Ok: true, CrewCharterGetResult: result})
}

func (d *Daemon) handleCrewCharterSet(call socketCall, msg *protocol.CrewCharterSetMessage) {
	conn, callerProfile := call.conn, call.profile
	result, err := d.crewCharterSet(askerInProfile(msg.SourceSessionID, msg.ProfileID, callerProfile), msg.Member, msg.Content, msg.ExpectedToken)
	if err != nil {
		d.sendCrewError(conn, "save charter", err)
		return
	}
	d.sendGardenResponse(conn, protocol.Response{Ok: true, CrewCharterSetResult: result})
}

func (d *Daemon) handleCrewHandoffsGet(call socketCall, msg *protocol.CrewHandoffsGetMessage) {
	conn, callerProfile := call.conn, call.profile
	result, err := d.crewHandoffsGet(askerInProfile(msg.SourceSessionID, msg.ProfileID, callerProfile), msg.Member)
	if err != nil {
		d.sendCrewError(conn, "read handoffs", err)
		return
	}
	d.sendGardenResponse(conn, protocol.Response{Ok: true, CrewHandoffsGetResult: result})
}

func (d *Daemon) handleCrewHandoffGet(call socketCall, msg *protocol.CrewHandoffGetMessage) {
	conn, callerProfile := call.conn, call.profile
	result, err := d.crewHandoffGet(askerInProfile(msg.SourceSessionID, msg.ProfileID, callerProfile), msg.Member, msg.Filename)
	if err != nil {
		d.sendCrewError(conn, "read handoff", err)
		return
	}
	d.sendGardenResponse(conn, protocol.Response{Ok: true, CrewHandoffGetResult: result})
}

func crewDocumentRequestID(value *string) (string, error) {
	requestID := strings.TrimSpace(protocol.Deref(value))
	if requestID == "" {
		return "", fmt.Errorf("missing request id")
	}
	return requestID, nil
}

func (d *Daemon) handleCrewCharterGetWS(client *wsClient, msg *protocol.CrewCharterGetMessage) {
	requestID, err := crewDocumentRequestID(msg.RequestID)
	var result *protocol.CrewCharterGetResult
	if err == nil {
		result, err = d.crewCharterGet(askerOf(msg.SourceSessionID, msg.ProfileID), msg.Member)
	}
	response := protocol.CrewCharterGetResultMessage{
		Event: protocol.EventCrewCharterGetResult, RequestID: requestID, Success: err == nil,
	}
	if err != nil {
		response.Error = protocol.Ptr(err.Error())
	} else {
		response.Member, response.Charter = protocol.Ptr(result.Member), &result.Charter
	}
	d.sendToClient(client, response)
}

func (d *Daemon) handleCrewCharterSetWS(client *wsClient, msg *protocol.CrewCharterSetMessage) {
	requestID, err := crewDocumentRequestID(msg.RequestID)
	var result *protocol.CrewCharterSetResult
	if err == nil {
		result, err = d.crewCharterSet(askerOf(msg.SourceSessionID, msg.ProfileID), msg.Member, msg.Content, msg.ExpectedToken)
	}
	response := protocol.CrewCharterSetResultMessage{
		Event: protocol.EventCrewCharterSetResult, RequestID: requestID, Success: err == nil,
	}
	if err != nil {
		response.Error = protocol.Ptr(err.Error())
	} else {
		response.Member, response.Conflict, response.Charter = protocol.Ptr(result.Member), result.Conflict, &result.Charter
	}
	d.sendToClient(client, response)
}

func (d *Daemon) handleCrewHandoffsGetWS(client *wsClient, msg *protocol.CrewHandoffsGetMessage) {
	requestID, err := crewDocumentRequestID(msg.RequestID)
	var result *protocol.CrewHandoffsGetResult
	if err == nil {
		result, err = d.crewHandoffsGet(askerOf(msg.SourceSessionID, msg.ProfileID), msg.Member)
	}
	response := protocol.CrewHandoffsGetResultMessage{
		Event: protocol.EventCrewHandoffsGetResult, RequestID: requestID, Success: err == nil,
	}
	if err != nil {
		response.Error = protocol.Ptr(err.Error())
	} else {
		response.Member, response.Handoffs = protocol.Ptr(result.Member), result.Handoffs
	}
	d.sendToClient(client, response)
}

func (d *Daemon) handleCrewHandoffGetWS(client *wsClient, msg *protocol.CrewHandoffGetMessage) {
	requestID, err := crewDocumentRequestID(msg.RequestID)
	var result *protocol.CrewHandoffGetResult
	if err == nil {
		result, err = d.crewHandoffGet(askerOf(msg.SourceSessionID, msg.ProfileID), msg.Member, msg.Filename)
	}
	response := protocol.CrewHandoffGetResultMessage{
		Event: protocol.EventCrewHandoffGetResult, RequestID: requestID, Success: err == nil,
	}
	if err != nil {
		response.Error = protocol.Ptr(err.Error())
	} else {
		response.Member, response.Handoff = protocol.Ptr(result.Member), &result.Handoff
	}
	d.sendToClient(client, response)
}
