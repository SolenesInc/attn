package daemon_test

import (
	"bufio"
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

var recordOldPhone = flag.Int("record-old-phone", 0, "write testdata/old_phones/api-<N>.jsonl for a new Home Gateway api; a recording that exists stays frozen")

const oldPhonesDir = "testdata/old_phones"

// A recording freezes what a phone of one Home Gateway api sends and the shape of what it reads back. Lines are
// {"phone": message} or {"home": shape} or {"home_output": terminal} or {"home_chunk": request}. A $name string is one of the conversation's ids.
type oldPhoneLine struct {
	Phone      json.RawMessage `json:"phone,omitempty"`
	Home       json.RawMessage `json:"home,omitempty"`
	HomeOutput string          `json:"home_output,omitempty"`
	HomeChunk  string          `json:"home_chunk,omitempty"`
}

type oldPhoneStep struct {
	since   int
	phone   string
	replies []string
}

const (
	homeOutputReply = "output"
	homeChunkReply  = "chunk"
)

// oldPhoneSteps feeds -record-old-phone only. A new api adds its commands here with since set to it.
var oldPhoneSteps = []oldPhoneStep{
	{1, `{"cmd":"hello","api":$api,"device_id":"phone"}`, []string{"welcome", "sessions"}},
	{3, ``, []string{"ask", "asks"}},
	{6, ``, []string{"garden_seeds", "garden"}},
	{2, `{"cmd":"ping"}`, []string{"pong"}},
	{3, `{"cmd":"ask_image","ask_id":"$ask","src":"missing.png","offset":0,"request_id":"image"}`, []string{"ask_image_error"}},
	{4, `{"cmd":"submit_prompt","session_id":"$session","text":"Yes, land it.","request_id":"submit"}`, []string{"submit_result"}},
	{35, `{"cmd":"submit_prompt","session_id":"$session","text":"Then the docs.","after_turn":true,"request_id":"submit-after"}`, []string{"submit_result"}},
	{35, `{"cmd":"submit_prompt","session_id":"$session","text":"","pictures":["picture-missing"],"request_id":"submit-picture"}`, []string{"submit_result"}},
	{35, `{"cmd":"chat_picture","session_id":"$session","picture_id":"picture-missing","offset":0,"request_id":"picture"}`, []string{"chat_picture_error"}},
	{4, `{"cmd":"terminal_attach","terminal_id":"$terminal","cols":49,"rows":35,"credit":262144}`, []string{"terminal_screen"}},
	{4, `{"cmd":"terminal_focus","terminal_id":"$terminal"}`, nil},
	{4, `{"cmd":"terminal_input","terminal_id":"$terminal","data":"echo from-the-phone\n"}`, []string{homeOutputReply}},
	{4, `{"cmd":"terminal_credit","terminal_id":"$terminal","bytes":4096}`, nil},
	{4, `{"cmd":"terminal_resize","terminal_id":"$terminal","cols":60,"rows":30}`, []string{"terminal_resized"}},
	{4, `{"cmd":"terminal_detach","terminal_id":"$terminal"}`, nil},
	{9, `{"cmd":"ask_seed_mentions","ask_id":"$ask","request_id":"mentions"}`, []string{"ask_seed_mentions_result"}},
	{54, `{"cmd":"attachment_put","owner":{"kind":"ask","id":"$ask"},"attachment_id":"6f9619ff-8b86-4d01-b42d-00cf4fc964fc","name":"Note.txt","offset":0,"data_base64":"YSBub3Rl","is_last":true,"request_id":"attach-put"}`, []string{"attachment_put_result"}},
	{54, `{"cmd":"attachment_discard","attachment_id":"6f9619ff-8b86-4d01-b42d-00cf4fc964fc","request_id":"attach-discard"}`, []string{"attachment_discard_result"}},
	{21, `{"cmd":"ask_answer","ask_id":"$ask","answers":[{"key":"q1","picked":["Postgres"]}],"artifacts_seen":[{"artifact_id":"$artifact","version":1}],"request_id":"seen"}`, []string{"ask_answer_result"}},
	{20, `{"cmd":"ask_answer","ask_id":"$ask","answers":[{"key":"q1","picked":["Postgres"],"artifact":{"artifact_id":"$artifact","version":1}}],"request_id":"proposed"}`, []string{"ask_answer_result"}},
	{3, `{"cmd":"ask_answer","ask_id":"$ask","answers":[{"key":"q1","picked":["Postgres"]}],"note":"from the phone","request_id":"answer"}`, []string{"ask_answer_result"}},
	{54, `{"cmd":"ask_answer","ask_id":"$ask","answers":[{"key":"q1","picked":["Postgres"],"attachments":[]}],"attachments":[],"request_id":"answer-attachments"}`, []string{"ask_answer_result"}},
	{32, `{"cmd":"ask_dismiss","ask_id":"$told","request_id":"dismiss"}`, []string{"ask_dismiss_result"}},
	{6, `{"cmd":"seed_get","seed_id":"$seed","request_id":"read"}`, []string{"seed_detail"}},
	{25, `{"cmd":"seed_body_get","seed_id":"$seed","offset":0,"request_id":"seed-body"}`, []string{"seed_body_chunk"}},
	{26, `{"cmd":"seed_body_get","seed_id":"$seed","offset":0,"format":"attndoc","request_id":"seed-body-doc"}`, []string{"seed_body_chunk"}},
	{28, `{"cmd":"chat_approve","session_id":"$session","call":"call-missing","choice":"now","request_id":"approve"}`, []string{"chat_approve_result"}},
	{34, `{"cmd":"chat_watch","session_id":"$session","courier":"courier-1"}`, []string{"courier_ended"}},
	{34, `{"cmd":"courier_ack","courier":"courier-1","applied":1}`, nil},
	{34, `{"cmd":"courier_close","courier":"courier-1"}`, nil},
	{34, `{"cmd":"chat_rows","session_id":"$session","limit":40,"request_id":"rows"}`, []string{"chat_rows_result"}},
	{34, `{"cmd":"chat_stop","session_id":"$session","target":{"conversation":"$session","entry":1},"request_id":"stop"}`, []string{"chat_result"}},
	{34, `{"cmd":"chat_continue","session_id":"$session","request_id":"continue"}`, []string{"chat_result"}},
	{34, `{"cmd":"approval_rules","request_id":"approval-rules"}`, []string{"chat_result"}},
	{34, `{"cmd":"approval_rule_revoke","id":"rule-missing","request_id":"rule-revoke"}`, []string{"chat_result"}},
	{26, `{"cmd":"seed_block_toggle","seed_id":"$seed","block_id":"b_missing","checked":true,"body_doc_sha256":"0000000000000000000000000000000000000000000000000000000000000000","request_id":"seed-toggle"}`, []string{"seed_result"}},
	{6, `{"cmd":"seed_note","seed_id":"$seed","body":"from the phone","request_id":"note"}`, []string{"seed_result"}},
	{7, ``, []string{"seed_changed"}},
	{12, `{"cmd":"seed_wait_end","seed_id":"$seed","action":"cancel","request_id":"wait"}`, []string{"seed_result"}},
	{6, `{"cmd":"seed_move","seed_id":"$seed","verb":"park","text":"later","request_id":"move"}`, []string{"seed_result"}},
	{10, `{"cmd":"crew_start","crew_member":"keel","request_id":"start"}`, []string{"crew_start_result"}},
	{16, `{"cmd":"push_bell_set","session_id":"$session","level":"attention","scope":"phone","request_id":"bell-set"}`, []string{"push_bell_set_result"}},
	{16, `{"cmd":"push_bell_clear","session_id":"$session","scope":"phone","request_id":"bell-clear"}`, []string{"push_bell_clear_result"}},
	{24, `{"cmd":"push_prefs_set","rules":{"notify":"roles","roles":["builder"],"asks_always":true},"request_id":"rules"}`, []string{"push_prefs_set_result"}},
	{18, `{"cmd":"artifact_get","artifact_id":"$artifact","offset":0,"request_id":"artifact"}`, []string{"artifact_chunk"}},
	{18, `{"cmd":"artifact_open","artifact_id":"$artifact"}`, []string{"artifact_changed"}},
	{18, `{"cmd":"artifact_close","artifact_id":"$artifact"}`, nil},
	{19, `{"cmd":"artifact_comment","artifact_id":"$artifact","window":{"width":390,"height":760},"comments":[{"version":1,"text":"Two layouts","path":"body > p","box":{"x":8,"y":16,"width":374,"height":18},"words":"make the heading smaller"}],"request_id":"comment"}`, []string{"artifact_comment_result"}},
	{36, `{"cmd":"file_open","shown_by":{"ask_id":"$ask"},"target":"missing.pdf","request_id":"file-missing"}`, []string{"file_error"}},
	{36, `{"cmd":"file_open","shown_by":{"seed_id":"$seed"},"target":"run.txt","request_id":"file-open"}`, []string{"file_opened"}},
	{36, `{"cmd":"file_chunk","file":"$file","offset":0,"length":6,"request_id":"file-chunk"}`, []string{homeChunkReply}},
	{36, `{"cmd":"file_close","file":"$file"}`, nil},
	{37, `{"cmd":"seed_lookup","ids":["$seed","s-000000"],"request_id":"seed-lookup"}`, []string{"seed_lookup_result"}},
	{41, `{"cmd":"seed_lookup","ids":[],"slugs":["ship-phone","no-such-seed"],"request_id":"slug-lookup"}`, []string{"seed_lookup_result"}},
	{37, `{"cmd":"sessions_closed","ids":["$session"],"request_id":"sessions-closed"}`, []string{"sessions_closed_result"}},
	{38, ``, []string{"chat_drafts"}},
	{38, `{"cmd":"chat_draft_save","session_id":"$session","generation":1,"text":"Not sent yet.","pictures":[],"request_id":"draft-save"}`, []string{"chat_draft_save_result"}},
	{39, `{"cmd":"surface_open","surface":"$surface"}`, []string{"surface_changed"}},
	{39, `{"cmd":"surface_action","request_id":"surface-act","run_id":"run-1","surface":"$surface","node_id":"f","action":"submit","args":{"values":{"tag":"v2"}}}`, []string{"surface_action_result"}},
	{39, `{"cmd":"file_open","shown_by":{"surface_id":"$surface"},"target":"missing.png","request_id":"surface-file"}`, []string{"file_error"}},
	{39, `{"cmd":"surface_close","surface":"$surface"}`, nil},
	{40, `{"cmd":"card_watch","module":"answers","subjects":[{"chat":"12"}]}`, []string{"module_changed"}},
	{56, `{"cmd":"card_watch","module":"answers","subjects":[{"chat":"12"}],"wants":[["pages","p1"]]}`, []string{"module_changed"}},
	{40, `{"cmd":"module_write","request_id":"module-write","module":"answers","path":["inbox","note"],"value":"from the phone"}`, []string{"module_result"}},
	{40, `{"cmd":"module_run","request_id":"module-run","run_id":"run-2","module":"answers","command":"session.priority","args":{"id":"$session"}}`, []string{"module_result"}},
	{40, `{"cmd":"card_unwatch","module":"answers"}`, nil},
	{42, `{"cmd":"submit_prompt","session_id":"$session","text":"Another way.","back_to":1,"request_id":"submit-back"}`, []string{"submit_result"}},
	{42, `{"cmd":"chat_rows","session_id":"$session","from":1,"aside":1,"request_id":"rows-aside"}`, []string{"chat_rows_result"}},
	{42, `{"cmd":"chat_bring_back","session_id":"$session","go_back":1,"request_id":"bring-back"}`, []string{"chat_result"}},
	{43, `{"cmd":"chat_note","session_id":"$session","back_to":1,"request_id":"note"}`, []string{"chat_result"}},
	{43, `{"cmd":"submit_prompt","session_id":"$session","text":"Again.","back_to":1,"note":"It was tried.","request_id":"submit-note"}`, []string{"submit_result"}},
	{44, `{"cmd":"chat_point_files","session_id":"$session","back_to":1,"request_id":"files"}`, []string{"chat_result"}},
	{44, `{"cmd":"submit_prompt","session_id":"$session","text":"Once more.","back_to":1,"restore_files":true,"request_id":"submit-files"}`, []string{"submit_result"}},
	{46, `{"cmd":"chat_tree","session_id":"$session","request_id":"tree"}`, []string{"chat_rows_result"}},
	{46, `{"cmd":"submit_prompt","session_id":"$session","text":"From there.","place":0,"request_id":"submit-place"}`, []string{"submit_result"}},
	{46, `{"cmd":"chat_rows","session_id":"$session","from":1,"place":1,"request_id":"rows-place"}`, []string{"chat_rows_result"}},
	{46, `{"cmd":"chat_note","session_id":"$session","back_to":0,"place":0,"request_id":"note-place"}`, []string{"chat_result"}},
	{46, `{"cmd":"chat_point_files","session_id":"$session","back_to":0,"place":0,"request_id":"files-place"}`, []string{"chat_rows_result"}},
	{46, `{"cmd":"chat_file_diff","session_id":"$session","place":0,"path":"a","request_id":"diff-place"}`, []string{"chat_rows_result"}},
	{47, `{"cmd":"notebook_folder","folder":"","request_id":"notebook-folder"}`, []string{"notebook_result"}},
	{47, `{"cmd":"notebook_notes","words":"nothing-is-named-this","request_id":"notebook-notes"}`, []string{"notebook_result"}},
	{47, `{"cmd":"file_open","shown_by":{"notebook":""},"target":"missing.md","request_id":"notebook-file"}`, []string{"file_error"}},
	{47, `{"cmd":"file_open","shown_by":{"notebook":""},"target":"start.md","request_id":"notebook-note"}`, []string{"file_opened"}},
	{48, `{"cmd":"file_comment","id":"comment-1","shown_by":{"notebook":""},"target":"start.md","text":"Say why.","passage":"# Start","is_passage_unique":true,"request_id":"file-comment"}`, []string{"file_comment_result"}},
	{48, `{"cmd":"file_comments","shown_by":{"notebook":""},"target":"start.md","request_id":"file-comments"}`, []string{"file_comments_result"}},
	{49, `{"cmd":"session_files","session_id":"$session","request_id":"session-files"}`, []string{"session_files_result"}},
	{49, `{"cmd":"file_open","shown_by":{"session_id":"$session"},"target":"/missing.md","request_id":"session-file"}`, []string{"file_error"}},
	{51, `{"cmd":"share_file","share_id":"6f9619ff-8b86-4d01-b42d-00cf4fc964ff","file_id":"6f9619ff-8b86-4d01-b42d-00cf4fc964fe","name":"Sketch.txt","offset":0,"data_base64":"YSBza2V0Y2g=","is_last":true,"request_id":"share-file"}`, []string{"share_file_result"}},
	{51, `{"cmd":"share_send","share_id":"6f9619ff-8b86-4d01-b42d-00cf4fc964ff","session_id":"$session","text":"Build this.","file_ids":["6f9619ff-8b86-4d01-b42d-00cf4fc964fe"],"request_id":"share-send"}`, []string{"share_send_result"}},
	{51, `{"cmd":"share_discard","file_ids":[],"request_id":"share-discard"}`, []string{"share_discard_result"}},
	{57, `{"cmd":"share_send","share_id":"6f9619ff-8b86-4d01-b42d-00cf4fc964fd","session_id":"$session","text":"What is this?","file_ids":[],"module":"answers","request_id":"share-send-module"}`, []string{"share_send_result"}},
	{52, `{"cmd":"garden_search","search":"nothing-is-named-this","request_id":"garden-search"}`, []string{"garden_search_result"}},
	{54, `{"cmd":"chat_file_bring","session_id":"$session","attachment_id":"6f9619ff-8b86-4d01-b42d-00cf4fc964fb","request_id":"chat-file-bring"}`, []string{"chat_file_bring_result"}},
	{58, `{"cmd":"chat_dismiss_failure","session_id":"$session","request_id":"chat-dismiss-failure"}`, []string{"chat_result"}},
	{59, `{"cmd":"harness_logo","hash":"no-such-logo","request_id":"harness-logo"}`, []string{"harness_logo_result"}},
	{60, `{"cmd":"plan_get","plan":{"seed_id":"$seed"},"request_id":"plan"}`, []string{"plan_read"}},
	{60, `{"cmd":"plan_review_send","id":"review-1","plan":{"note":"start.md"},"text":"# Start\n","marks":[{"id":"mark-1","kind":"change","quote":"Start","line":1,"text":"Say why."}],"settles":[],"request_id":"plan-review"}`, []string{"plan_review_send_result"}},
	{61, `{"cmd":"chat_models","session_id":"$session","renew":true,"request_id":"chat-models"}`, []string{"chat_models_result"}},
	{61, `{"cmd":"chat_model","session_id":"$session","model":"claude-sonnet-fake","request_id":"chat-model"}`, []string{"chat_result"}},
	{63, `{"cmd":"sessions_closed","ids":[],"refs":["$session"],"request_id":"session-refs"}`, []string{"sessions_closed_result"}},
	{65, `{"cmd":"session_settle","session_id":"$session","request_id":"settle"}`, []string{"session_settle_result"}},
	{66, `{"cmd":"session_reopen","session_id":"$session","request_id":"reopen"}`, []string{"session_reopen_result"}},
	{66, `{"cmd":"session_close","session_id":"no-such-session","request_id":"close"}`, []string{"session_close_result"}},
	{67, `{"cmd":"queue_fold_set","fold":false,"request_id":"fold"}`, []string{"queue_fold_set_result"}},
	{69, `{"cmd":"chat_call_stop","session_id":"$session","call":"no-such-call","request_id":"call-stop"}`, []string{"chat_result"}},
	{69, `{"cmd":"chat_background","session_id":"$session","call":"no-such-call","request_id":"background"}`, []string{"chat_result"}},
	{13, `{"cmd":"plant_seed_from_the_future","request_id":"future"}`, []string{"unserved"}},
}

const oldPhonesModule = `name  = "answers"
title = "Answers"

[data.inbox]
[data.cards]
[data.draft]

[screen.reply]
place   = "chat"
surface = "cards"
`

type oldPhoneConversation struct {
	t     *testing.T
	phone *testPhone
	ids   map[string]string
	read  [][]byte
}

func startOldPhoneConversation(t *testing.T) *oldPhoneConversation {
	t.Helper()
	w := newCrewWorldBesideOthers(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	giveImportedMemberAHarness(t, cli, "keel")
	setCrew(t, cli, "chief", protocol.CrewSetMessage{Agent: protocol.Ptr("claude")})
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(session)
	awaitClaudeAtItsPrompt(app, session)
	shell := w.Spawn(app, shellHarness, w.Path("shell"))
	asked, err := cli.AskOpen(protocol.SessionID(session), "", cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	told, err := cli.AskOpen(protocol.SessionID(session), "", landedAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask without questions: %v", err)
	}
	planted, err := cli.SeedPlant(protocol.SessionID(session), "Ship the phone", "The phone reads the Garden.", "", "")
	if err != nil {
		t.Fatalf("seed: %v", err)
	}
	writeFileAt(t, filepath.Join(w.Dir, "notebook", "start.md"), []byte("# Start\n"))
	run := filepath.Join(t.TempDir(), "run.txt")
	writeFileAt(t, run, []byte("it ran"))
	if _, err := cli.SeedFileTransfer(protocol.SessionID(session), planted.ID, "copy", run, "", "", nil); err != nil {
		t.Fatalf("seed file: %v", err)
	}
	published, err := artifactWorld{t: t, w: w}.publish(session, "board.html", "<!doctype html><p>Two layouts</p>", nil)
	if err != nil {
		t.Fatalf("artifact: %v", err)
	}
	form := filepath.Join(t.TempDir(), "form.json")
	writeFileAt(t, form, []byte(`{"title":"Release","nodes":[{"id":"f","k":"form","p":{"submit":"Send"},"c":[{"id":"tag","k":"field"}]}]}`))
	surface := runSurface[protocol.SurfaceOpenResult](t, cli, protocol.SessionID(session), "surface open", command.SurfaceOpenArgs{Path: form})
	made := asPerson[protocol.ModuleNewResult](t, cli, "module new", command.ModuleNewArgs{Module: "answers", To: filepath.Join(t.TempDir(), "answers")})
	folder := made.Folder
	if err := os.Remove(filepath.Join(folder, "answers.luau")); err != nil {
		t.Fatal(err)
	}
	writeFileAt(t, filepath.Join(folder, "module.toml"), []byte(oldPhonesModule))
	asPerson[protocol.ModuleInstallResult](t, cli, "module install", command.ModuleInstallArgs{Source: folder})
	return &oldPhoneConversation{
		t: t, phone: connectPhone(t, w, "phone", app.SelectedProfile()),
		ids: map[string]string{
			"$session": session, "$terminal": app.Terminal(shell), "$ask": asked.ID, "$told": told.ID, "$seed": planted.ID,
			"$artifact": published.Artifact.ID, "$surface": surface.Surface,
		},
	}
}

func (c *oldPhoneConversation) send(message string) {
	c.t.Helper()
	for name, id := range c.ids {
		message = strings.ReplaceAll(message, name, id)
	}
	c.phone.send(json.RawMessage(message))
}

// await consumes the first frame the phone has read, or now reads, that found accepts.
func (c *oldPhoneConversation) await(what string, found func(frame []byte) string) []byte {
	c.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	closest := "nothing like it arrived"
	take := func(frame []byte) bool {
		mismatch := found(frame)
		if mismatch == "" {
			return true
		}
		if mismatch != "another kind" {
			closest = fmt.Sprintf("%s in %s", mismatch, frame)
		}
		return false
	}
	for i, frame := range c.read {
		if take(frame) {
			c.read = slices.Delete(c.read, i, i+1)
			return frame
		}
	}
	for {
		select {
		case frame := <-c.phone.fromHome:
			if take(frame) {
				return frame
			}
			c.read = append(c.read, frame)
		case <-guard.C:
			c.t.Fatalf("a phone of this api waits for %s, and after fakeagent.HangGuard=%s: %s", what, fakeagent.HangGuard, closest)
		}
	}
}

func (c *oldPhoneConversation) awaitChunk() string {
	c.t.Helper()
	select {
	case chunk := <-c.phone.fileChunks:
		return chunk.RequestID
	case <-time.After(fakeagent.HangGuard):
		c.t.Fatalf("a phone of this api read no chunk of its file within fakeagent.HangGuard=%s", fakeagent.HangGuard)
		return ""
	}
}

func (c *oldPhoneConversation) keepsFile(opened []byte) {
	var file struct {
		File string `json:"file"`
	}
	if eventOf(opened) == "file_opened" && json.Unmarshal(opened, &file) == nil {
		c.ids["$file"] = file.File
	}
}

func eventOf(frame []byte) string {
	if len(frame) == 0 || frame[0] != '{' {
		return ""
	}
	var head struct {
		Event string `json:"event"`
	}
	_ = json.Unmarshal(frame, &head)
	return head.Event
}

func (c *oldPhoneConversation) awaitOutput(terminal string) {
	c.t.Helper()
	c.await("output of terminal "+terminal, func(frame []byte) string {
		if frame[0] != protocol.BinaryFrameTypePtyOutput {
			return "another kind"
		}
		id, _, _, err := protocol.DecodePtyOutputFrame(frame)
		if err != nil {
			return "an output frame that does not decode: " + err.Error()
		}
		if string(id) != terminal {
			return "another kind"
		}
		return ""
	})
}

// noLongerSent holds the optional fields a recording has and a home stopped sending.
var noLongerSent = map[string]bool{
	"module_changed.source.local_data": true,
	"chat_result.failure":              true,
}

var frozenExactly = map[string]bool{"event": true, "cmd": true, "request_id": true, "api": true, "delivered": true}

// shapeMismatch names where got breaks what a phone that read want relies on. New fields never break it.
func (c *oldPhoneConversation) shapeMismatch(path string, want, got any) string {
	key := path[strings.LastIndex(path, ".")+1:]
	switch want := want.(type) {
	case map[string]any:
		object, ok := got.(map[string]any)
		if !ok {
			return fmt.Sprintf("%s is %T, want an object", path, got)
		}
		if _, failed := object["error"]; failed && want["error"] == nil {
			return fmt.Sprintf("%s reports an error", path)
		}
		for field, value := range want {
			present, ok := object[field]
			if !ok && noLongerSent[path+"."+field] {
				continue
			}
			if !ok {
				return fmt.Sprintf("%s.%s is missing", path, field)
			}
			if mismatch := c.shapeMismatch(path+"."+field, value, present); mismatch != "" {
				return mismatch
			}
		}
	case []any:
		list, ok := got.([]any)
		if !ok {
			return fmt.Sprintf("%s is %T, want a list", path, got)
		}
		for _, shape := range want {
			mismatch := fmt.Sprintf("%s is empty", path)
			for i, element := range list {
				if mismatch = c.shapeMismatch(fmt.Sprintf("%s[%d]", path, i), shape, element); mismatch == "" {
					break
				}
			}
			if mismatch != "" {
				return mismatch
			}
		}
	case string:
		text, ok := got.(string)
		if !ok {
			return fmt.Sprintf("%s is %T, want a string", path, got)
		}
		id, named := c.ids[want]
		if named && text != id || !named && frozenExactly[key] && text != want {
			return fmt.Sprintf("%s is %q, want %q", path, text, want)
		}
	case float64:
		number, ok := got.(float64)
		if !ok {
			return fmt.Sprintf("%s is %T, want a number", path, got)
		}
		if frozenExactly[key] && number != want {
			return fmt.Sprintf("%s is %v, want %v", path, number, want)
		}
	case bool:
		value, ok := got.(bool)
		if !ok {
			return fmt.Sprintf("%s is %T, want a boolean", path, got)
		}
		if frozenExactly[key] && value != want {
			return fmt.Sprintf("%s is %v, want %v", path, value, want)
		}
	}
	return ""
}

func (c *oldPhoneConversation) awaitShape(line json.RawMessage) {
	c.t.Helper()
	var want map[string]any
	if err := json.Unmarshal(line, &want); err != nil {
		c.t.Fatalf("recording line %s: %v", line, err)
	}
	event, _ := want["event"].(string)
	cards := heldCards{}
	c.await(string(line), func(frame []byte) string {
		if eventOf(frame) != event {
			return "another kind"
		}
		var got any
		if err := json.Unmarshal(frame, &got); err != nil {
			return err.Error()
		}
		c.keepsFile(frame)
		if event == "module_changed" {
			cards.fold(got.(map[string]any))
		}
		return c.shapeMismatch(event, want, got)
	})
}

type heldCards map[string]map[string]any

func (held heldCards) fold(frame map[string]any) {
	module := frame["module"].(string)
	if held[module] == nil || frame["reset"] == true {
		held[module] = map[string]any{}
	}
	for _, change := range frame["changes"].([]any) {
		held[module][fmt.Sprint(change.(map[string]any)["path"])] = change
	}
	frame["changes"] = slices.Collect(maps.Values(held[module]))
}

func readOldPhone(t *testing.T, path string) []oldPhoneLine {
	t.Helper()
	file, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	var lines []oldPhoneLine
	scanner := bufio.NewScanner(file)
	scanner.Buffer(nil, 1<<20)
	for scanner.Scan() {
		var line oldPhoneLine
		if err := json.Unmarshal(scanner.Bytes(), &line); err != nil {
			t.Fatalf("%s: %v in %s", path, err, scanner.Bytes())
		}
		lines = append(lines, line)
	}
	if err := scanner.Err(); err != nil {
		t.Fatal(err)
	}
	return lines
}

func recordedOldPhones(t *testing.T) map[int]string {
	t.Helper()
	paths, err := filepath.Glob(filepath.Join(oldPhonesDir, "api-*.jsonl"))
	if err != nil {
		t.Fatal(err)
	}
	recorded := map[int]string{}
	for _, path := range paths {
		api, err := strconv.Atoi(regexp.MustCompile(`\d+`).FindString(filepath.Base(path)))
		if err != nil {
			t.Fatal(err)
		}
		recorded[api] = path
	}
	return recorded
}

func TestAPhoneOfEveryHomeGatewayAPIKeepsWorkingAgainstThisHome(t *testing.T) {
	t.Parallel()
	if *recordOldPhone != 0 {
		recordOldPhoneConversation(t, *recordOldPhone)
		return
	}
	recorded := recordedOldPhones(t)
	if recorded[homegateway.APIVersion] == "" {
		t.Fatalf("the Home Gateway api is %d and %s has no api-%d.jsonl. Add the new commands to oldPhoneSteps, then run: go test ./internal/daemon -run TestAPhoneOfEveryHomeGatewayAPI -record-old-phone=%d", homegateway.APIVersion, oldPhonesDir, homegateway.APIVersion, homegateway.APIVersion)
	}
	for api := 1; api <= homegateway.APIVersion; api++ {
		path := recorded[api]
		if path == "" {
			t.Errorf("%s has no recording of api %d, and recordings are never removed", oldPhonesDir, api)
			continue
		}
		t.Run(fmt.Sprintf("api %d", api), func(t *testing.T) {
			t.Parallel()
			conversation := startOldPhoneConversation(t)
			lines := readOldPhone(t, path)
			if api < homegateway.OldestAPIVersion {
				conversation.send(string(lines[0].Phone))
				conversation.await("a refusal", func(frame []byte) string {
					if eventOf(frame) != "refused" {
						return "another kind"
					}
					return ""
				})
				return
			}
			for _, line := range lines {
				switch {
				case line.Phone != nil:
					conversation.send(string(line.Phone))
				case line.Home != nil:
					conversation.awaitShape(line.Home)
				case line.HomeOutput != "":
					conversation.awaitOutput(conversation.ids[line.HomeOutput])
				case line.HomeChunk != "":
					if answered := conversation.awaitChunk(); answered != line.HomeChunk {
						t.Fatalf("a chunk answers %q, want %q", answered, line.HomeChunk)
					}
				}
			}
		})
	}
}

func frozenShape(key string, value any, ids map[string]string) any {
	switch value := value.(type) {
	case map[string]any:
		shape := map[string]any{}
		for field, inner := range value {
			shape[field] = frozenShape(field, inner, ids)
		}
		return shape
	case []any:
		shapes := []any{}
		seen := map[string]bool{}
		for _, element := range value {
			shape := frozenShape(key, element, ids)
			encoded, err := json.Marshal(shape)
			if err != nil {
				panic(err)
			}
			if !seen[string(encoded)] {
				seen[string(encoded)] = true
				shapes = append(shapes, shape)
			}
		}
		return shapes
	case string:
		for name, id := range ids {
			if value == id {
				return name
			}
		}
		if frozenExactly[key] {
			return value
		}
		return "text"
	case float64:
		if frozenExactly[key] {
			return value
		}
		return 0
	case bool:
		if frozenExactly[key] {
			return value
		}
		return false
	}
	return value
}

func recordOldPhoneConversation(t *testing.T, api int) {
	path := filepath.Join(oldPhonesDir, fmt.Sprintf("api-%d.jsonl", api))
	if _, err := os.Stat(path); err == nil {
		t.Fatalf("%s exists, and a recording stays frozen: old phones still send what it says", path)
	}
	conversation := startOldPhoneConversation(t)
	var out bytes.Buffer
	write := func(line oldPhoneLine) {
		encoded, err := json.Marshal(line)
		if err != nil {
			t.Fatal(err)
		}
		out.Write(append(encoded, '\n'))
	}
	for _, step := range oldPhoneSteps {
		if step.since > api {
			continue
		}
		if step.phone != "" {
			message := strings.ReplaceAll(step.phone, "$api", strconv.Itoa(api))
			write(oldPhoneLine{Phone: json.RawMessage(message)})
			conversation.send(message)
		}
		for _, reply := range step.replies {
			if reply == homeOutputReply {
				conversation.awaitOutput(conversation.ids["$terminal"])
				write(oldPhoneLine{HomeOutput: "$terminal"})
				continue
			}
			if reply == homeChunkReply {
				write(oldPhoneLine{HomeChunk: conversation.awaitChunk()})
				continue
			}
			frame := conversation.await(reply, func(frame []byte) string {
				if eventOf(frame) != reply {
					return "another kind"
				}
				return ""
			})
			var value any
			if err := json.Unmarshal(frame, &value); err != nil {
				t.Fatal(err)
			}
			conversation.keepsFile(frame)
			shape, err := json.Marshal(frozenShape("", value, conversation.ids))
			if err != nil {
				t.Fatal(err)
			}
			write(oldPhoneLine{Home: shape})
		}
	}
	if err := os.WriteFile(path, out.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
}
