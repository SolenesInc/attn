package daemon

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
)

const homeGatewayClosedSeedShownFor = 24 * time.Hour

func (d *Daemon) homeGatewaySendGarden(conn *homeGatewayConn) error {
	read, err := d.readGarden(conn.phone.ProfileID)
	if err != nil && !docstore.IsUndeclaredCollection(err) {
		return err
	}
	ids := []string{}
	seeds := map[string]homegateway.HomeGatewaySeed{}
	shownSince := d.gardenTime().Add(-homeGatewayClosedSeedShownFor)
	for _, seed := range read.seeds {
		if garden.Closed(seed.Status) && !read.changedSince(seed, shownSince) {
			continue
		}
		ids = append(ids, seed.ID)
		seeds[seed.ID] = read.homeGatewaySeed(seed, conn.api)
	}
	return d.homeGatewaySendGardenWindow(conn, ids, seeds)
}

func (d *Daemon) homeGatewaySendSeedChanges(conn *homeGatewayConn) error {
	conn.changedSeedsMu.Lock()
	changed := conn.changedSeeds
	conn.changedSeeds = nil
	conn.changedSeedsMu.Unlock()
	for _, id := range slices.Sorted(maps.Keys(changed)) {
		seed, _, err := d.readSeed(id)
		if err != nil {
			if refusal := protocol.RefusalOf(err); refusal == nil || *refusal != protocol.RefusalNotFound {
				d.logf("Home Gateway: phone %s misses a change to seed %s: %v", conn.phone.PhoneID, id, err)
			}
			continue
		}
		if seed.ProfileID != conn.phone.ProfileID {
			continue
		}
		if err := homeGatewaySend(conn, homegateway.HomeGatewaySeedChanged{Event: "seed_changed", SeedID: id}); err != nil {
			return err
		}
	}
	return nil
}

func (g gardenRead) changedSince(seed garden.Seed, since time.Time) bool {
	changedAt, err := time.Parse(time.RFC3339Nano, seed.StateChangedAt)
	if err != nil {
		changedAt = g.docs[seed.ID].UpdatedAt
	}
	return changedAt.After(since)
}

func (d *Daemon) homeGatewaySendGardenWindow(conn *homeGatewayConn, ids []string, seeds map[string]homegateway.HomeGatewaySeed) error {
	prints := map[string][]byte{}
	var changed []homegateway.HomeGatewaySeed
	for _, id := range ids {
		print, err := json.Marshal(seeds[id])
		if err != nil {
			return err
		}
		prints[id] = print
		if !bytes.Equal(conn.sentSeeds[id], print) {
			changed = append(changed, seeds[id])
		}
	}
	if conn.sentSeedIDs != nil && len(changed) == 0 && slices.Equal(conn.sentSeedIDs, ids) {
		return nil
	}
	if err := homeGatewaySendPacked(conn, changed); err != nil {
		return err
	}
	if err := homeGatewaySend(conn, homegateway.HomeGatewayGarden{Event: "garden", Ids: ids}); err != nil {
		return err
	}
	conn.sentSeeds, conn.sentSeedIDs = prints, ids
	return nil
}

func homeGatewaySendPacked(conn *homeGatewayConn, seeds []homegateway.HomeGatewaySeed) error {
	for len(seeds) > 0 {
		count := len(seeds)
		for {
			frame, err := homeGatewayMarshal(homegateway.HomeGatewayGardenSeeds{Event: "garden_seeds", Seeds: seeds[:count]})
			if err != nil {
				return err
			}
			if len(frame) <= cloudlink.MaxMessageBytes || count == 1 {
				if err := conn.sendRaw(frame); err != nil {
					return err
				}
				break
			}
			count /= 2
		}
		seeds = seeds[count:]
	}
	return nil
}

var homeGatewaySeedStatuses = map[string]homegateway.HomeGatewaySeedStatus{
	garden.StatusPlanted:   homegateway.HomeGatewaySeedStatusPlanted,
	garden.StatusGrowing:   homegateway.HomeGatewaySeedStatusGrowing,
	garden.StatusParked:    homegateway.HomeGatewaySeedStatusParked,
	garden.StatusHarvested: homegateway.HomeGatewaySeedStatusHarvested,
	garden.StatusWithered:  homegateway.HomeGatewaySeedStatusWithered,
}

