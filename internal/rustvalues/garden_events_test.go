package rustvalues

import (
	"fmt"
	"math/rand/v2"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/garden/events"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

type fixedParties map[events.Role][]string

func (p fixedParties) ResolveSeedRole(_ string, role events.Role) ([]string, error) {
	return p[role], nil
}

func (p fixedParties) SessionReads(session protocol.SessionID, address string) bool {
	return string(session)+"-inbox" == address
}

var seedParties = fixedParties{
	events.CurrentTender:    {"one", " two "},
	events.CoveringWatchers: {"", "three", "one-inbox", "one"},
	events.CoveringTenders:  {"member:trellis", "two"},
}

type eventAsked struct{ Name, Seed, Payload string }

func anEvent(r *rand.Rand) eventAsked {
	names := []string{"planted", "tended", "parked", "harvested", "withered", "replanted", "body.edited", "note.added", "file.changed", "edge.linked", "edge.unlinked", "harvest_when.configured", "harvest_when.cleared", "unblocked", "work.ready", "unknown"}
	fields := map[string][]string{
		"attention_requested": {"true", "false", "true", "\"true\"", "null"}, "caused_by_session_id": {`"one"`, `" two "`, `""`, "1"}, "caused_by": {`"user"`, `"member:trellis"`}, "directly_notified_session_id": {`"three"`, `""`},
		"directly_notified": {`"member:trellis"`, `"two"`}, "note_id": {`"n-aaaaaa"`, `""`, "null"}, "edge_kind": {`"blocks"`, `"part-of"`}, "target_seed_id": {`"s-aaaaab"`}, "pull_request_id": {`"p"`}, "blocker_seed_id": {`"s-aaaaab"`}, "automation_run_id": {`"r"`}, "stray": {"1"},
	}
	perEvent := map[string][]string{
		"note.added": {"note_id", "attention_requested"}, "edge.linked": {"edge_kind", "target_seed_id"}, "edge.unlinked": {"edge_kind", "target_seed_id"}, "harvest_when.configured": {"pull_request_id"}, "harvest_when.cleared": {"pull_request_id"},
		"unblocked": {"blocker_seed_id"}, "work.ready": {"automation_run_id"}, "tended": {"attention_requested", "directly_notified", "directly_notified_session_id"}, "parked": {"attention_requested", "directly_notified"}, "harvested": {"attention_requested"}, "withered": {"attention_requested", "directly_notified_session_id"}, "replanted": {"attention_requested"},
	}
	name := names[r.IntN(len(names))]
	wanted := append([]string{"caused_by_session_id", "caused_by"}, perEvent[name]...)
	var written []string
	for _, field := range wanted {
		if r.IntN(12) == 0 || strings.HasPrefix(field, "directly") && r.IntN(2) == 0 {
			continue
		}
		choices := fields[field]
		choice := choices[0]
		if r.IntN(3) == 0 {
			choice = choices[r.IntN(len(choices))]
		}
		written = append(written, fmt.Sprintf("%q:%s", field, choice))
	}
	if r.IntN(20) == 0 {
		written = append(written, `"stray":1`)
	}
	if r.IntN(20) == 0 && len(written) > 0 {
		written = append(written, written[0])
	}
	payload := "{" + strings.Join(written, ",") + "}"
	if r.IntN(25) == 0 {
		payload = pick("", "null", "[]", payload+"{}", payload[:len(payload)-1], payload+" ")(r)
	}
	return eventAsked{Name: "garden.seed." + name, Seed: pick("s-aaaaaa", "s-aaaaaa", "s-aaaaaa", "s-aaaaaa", "s-aaaaaa", "s-aaaaaa", "nope", "")(r), Payload: payload}
}

func askGardenEvents(ask asker) {
	model, declared, err := events.BuildGardenModel()
	if err != nil {
		panic(err)
	}
	ask("events.interpret", func(question string) string {
		asked := read[eventAsked](question)
		decision, err := model.Interpret(asked.Name, asked.Seed, []byte(asked.Payload))
		if err != nil {
			return "error"
		}
		rung, err := model.Recipients(asked.Seed, decision, seedParties)
		return or(fmt.Sprintf("%v %q %q %q", decision.Quiet(), decision.BellName(), decision.CausedBySessionID(), rung), err)
	}, each(*madeUp*3, 20, anEvent)...)
	cause := events.CausePayload{CausedBySessionID: "one", CausedBy: "user"}
	moved := events.LifecyclePayload{AttentionRequested: true, CausedBySessionID: "one", DirectlyNotified: "member:trellis"}
	edge := events.EdgePayload{EdgeKind: "blocks", TargetSeedID: "s-aaaaab", CausedBy: "attn"}
	pull := events.HarvestWhenPayload{PullRequestID: "github.com:o/r#1"}
	occur := func(question string) (events.Occurrence, error) {
		name, seed := two(question)
		switch name {
		case "planted":
			return events.Occur(model, declared.Planted, seed, cause)
		case "tended":
			return events.Occur(model, declared.Tended, seed, moved)
		case "parked":
			return events.Occur(model, declared.Parked, seed, moved)
		case "harvested":
			return events.Occur(model, declared.Harvested, seed, moved)
		case "withered":
			return events.Occur(model, declared.Withered, seed, moved)
		case "replanted":
			return events.Occur(model, declared.Replanted, seed, moved)
		case "body_edited":
			return events.Occur(model, declared.BodyEdited, seed, cause)
		case "note_added":
			return events.Occur(model, declared.NoteAdded, seed, events.NoteAddedPayload{NoteID: "n-aaaaaa"})
		case "file_changed":
			return events.Occur(model, declared.FileChanged, seed, cause)
		case "edge_linked":
			return events.Occur(model, declared.EdgeLinked, seed, edge)
		case "edge_unlinked":
			return events.Occur(model, declared.EdgeUnlinked, seed, edge)
		case "harvest_when_configured":
			return events.Occur(model, declared.HarvestWhenConfigured, seed, pull)
		case "harvest_when_cleared":
			return events.Occur(model, declared.HarvestWhenCleared, seed, pull)
		case "unblocked":
			return events.Occur(model, declared.Unblocked, seed, events.UnblockedPayload{BlockerSeedID: "s-aaaaab"})
		case "work_ready":
			return events.Occur(model, declared.WorkReady, seed, events.WorkReadyPayload{AutomationRunID: "r"})
		}
		panic(name)
	}
	ask("events.occur", func(question string) string {
		happened, err := occur(question)
		if err != nil {
			return "error: " + err.Error()
		}
		encoded, err := model.Encode(happened)
		if err != nil {
			return "error: " + err.Error()
		}
		told := encoded.Name + " " + encoded.Subject + " " + string(encoded.Payload)
		for _, detail := range []string{"", " by hand "} {
			entries, err := model.Entries(happened, detail)
			told += or(fmt.Sprintf("\n%q", entries), err)
		}
		return told
	}, "planted|s-aaaaaa", "tended|s-aaaaaa", "parked|s-aaaaaa", "harvested|s-aaaaaa", "withered|s-aaaaaa", "replanted|s-aaaaaa", "body_edited|s-aaaaaa", "note_added|s-aaaaaa", "file_changed|s-aaaaaa",
		"edge_linked|s-aaaaaa", "edge_unlinked|s-aaaaaa", "harvest_when_configured|s-aaaaaa", "harvest_when_cleared|s-aaaaaa", "unblocked|s-aaaaaa", "work_ready|s-aaaaaa", "planted|nope", "tended|")
	ask("events.pending", func(question string) string {
		bell, recipient := two(question)
		told := "fine"
		if err := model.ValidatePendingBell(bell); err != nil {
			told = err.Error()
		}
		eligible, err := model.RecipientEligible(bell, "s-aaaaaa", recipient, seedParties)
		return told + " " + or(fmt.Sprint(eligible), err)
	}, "seed activity|one", "seed activity|two", "seed activity|four", "seed activity|", "gone|one", "|")
	changes := []string{"", "planted", "tended", "parked", "harvested", "withered", "replanted", "body.edited", "note.added", "file.changed", "edge.linked", "edge.unlinked", "harvest_when.configured", "harvest_when.cleared", "unblocked", "work.ready", "unknown"}
	ask("events.change", func(change string) string {
		stronger := []string{}
		for _, other := range changes {
			if events.StrongerChange(change, other) {
				stronger = append(stronger, other)
			}
		}
		return fmt.Sprint(events.Change("garden.seed."+change), " ", events.Change(change), " ", events.ChangeCloses(change), " ", events.ChangeUnblocks(change), " ", stronger)
	}, changes...)
}

type recordAsked struct {
	NotifiedAt, ReadAt string
	Held               bool
}

func askInbox(ask asker) {
	ask("inbox.kinds", func(kind string) string {
		var told []string
		for _, peer := range []*inbox.Message{nil, {}, {AsUser: true}, {Turn: protocol.PeerTurn("steer")}} {
			told = append(told, fmt.Sprint(inbox.UsersVoice(inbox.Kind(kind), peer), inbox.Typed(inbox.Kind(kind), peer)))
		}
		return strings.Join(told, " ")
	}, "garden_seed", "peer_message", "quick_capture", "ask_answer", "authorization", "maintenance_prompt", "automation", "surface_answers", "artifact_comments", "", "other")
	ask("inbox.state", func(question string) string {
		record := read[recordAsked](question)
		return string(inbox.PeerRecord{To: who.ToTenderOf("s-aaaaaa"), NotifiedAt: record.NotifiedAt, ReadAt: record.ReadAt, Held: record.Held}.State())
	}, `{}`, `{"NotifiedAt":"n"}`, `{"ReadAt":"r"}`, `{"ReadAt":"r","Held":true}`, `{"NotifiedAt":"n","ReadAt":"r"}`, `{"NotifiedAt":"n","ReadAt":"r","Held":true}`)
	ask("inbox.due", func(seconds string) string {
		if seconds == "never" {
			return fmt.Sprint(inbox.Due(time.Time{}, gardenNow).Unix())
		}
		return fmt.Sprint(inbox.Due(gardenNow.Add(-time.Duration(number(seconds))*time.Second), gardenNow).Unix())
	}, "never", "0", "1", "299", "300", "301", "-60")
	attachments := []protocol.Attachment{{Name: "a \"b\".png", MediaType: "image/png", Bytes: 12, ID: "at-1"}, {Name: "é\n.txt", MediaType: "text/plain", Bytes: 0, ID: "at-2"}}
	ask("inbox.quick_capture", func(message string) string {
		return inbox.QuickCaptureText(message, nil) + "|" + inbox.QuickCaptureText(message, attachments) + "|" + inbox.FileLines(attachments)
	}, "", "Look at <this> & that", "two\nlines\n", "{{braces}}")
}
