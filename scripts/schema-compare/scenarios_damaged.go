package main

import (
	"fmt"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/store"
)

// damagedScenarios are rows that attn does not write, which Go reads in ways of its own.
func damagedScenarios() []scenario {
	seeds := declared(7, "core/garden", "seeds", "[]", "")
	dispatches := declared(8, "core/garden", "dispatches", "[]", "")
	watch := func(name, body string) scenario {
		return upgrading(139, "damaged "+name, slices.Concat(seeds, dispatches, []string{document(7, "s-planted", literal("{}")), document(8, "d0", literal(body))})...)
	}
	deep := strings.Repeat("[", 200) + strings.Repeat("]", 200)
	found := []scenario{
		watch("dispatch key repeated", `{"dispatcher_session":"w0","dispatcher_session":"w1","crown":"s-planted"}`),
		watch("dispatch unrelated known key repeated", `{"cwd":"/a","cwd":"/b","dispatcher_session":"w1","crown":"s-planted"}`),
		watch("dispatch keys in another case", `{"Dispatcher_Session":"w1","CROWN":"s-planted"}`),
		watch("dispatch unknown key nested deep", `{"x":`+deep+`,"dispatcher_session":"w1","crown":"s-planted"}`),
		watch("dispatch unknown key repeated", `{"x":1,"x":2,"dispatcher_session":"w1","crown":"s-planted"}`),
		watch("dispatch key null then value", `{"crown":null,"dispatcher_session":"w1","crown":"s-planted"}`),
		watch("dispatch huge number", `{"x":1e999,"dispatcher_session":"w1","crown":"s-planted"}`),
		watch("dispatch wrong type", `{"cwd":5,"dispatcher_session":"w1","crown":"s-planted"}`),
		watch("dispatch lone surrogate", `{"dispatcher_session":"w\ud800","crown":"s-planted"}`),
	}
	converted := func(name string, rows []string, run ...string) scenario {
		return scenario{
			name:  "165 damaged " + name,
			setup: then(at(store.HomeDBFileName, 158), on(store.HomeDBFileName, rows...), at(store.HomeDBFileName, 164), on(store.HomeDBFileName, run...)),
			mode:  "to:165",
		}
	}
	placed := single(literal(pane("p")), legacyPaneRow("'w'", "'p'", "'s'", "'t'", "'u'"))
	garden := append(slices.Clone(seeds), document(7, "s-000001", literal("{}")))
	manifest := func(name, text string) scenario {
		return converted("manifest "+name, nil, append(slices.Clone(garden), "UPDATE profile_migration SET imported_groups = "+literal(text))...)
	}
	draft := func(name, text string) scenario {
		return converted("draft "+name, placed, append(slices.Clone(garden), "UPDATE profile_migration SET draft = "+literal(text))...)
	}
	found = append(found,
		manifest("key repeated", `{"profile_id":"a","profile_id":"b","groups":null}`),
		manifest("key in another case", `{"Profile_ID":"b","groups":null}`),
		manifest("null leaf id", `{"profile_id":"b","groups":[{"id":"g","leaf_ids":[null]}]}`),
		manifest("null unplaced session", `{"profile_id":"b","groups":null,"unplaced_sessions":[null]}`),
		manifest("null group", `{"profile_id":"b","groups":[null]}`),
		manifest("slot minus zero", `{"profile_id":"b","groups":[{"id":"g","shortcut_slot":-0}]}`),
		manifest("slot as a real", `{"profile_id":"b","groups":[{"id":"g","shortcut_slot":1.0}]}`),
		manifest("unknown key nested deep", `{"x":`+deep+`,"profile_id":"b"}`),
		draft("key repeated", `{"desktops":[{"key":"a","key":"b"}]}`),
		draft("key in another case", `{"Desktops":5}`),
		draft("nested deep", `{"x":`+deep+`,"desktops":[]}`),
		draft("null desktop", `{"desktops":[null]}`),
		draft("slot minus zero", `{"desktops":[{"key":"a","shortcut_slot":-0}]}`),
		draft("ratio as an integer", `{"desktops":[{"key":"a","tree":{"ratio":1,"children":[{"group":"g"}]}}]}`),
	)
	for _, key := range []string{"A", "0A", "1A", "a_", "-", "é", " ", "z"} {
		found = append(found, upgrading(homeDesktop, fmt.Sprintf("damaged order key %q", key), desktop("'d1'", "p1", key, "''", "''", "'[]'"), profile("'p1'", "")))
	}
	bad := "a\xef\xbf\xbd"
	found = append(found, upgrading(159, "damaged active pane is not UTF-8", append(
		append([]string{session("s", "l"), session("s2", "m")}, workspace("'w'", "'t'", "'a'", bytesText("a\xff"), literal(split("x", "vertical", "0.5", pane("p"), pane(bad))))...),
		legacyPaneRow("'w'", "'p'", "'s'", "'t'", "'u'"), legacyPaneRow("'w'", literal(bad), "'s2'", "'t'", "'u'"))...))
	return append(found, damagedTimestamped()...)
}

func damagedTimestamped() []scenario {
	deepObject := func(levels int) string { return strings.Repeat(`{"a":`, levels) + "1" + strings.Repeat("}", levels) }
	operation := func(member, tenderSession string) string {
		return row("delegation_operations", "request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, profile_id, handover_tender_member, handover_tender_session",
			"h", "h", "{}", "done", "done", "", createdAt, updatedAt, "p1", member, tenderSession)
	}
	people := []string{
		row("crew_members", "member_key, profile_id, name", "alice", "p1", "Alicia\xe2\x82"),
		row("crew_members", "member_key, profile_id, name", "bob", "p1", "Bob"),
		row("sessions", "id, user_label, directory, profile_id, member_key", "s\xff", "l", "/d", "p1", "bob"),
	}
	seeds := declared(3, "core/garden", "seeds", "[]", "")
	found := []scenario{
		upgrading(gardenParties, "damaged handover session bytes", append(slices.Clone(people), operation("", "s9\xff"))...),
		upgrading(gardenParties, "damaged handover session bytes of a member", append(slices.Clone(people), operation("", "s\xff"))...),
		upgrading(gardenParties, "damaged handover member bytes", append(slices.Clone(people), operation("alicia\xe2\x82", ""))...),
		upgrading(seedWaits, "damaged reminder before year zero", append(slices.Clone(seeds), alone("a", "t", `{"set_at":"0000-01-01T00:00:00+01:00"}`)...)...),
		upgrading(seedWaits, "damaged infinite tender", append(slices.Clone(seeds), document(3, "a", `'{"profile_id":1e999,"tender":-1e999}'`), reminder("'a'", "1600000000", "'{}'"))...),
		upgrading(memberFileNames, "damaged infinite letter", slices.Concat(declared(7, "core/crew", "members", "[]", ""), documents(7, "a", `{"letter_path":1e999}`, "b", `{"letter_path":-1e999}`))...),
	}
	body := `{"id":"a","profile_id":"p1","planter_member":"x","x":` + deepObject(9990) + "}"
	for i, collection := range []string{"seeds", "notes", "dispatches"} {
		found = append(found, upgrading(gardenParties, "damaged deep "+collection, slices.Concat(declared(i+1, "core/garden", collection, "[]", "[]"), documents(i+1, "a", body))...))
	}
	return found
}