func (g gardenRead) homeGatewaySeed(seed garden.Seed, api int) homegateway.HomeGatewaySeed {
	wire := g.seedWithoutBody(seed, g.docs[seed.ID])
	status, ok := homeGatewaySeedStatuses[wire.Status]
	if !ok {
		status = homegateway.HomeGatewaySeedStatusUnknown
	}
	changedAt, _ := time.Parse(time.RFC3339Nano, wire.StateChangedAt)
	out := homegateway.HomeGatewaySeed{
		ID:             wire.ID,
		Slug:           wire.StepSlug,
		Title:          wire.Title,
		Status:         status,
		Claimed:        wire.Claimed,
		Ready:          wire.Ready,
		WaitsFor:       garden.Blockers(g.seeds, seed.ID),
		StateChangedAt: changedAt.UTC(),
		Reason:         wire.Reason,
	}
	if wire.Tender != nil {
		out.Tender = protocol.Ptr(wire.Tender.Name)
	}
	if plot, ok := garden.ParentOf(seed); ok {
		out.PlotID = protocol.Ptr(plot)
	}
	if api >= homeGatewayWaitAPI {
		out.Wait = homeGatewayWait(wire.Wait)
	}
	if p := wire.PlotProgress; p != nil {
		out.Progress = &homegateway.HomeGatewayPlotProgress{Total: p.Total, Done: p.Done, Withered: p.Withered, Growing: p.Growing, Parked: p.Parked, Ready: p.Ready, Blocked: p.Blocked}
		if p.Checks != nil {
			out.Checks = &homegateway.HomeGatewayCheckTally{Confirmed: p.Checks.Confirmed, Total: p.Checks.Total}
		}
		return out
	}
	tally := homegateway.HomeGatewayCheckTally{}
	for _, check := range wire.Checks {
		if check.Removed {
			continue
		}
		tally.Total++
		if check.State == string(homegateway.HomeGatewayCheckStateConfirmed) {
			tally.Confirmed++
		}
	}
	if tally.Total > 0 {
		out.Checks = &tally
	}
	return out
}

func homeGatewayWait(view *protocol.SeedWaitView) *homegateway.HomeGatewaySeedWait {
	if view == nil {
		return nil
	}
	out := &homegateway.HomeGatewaySeedWait{
		Note:          view.Note,
		Deadline:      gatewayTime(view.Deadline),
		Conditions:    make([]homegateway.HomeGatewayWaitCondition, len(view.Conditions)),
		Wakes:         homegateway.HomeGatewayWaitWakes(view.Wakes),
		ResumeBlocked: view.ResumeBlocked,
	}
	for i, c := range view.Conditions {
		out.Conditions[i] = homegateway.HomeGatewayWaitCondition{Kind: homegateway.HomeGatewayWaitConditionKind(c.Kind), Target: c.Target}
	}
	if view.Tender != nil {
		out.TenderSession = protocol.Ptr(view.Tender.Label)
	}
	if view.Check != nil {
		out.Check = &homegateway.HomeGatewayWakeCheck{State: homegateway.HomeGatewayWakeCheckState(view.Check.State), Reason: view.Check.Reason}
	}
	if end := view.Ended; end != nil {
		out.Ended = &homegateway.HomeGatewayWaitEnd{At: gatewayTime(end.At), Cause: homegateway.HomeGatewayWaitEndCause(end.Cause), Detail: end.Detail}
		if end.Woke != nil {
			out.Ended.Woke = protocol.Ptr(end.Woke.Name)
		}
	}
	return out
}

func gatewayTime(text string) time.Time {
	at, _ := time.Parse(time.RFC3339Nano, text)
	return at.UTC()
}

func (d *Daemon) homeGatewayProfileSeed(conn *homeGatewayConn, id string) (garden.Seed, error) {
	seed, _, err := d.readSeed(id)
	if err == nil && seed.ProfileID != conn.phone.ProfileID {
		return garden.Seed{}, protocol.Refuse(protocol.RefusalNotFound, "no seed %s is planted here; `{attn seed ls}` lists the garden", id)
	}
	return seed, err
}

func (d *Daemon) homeGatewaySeedGet(conn *homeGatewayConn, command homegateway.HomeGatewaySeedGet) error {
	detail, err := d.homeGatewaySeedDetail(conn, command)
	if err != nil {
		return homeGatewaySend(conn, homegateway.HomeGatewaySeedError{Event: "seed_error", RequestID: command.RequestID, Message: err.Error()})
	}
	frame, err := homeGatewayDetailFrame(detail)
	if err != nil {
		return homeGatewaySend(conn, homegateway.HomeGatewaySeedError{Event: "seed_error", RequestID: command.RequestID, Message: err.Error()})
	}
	return conn.sendRaw(frame)
}

func (d *Daemon) homeGatewaySeedLookup(conn *homeGatewayConn, command homegateway.HomeGatewaySeedLookup) error {
	result := homegateway.HomeGatewaySeedLookupResult{Event: "seed_lookup_result", RequestID: command.RequestID, Seeds: []homegateway.HomeGatewaySeed{}}
	read, found, err := d.lookUpSeeds(conn.phone.ProfileID, command.Ids, command.Slugs)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	for _, seed := range found {
		result.Seeds = append(result.Seeds, read.homeGatewaySeed(seed, conn.api))
	}
	return homeGatewaySend(conn, result)
}

func (d *Daemon) homeGatewaySeedDetail(conn *homeGatewayConn, command homegateway.HomeGatewaySeedGet) (homegateway.HomeGatewaySeedDetail, error) {
	seed, err := d.homeGatewayProfileSeed(conn, command.SeedID)
	if err != nil {
		return homegateway.HomeGatewaySeedDetail{}, err
	}
	read, err := d.readGarden(seed.ProfileID)
	if err != nil {
		return homegateway.HomeGatewaySeedDetail{}, err
	}
	notes, total, err := d.readNotes(seed.ID, "", docstore.MaxLimit)
	if err != nil {
		return homegateway.HomeGatewaySeedDetail{}, err
	}
	detail := homegateway.HomeGatewaySeedDetail{
		Event:     "seed_detail",
		RequestID: command.RequestID,
		Seed:      read.homeGatewaySeed(seed, conn.api),
		Checks:    []homegateway.HomeGatewaySeedCheck{},
		Children:  []homegateway.HomeGatewaySeed{},
		Log:       make([]homegateway.HomeGatewaySeedLogEntry, 0, len(notes)),
		LogTotal:  total,
	}
	if conn.api < homeGatewayAttnDocAPI {
		body, err := d.readSeedBody(seed.ID)
		if err != nil {
			return homegateway.HomeGatewaySeedDetail{}, err
		}
		detail.Body = body
	} else {
		sb, err := d.readSeedBodyDoc(seed.ID)
		if err != nil {
			return homegateway.HomeGatewaySeedDetail{}, err
		}
		if sb.HasDoc() || d.on(setting.AttnDocsEnabled) {
			raw, err := seedHomeGatewayDocBytes(sb)
			if err != nil {
				return homegateway.HomeGatewaySeedDetail{}, err
			}
			docJSON := string(raw)
			detail.BodyDocJson = &docJSON
			detail.BodyDocSha256 = protocol.Ptr(garden.BodySHA256(docJSON))
		} else {
			detail.Body = sb.Body
		}
	}
	for _, check := range read.checks(seed.ID) {
		if check.Removed {
			continue
		}
		state := homegateway.HomeGatewayCheckState(check.State)
		if !slices.Contains([]homegateway.HomeGatewayCheckState{homegateway.HomeGatewayCheckStateOpen, homegateway.HomeGatewayCheckStateReported, homegateway.HomeGatewayCheckStateConfirmed, homegateway.HomeGatewayCheckStateRejected}, state) {
			state = homegateway.HomeGatewayCheckStateUnknown
		}
		detail.Checks = append(detail.Checks, homegateway.HomeGatewaySeedCheck{ID: check.ID, Text: check.Text, State: state, From: check.From})
	}
	for _, child := range plotChildren(read, seed.ID) {
		detail.Children = append(detail.Children, read.homeGatewaySeed(child, conn.api))
	}
	for _, note := range notes {
		createdAt, _ := time.Parse(time.RFC3339Nano, note.CreatedAt)
		detail.Log = append(detail.Log, homegateway.HomeGatewaySeedLogEntry{ID: note.ID, Kind: note.Kind, Body: note.Body, Author: note.Author.Name, CreatedAt: createdAt.UTC()})
	}
	return detail, nil
}

func seedHomeGatewayDocBytes(sb garden.SeedBody) ([]byte, error) {
	if sb.HasDoc() {
		return sb.DocJSON, nil
	}
	return attndoc.MarshalCanonical(sb.ResolveDoc())
}

func (d *Daemon) homeGatewaySeedBodyGet(conn *homeGatewayConn, command homegateway.HomeGatewaySeedBodyGet) error {
	seed, err := d.homeGatewayProfileSeed(conn, strings.TrimSpace(command.SeedID))
	if err != nil {
		return homeGatewaySend(conn, homegateway.HomeGatewaySeedError{Event: "seed_error", RequestID: command.RequestID, Message: err.Error()})
	}
	format := homegateway.HomeGatewaySeedBodyFormatMarkdown
	if command.Format != nil && *command.Format != "" {
		format = *command.Format
	}
	var body string
	switch format {
	case homegateway.HomeGatewaySeedBodyFormatMarkdown:
		body, err = d.readSeedBody(seed.ID)
	case homegateway.HomeGatewaySeedBodyFormatAttndoc:
		var sb garden.SeedBody
		sb, err = d.readSeedBodyDoc(seed.ID)
		if err == nil {
			var raw []byte
			raw, err = seedHomeGatewayDocBytes(sb)
			if err == nil {
				body = string(raw)
			}
		}
	default:
		return homeGatewaySend(conn, homegateway.HomeGatewaySeedError{
			Event:     "seed_error",
			RequestID: command.RequestID,
			Message:   fmt.Sprintf("unsupported seed body format %q", format),
		})
	}
	if err != nil {
		return homeGatewaySend(conn, homegateway.HomeGatewaySeedError{Event: "seed_error", RequestID: command.RequestID, Message: err.Error()})
	}
	digest := garden.BodySHA256(body)
	if command.BodySha256 != nil && *command.BodySha256 != digest {
		return homeGatewaySend(conn, homegateway.HomeGatewaySeedBodyMismatch{
			Event:      "seed_body_mismatch",
			RequestID:  command.RequestID,
			SeedID:     seed.ID,
			BodySha256: digest,
			Size:       len(body),
		})
	}
	if command.Offset < 0 || command.Offset > len(body) {
		return homeGatewaySend(conn, homegateway.HomeGatewaySeedError{
			Event:     "seed_error",
			RequestID: command.RequestID,
			Message:   fmt.Sprintf("offset %d is outside seed %s's body, which holds %d bytes", command.Offset, seed.ID, len(body)),
		})
	}
	end := min(len(body), command.Offset+homeGatewayImageChunkBytes)
	return homeGatewaySend(conn, homegateway.HomeGatewaySeedBodyChunk{
		Event:      "seed_body_chunk",
		RequestID:  command.RequestID,
		SeedID:     seed.ID,
		Offset:     command.Offset,
		Size:       len(body),
		BodySha256: digest,
		DataBase64: base64.StdEncoding.EncodeToString([]byte(body[command.Offset:end])),
	})
}

func homeGatewayDetailFrame(detail homegateway.HomeGatewaySeedDetail) ([]byte, error) {
	log := detail.Log
	for {
		frame, err := newestLogThatFits(detail, log)
		if err != nil || frame != nil {
			return frame, err
		}
		switch {
		case detail.BodyDocJson != nil && *detail.BodyDocJson != "":
			raw := *detail.BodyDocJson
			detail.BodyDocTooLargeBytes = protocol.Ptr(len(raw))
			if detail.BodyDocSha256 == nil || *detail.BodyDocSha256 == "" {
				detail.BodyDocSha256 = protocol.Ptr(garden.BodySHA256(raw))
			}
			detail.MaxFrameBytes = protocol.Ptr(cloudlink.MaxMessageBytes)
			detail.BodyDocJson = nil
		case detail.Body != "":
			detail.BodyTooLargeBytes = protocol.Ptr(len(detail.Body))
			detail.BodySha256 = protocol.Ptr(garden.BodySHA256(detail.Body))
			detail.MaxFrameBytes = protocol.Ptr(cloudlink.MaxMessageBytes)
			detail.Body = ""
		default:
			return nil, fmt.Errorf("seed %s does not fit one gateway message of %d bytes even without its body and log; read it on the computer", detail.Seed.ID, cloudlink.MaxMessageBytes)
		}
	}
}

func newestLogThatFits(detail homegateway.HomeGatewaySeedDetail, log []homegateway.HomeGatewaySeedLogEntry) ([]byte, error) {
	encode := func(n int) ([]byte, error) {
		detail.Log = log[:n]
		return homeGatewayMarshal(detail)
	}
	var best []byte
	low, high := 0, len(log)
	for low <= high {
		n := (low + high) / 2
		frame, err := encode(n)
		if err != nil {
			return nil, err
		}
		if len(frame) <= cloudlink.MaxMessageBytes {
			best, low = frame, n+1
		} else {
			high = n - 1
		}
	}
	return best, nil
}

func findAttnDocBlock(blocks []attndoc.Block, id string) (attndoc.Block, bool) {
	for _, blk := range blocks {
		if blk.ID == id {
			return blk, true
		}
		if len(blk.Kids) > 0 {
			if found, ok := findAttnDocBlock(blk.Kids, id); ok {
				return found, true
			}
		}
	}
	return attndoc.Block{}, false
}

func (d *Daemon) homeGatewaySeedBlockToggle(conn *homeGatewayConn, command homegateway.HomeGatewaySeedBlockToggle) error {
	result := homegateway.HomeGatewaySeedResult{Event: "seed_result", RequestID: command.RequestID, SeedID: command.SeedID}
	nextSHA, err := d.homeGatewayToggleSeedBlock(conn, command)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.BodyDocSha256 = protocol.Ptr(nextSHA)
	}
	return homeGatewaySend(conn, result)
}

func (d *Daemon) homeGatewayToggleSeedBlock(conn *homeGatewayConn, command homegateway.HomeGatewaySeedBlockToggle) (string, error) {
	seed, err := d.homeGatewayProfileSeed(conn, strings.TrimSpace(command.SeedID))
	if err != nil {
		return "", err
	}
	blockID := strings.TrimSpace(command.BlockID)
	if blockID == "" {
		return "", protocol.Refuse(protocol.RefusalInvalidInput, "block_id is required to toggle a checklist item")
	}
	expectedSHA := strings.TrimSpace(command.BodyDocSha256)
	if expectedSHA == "" {
		return "", protocol.Refuse(protocol.RefusalInvalidInput, "body_doc_sha256 is required to toggle a checklist item")
	}
	currentSB, err := d.readSeedBodyDoc(seed.ID)
	if err != nil {
		return "", err
	}
	currentRaw, err := seedHomeGatewayDocBytes(currentSB)
	if err != nil {
		return "", err
	}
	if garden.BodySHA256(string(currentRaw)) != expectedSHA {
		return "", protocol.Refuse(protocol.RefusalConflict, "%s's body changed; refresh before toggling %s", seed.ID, blockID)
	}
	currentDoc, err := attndoc.ParseStrict(currentRaw)
	if err != nil {
		return "", err
	}
	target, found := findAttnDocBlock(currentDoc.Blocks, blockID)
	if !found {
		return "", protocol.Refuse(protocol.RefusalNotFound, "block %s does not exist in %s", blockID, seed.ID)
	}
	if target.T != attndoc.BlockTodo {
		return "", protocol.Refuse(protocol.RefusalInvalidInput, "block %s in %s is %s, not a checklist item", blockID, seed.ID, target.T)
	}
	ops := []attndoc.Op{{
		Op:      attndoc.OpSetAttr,
		BlockID: blockID,
		Key:     "checked",
		Value:   json.RawMessage(strconv.FormatBool(command.Checked)),
	}}
	nextDoc, appliedOps, err := attndoc.ApplyOps(currentDoc, ops)
	if err != nil {
		return "", err
	}
	nextRaw, err := attndoc.MarshalCanonical(nextDoc)
	if err != nil {
		return "", err
	}
	preBackingHash := seedBackingHash(currentSB)
	if err := d.commitSeedInlineDocEdit(seed.ID, nextDoc, nextRaw, preBackingHash, conn.caller); err != nil {
		return "", err
	}
	d.syncOpenSeedBlockDoc(seed.ProfileID, seed.ID, preBackingHash, appliedOps, nextDoc, livedoc.Author{Kind: livedoc.AuthorUser}, "")
	return garden.BodySHA256(string(nextRaw)), nil
}

func (d *Daemon) homeGatewaySeedNote(conn *homeGatewayConn, command homegateway.HomeGatewaySeedNoteCommand) error {
	result := homegateway.HomeGatewaySeedResult{Event: "seed_result", RequestID: command.RequestID, SeedID: command.SeedID}
	if _, err := d.homeGatewayProfileSeed(conn, command.SeedID); err != nil {
		result.Error = protocol.Ptr(err.Error())
		return homeGatewaySend(conn, result)
	}
	if _, err := d.appendSeedNote(command.SeedID, command.Body, conn.caller, "", nil, false, ""); err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return homeGatewaySend(conn, result)
}

var homeGatewaySeedVerbs = map[homegateway.HomeGatewaySeedVerb]garden.Verb{
	homegateway.HomeGatewaySeedVerbPark:    garden.VerbPark,
	homegateway.HomeGatewaySeedVerbHarvest: garden.VerbHarvest,
	homegateway.HomeGatewaySeedVerbWither:  garden.VerbWither,
	homegateway.HomeGatewaySeedVerbReplant: garden.VerbReplant,
}

func (d *Daemon) homeGatewaySeedMove(conn *homeGatewayConn, command homegateway.HomeGatewaySeedMove) error {
	result := homegateway.HomeGatewaySeedResult{Event: "seed_result", RequestID: command.RequestID, SeedID: command.SeedID}
	if err := d.homeGatewayMoveSeed(conn, command); err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return homeGatewaySend(conn, result)
}

func (d *Daemon) homeGatewayMoveSeed(conn *homeGatewayConn, command homegateway.HomeGatewaySeedMove) error {
	verb, ok := homeGatewaySeedVerbs[command.Verb]
	if !ok {
		return protocol.Refuse(protocol.RefusalInvalidInput, "%q is not a move the phone makes; it parks, harvests, withers or replants", command.Verb)
	}
	if _, err := d.homeGatewayProfileSeed(conn, command.SeedID); err != nil {
		return err
	}
	ask := garden.Ask{Actor: conn.caller, Force: true}
	comment := ""
	switch verb {
	case garden.VerbHarvest, garden.VerbWither:
		ask.Reason = command.Text
	case garden.VerbPark:
		comment = command.Text
	case garden.VerbReplant:
		if command.Text != "" {
			if _, err := d.appendSeedNote(command.SeedID, command.Text, conn.caller, "", nil, false, ""); err != nil {
				return err
			}
		}
	}
	_, _, _, err := d.applySeedTransitionDetailed(command.SeedID, verb, ask, comment)
	return err
}

func (d *Daemon) homeGatewaySeedWaitEnd(conn *homeGatewayConn, command homegateway.HomeGatewaySeedWaitEndCommand) error {
	result := homegateway.HomeGatewaySeedResult{Event: "seed_result", RequestID: command.RequestID, SeedID: command.SeedID}
	if err := d.homeGatewayEndSeedWait(conn, command); err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return homeGatewaySend(conn, result)
}

func (d *Daemon) homeGatewayEndSeedWait(conn *homeGatewayConn, command homegateway.HomeGatewaySeedWaitEndCommand) error {
	if _, err := d.homeGatewayProfileSeed(conn, command.SeedID); err != nil {
		return err
	}
	switch command.Action {
	case homegateway.HomeGatewaySeedWaitActionWakeNow:
		return d.wakeSeedWaitNow(command.SeedID)
	case homegateway.HomeGatewaySeedWaitActionCancel:
		_, err := d.writeSeedWait(command.SeedID, nil, conn.caller, nil)
		return err
	default:
		return protocol.Refuse(protocol.RefusalInvalidInput, "%q is not a way the phone ends a wait; it wakes now or cancels", command.Action)
	}
}
