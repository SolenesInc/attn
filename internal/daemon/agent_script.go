package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"math"
	"net/http"
	"os"
	"regexp"
	"slices"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/catalog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/mcpserver"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/script"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	scriptCommandLimit = 1000             // Reading and noting each child of a plot with 96 children is 192 commands.
	scriptCallLimit    = 50 * time.Second // The entry attn gives Claude Code times out at 60 s, and two delegate calls of 20 s fit.
	scriptCallGrace    = 2 * time.Second  // 200 scripts ended within 2 ms of their last answer on ai-sandbox.

	scriptCallTimer stepclock.Name = "agent-script-call"
	scriptKillTimer stepclock.Name = "agent-script-kill"
)

const (
	scriptLedgerChars  = 30_000 // attn's lines take their room before the script's text, so the ledger, with one more line of at most ledgerArgsChars and ledgerReceiptChars, stays within script.ResultText. 192 notes of 190 characters, each after a read, took 41,294: a call now makes about 140 of them.
	ledgerStringChars  = 120    // The notes a script cut out of other text wrongly were 44 to 60.
	ledgerArgsChars    = 1_000  // The longest of 131 changing calls in the stored bench runs, a plot, wrote 719.
	ledgerReceiptChars = 20_000 // A plot of 96 children answered 12,940.
)

const scriptPictureLimit = 16 // The busiest script of 185 benchmarked agent runs took 8 shots.

const (
	codeActs         = "acts"
	codeCommandLimit = "command_limit"
	codeChangeLimit  = "change_limit"
	codeCallLimit    = "call_limit"
	codeClientGone   = "client_gone"
	codeHomeLost     = "home_lost"
)

var errScriptCallLimit = fmt.Errorf("one call runs at most %d s", int(scriptCallLimit.Seconds()))

type scriptTool struct {
	name     string
	most     catalog.Effect
	external bool
	offered  *offeredTools
}

func effectRank(effect catalog.Effect) int {
	switch effect {
	case catalog.EffectRead:
		return 1
	case catalog.EffectRecord:
		return 2
	case catalog.EffectAct:
		return 3
	default:
		return 4
	}
}

var scriptToolEffects = map[string]catalog.Effect{doToolName: catalog.EffectAct, recordToolName: catalog.EffectRecord}

type scriptRun struct {
	d           *Daemon
	call        *agentCall
	tool        scriptTool
	whole       context.Context
	working     context.Context
	ran         int
	limit       string
	limitStops  string
	results     []string
	ledger      []string
	ledgerChars int
	readOnce    []readOnce
	pictures    []mcpserver.Content
	unshown     int
}

type readOnce struct {
	call   string
	result string
}

func (d *Daemon) runAgentScript(ctx context.Context, call *agentCall, tool scriptTool, source string) mcpserver.Result {
	whole, kill := context.WithCancelCause(ctx)
	defer kill(nil)
	working, end := context.WithCancelCause(whole)
	defer end(nil)
	endTimer := d.clock.AfterFunc(scriptCallTimer, scriptCallLimit, func() { end(errScriptCallLimit) })
	defer endTimer.Stop()
	killTimer := d.clock.AfterFunc(scriptKillTimer, scriptCallLimit+scriptCallGrace, func() { kill(errScriptCallLimit) })
	defer killTimer.Stop()

	started := time.Now()
	run := &scriptRun{d: d, call: call, tool: tool, whole: whole, working: working}
	out := script.Run(whole, script.Job{Source: source, Functions: tool.offered.commandNames, Limits: script.DefaultLimits, Search: run.search}, run.command)
	if context.Cause(working) == errScriptCallLimit {
		run.limit, run.limitStops = errScriptCallLimit.Error(), "no command after the limit ran"
	}
	ending := "ok"
	if failed := run.failure(out); failed != "" {
		ending, _, _ = strings.Cut(failed, "\n")
	}
	result := run.result(out)
	d.logf("agent tools: %s by %s (session %s) ran %d commands, %d changed something, answered %d characters, in %s: %s", tool.name, call.who, call.caller.Session, run.ran, len(run.ledger), utf8.RuneCountInString(result.Content[0].Text), time.Since(started).Round(time.Millisecond), cutEnd(ending, loggedTextChars))
	return result
}

var effectKnownOnlyAtHome = []string{"module run", "tile call"}

func (run *scriptRun) homeRunsOnlyReads(tool agentTool) bool {
	return slices.Contains(effectKnownOnlyAtHome, tool.def.Command) && run.tool.most != catalog.EffectAct
}

func refuseUnlessItReads(c command.Caller, effect catalog.Effect, what string) error {
	if !c.OnlyReads || effect == catalog.EffectRead {
		return nil
	}
	return &command.Refusal{Code: codeActs, Message: fmt.Sprintf("attn_record runs only what reads here, and %s has effect %s", what, effect), Fix: "Call it in a script for attn_do."}
}

func (run *scriptRun) command(name string, args json.RawMessage) script.Answer {
	tool := run.tool.offered.tools[name]
	args = tool.input.WholeNumbersAsText(args)
	caller := run.call.caller
	if run.homeRunsOnlyReads(tool) {
		tool.def.Effect, caller.OnlyReads = catalog.EffectRead, true
	}
	if refusal := run.atLimit(tool.changes()); refusal != nil {
		run.d.logAgentRefusal(run.call, name, refusal)
		return refusedAnswer(name, refusal)
	}
	run.ran++
	refusal := run.refuses(tool, args)
	var result any
	var shownOnce bool
	if refusal == nil && run.tool.external && name == "skill" {
		result, refusal = run.d.runExternalSkillJSON(args)
	} else if refusal == nil {
		result, shownOnce, refusal = run.runWhileLive(caller, tool, args)
		if refusal != nil && tool.changes() && mayHaveTakenEffect(refusal) {
			run.record(ledgerCall(name, args) + " -> " + refusal.Code + ": it may have taken effect")
		}
	}
	run.d.logAgentCommand(run.call, tool.logged(args), refusal)
	if refusal != nil {
		return refusedAnswer(name, refusal)
	}
	answer := scriptAnswer(tool, result)
	shown := answer.Text + answer.JSON
	if tool.changes() {
		line := ledgerCall(name, args)
		if !tool.receipt.Whole() {
			line += " -> " + ledgerValue(json.RawMessage(tool.json(tool.answer(result))), ledgerReceiptChars)
			shown = ""
		}
		run.record(line)
	}
	if shownOnce {
		run.readOnce = append(run.readOnce, readOnce{call: ledgerCall(name, args), result: tool.json(result)})
	}
	if tool.def.Picture != "" {
		run.show(tool, result)
	}
	if shown != "" && shown != "{}" {
		run.results = append(run.results, shown)
	}
	return answer
}

func refusedAnswer(name string, refusal *command.Refusal) script.Answer {
	return script.Answer{Refusal: &script.Refusal{Code: refusal.Code, Message: toolCatalog().ToolText(refusal.Message), Fix: toolCatalog().ToolText(refusal.Fix), Command: name}}
}

func (run *scriptRun) record(line string) {
	run.ledger = append(run.ledger, line)
	run.ledgerChars += utf8.RuneCountInString(line) + 1
}

func (run *scriptRun) search(raw json.RawMessage) script.Answer {
	if refusal := run.atLimit(false); refusal != nil {
		return refusedAnswer("search", refusal)
	}
	run.ran++
	opts, refusal := parseSearchOptions(raw)
	run.d.logAgentCommand(run.call, "search "+ledgerValue(raw, loggedReadChars), refusal)
	if refusal != nil {
		return refusedAnswer("search", refusal)
	}
	result := run.tool.offered.search.Search(opts)
	if run.tool.most != catalog.EffectAct {
		for i := range result.Items {
			item := &result.Items[i]
			if effectRank(item.Effect) <= effectRank(run.tool.most) {
				continue
			}
			item.Note = "acts; call this command in attn_do"
			if item.Effect == catalog.EffectRecord {
				item.Note = "changes state; call this command in attn_do"
			}
			if run.homeRunsOnlyReads(run.tool.offered.tools[item.Name]) {
				item.Note = "what it runs decides: one that reads runs here, any other in attn_do"
			}
		}
	}
	encoded := encodeToolJSON("search", result)
	run.results = append(run.results, encoded)
	return script.Answer{JSON: encoded}
}

func parseSearchOptions(raw json.RawMessage) (catalog.SearchOptions, *command.Refusal) {
	var in struct {
		Query  *string `json:"query"`
		Family *string `json:"family"`
		Limit  *int    `json:"limit"`
		Offset *int    `json:"offset"`
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&in); err != nil {
		return catalog.SearchOptions{}, searchUsageRefusal(err.Error())
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return catalog.SearchOptions{}, searchUsageRefusal("search takes one options object")
	}
	if in.Limit != nil && *in.Limit < 1 {
		return catalog.SearchOptions{}, searchUsageRefusal("limit must be at least 1")
	}
	if in.Offset != nil && *in.Offset < 0 {
		return catalog.SearchOptions{}, searchUsageRefusal("offset must be at least 0")
	}
	var opts catalog.SearchOptions
	if in.Query != nil {
		opts.Query = *in.Query
	}
	if in.Family != nil {
		opts.Family = *in.Family
	}
	if in.Limit != nil {
		opts.Limit = *in.Limit
	}
	if in.Offset != nil {
		opts.Offset = *in.Offset
	}
	return opts, nil
}

func searchUsageRefusal(message string) *command.Refusal {
	return &command.Refusal{
		Code:      command.CodeUsage,
		Message:   message,
		Fix:       `Call search with a query string or {query?, family?, limit?, offset?}.`,
		Arguments: true,
	}
}

func (run *scriptRun) atLimit(changes bool) *command.Refusal {
	if run.ran == scriptCommandLimit {
		run.limit, run.limitStops = fmt.Sprintf("one call runs at most %d commands", scriptCommandLimit), "no command after the limit ran"
		return &command.Refusal{Code: codeCommandLimit, Message: run.limit, Fix: "Run the rest in another call."}
	}
	if changes && run.ledgerChars > scriptLedgerChars {
		run.limit, run.limitStops = fmt.Sprintf("one call's answer shows at most %d characters of changes", scriptLedgerChars), "attn refused each change after the limit"
		return &command.Refusal{Code: codeChangeLimit, Message: run.limit, Fix: "Run the rest in another call."}
	}
	if run.working.Err() != nil {
		return &command.Refusal{Code: codeCallLimit, Message: errScriptCallLimit.Error() + ", and they have passed", Fix: "Run the rest in another call."}
	}
	return nil
}

func (run *scriptRun) refuses(tool agentTool, args json.RawMessage) *command.Refusal {
	if (run.tool.external || run.call.caller.Principal == command.PrincipalClient) && !tool.def.External {
		return command.Refuse("not_allowed", "%q is not available to external clients", tool.def.Name)
	}
	if effectRank(tool.def.Effect) > effectRank(run.tool.most) {
		if run.tool.most == catalog.EffectRead {
			return &command.Refusal{Code: codeActs, Message: run.tool.name + " runs commands that only read, and " + tool.def.Name + " changes state", Fix: "Call it in a script for attn_do."}
		}
		return &command.Refusal{Code: codeActs, Message: run.tool.name + " runs commands that read or record, and " + tool.def.Name + " acts", Fix: "Call it in a script for attn_do."}
	}
	return tool.withRules(checkArguments(tool.def.Name, args, tool.input))
}

func (run *scriptRun) runWhileLive(caller command.Caller, tool agentTool, args json.RawMessage) (any, bool, *command.Refusal) {
	if run.call.live == nil {
		return run.runInTime(caller, tool, args)
	}
	if !run.call.live() {
		return nil, false, command.Refuse("not_allowed", "the user revoked this client or turned external MCP off")
	}
	result, shownOnce, refusal := run.runInTime(caller, tool, args)
	if !run.call.live() {
		return nil, false, command.Refuse(codeClientGone, "the user revoked this client or turned external MCP off while %s ran", tool.def.Name)
	}
	return result, shownOnce, refusal
}

func (run *scriptRun) runInTime(caller command.Caller, tool agentTool, args json.RawMessage) (any, bool, *command.Refusal) {
	type outcome struct {
		result    any
		shownOnce bool
		refusal   *command.Refusal
	}
	answered := make(chan outcome)
	var after func()
	running := run.d.life.Go("agent command "+tool.def.Name, func() {
		result, refusal := run.d.runAgentCommand(run.working, caller, tool.def.Command, args)
		var shownOnce bool
		if then, ok := result.(command.Then); ok {
			result, after, shownOnce = then.Result, then.After, then.ShownOnce
		}
		select {
		case answered <- outcome{result, shownOnce, refusal}:
		case <-run.whole.Done():
			if after != nil {
				after()
			}
		}
	})
	if !running {
		return nil, false, &command.Refusal{Code: "stopping", Message: "attn's daemon is stopping", Fix: "Call it again once the daemon is back."}
	}
	select {
	case got := <-answered:
		if after != nil {
			run.call.after = append(run.call.after, after)
		}
		if got.refusal != nil && run.working.Err() != nil {
			return nil, false, run.cutOff(tool)
		}
		return got.result, got.shownOnce, tool.withRules(got.refusal)
	case <-run.whole.Done():
		return nil, false, run.cutOff(tool)
	}
}

func (run *scriptRun) cutOff(tool agentTool) *command.Refusal {
	fix := "It may have taken effect. Read what it changes before you call it again."
	if !tool.changes() {
		fix = "It changed nothing. Run it again in another call."
	}
	return &command.Refusal{Code: codeCallLimit, Message: errScriptCallLimit.Error() + ", and " + tool.def.Name + " had not ended", Fix: fix}
}

func mayHaveTakenEffect(refusal *command.Refusal) bool {
	return refusal.Code == codeCallLimit || refusal.Code == codeClientGone || refusal.Code == codeHomeLost || refusal.Code == command.CodeRunUnknown
}

func scriptAnswer(tool agentTool, result any) script.Answer {
	switch text := result.(type) {
	case command.Teaching:
		return script.Answer{Text: toolCatalog().TeachingToolText(string(text))}
	case string:
		return script.Answer{Text: text}
	}
	return script.Answer{JSON: tool.json(result)}
}

func (run *scriptRun) result(out script.Output) mcpserver.Result {
	body := out.Logs
	switch {
	case out.Has:
		body = append(body, out.Returned)
	case len(out.Logs) == 0 && out.Failed == "":
		body = run.results
	}
	said, saidShortened := plainBackticks(strings.Join(body, "\n"))
	threw, threwShortened := plainBackticks(out.Failed)
	failed := run.failure(out) != ""
	fence := fenceFor(said + threw)
	room := script.ResultText - 2*len(fence) - len("\n")*3 - len("\n\n")*2 - leftOutNoticeChars
	attnSays := run.attnLines(out, failed, run.unshownReads(said))
	if utf8.RuneCountInString(joinParts([]string{said, threw}, "\n\n"))+out.Dropped > room-utf8.RuneCountInString(attnSays) {
		attnSays = run.attnLines(out, failed, run.unshownReads(""))
	}
	readsRoom := room - utf8.RuneCountInString(run.attnLines(out, failed, "")) - len("\n\n") - len("…")
	if utf8.RuneCountInString(attnSays) > room {
		attnSays = run.attnLines(out, failed, cutEnd(run.shortReads(), max(0, readsRoom)))
	}
	output, leftOut := fitScriptText(said, threw, out.Dropped, saidShortened+threwShortened, room-utf8.RuneCountInString(attnSays))
	var scriptSays string
	if output != "" {
		scriptSays = fence + "\n" + output + "\n" + fence
	}
	text := joinParts([]string{joinParts([]string{scriptSays, leftOut}, "\n"), attnSays}, "\n\n")
	if text == "" {
		text = "The script ran and returned nothing."
	}
	return mcpserver.Result{IsError: failed, Content: append([]mcpserver.Content{mcpserver.Text(text)}, run.pictures...)}
}

func (run *scriptRun) show(tool agentTool, result any) {
	if run.call.caller.Session == "" {
		return
	}
	if !run.d.sessionAdapter(run.call.caller.Session).Facts().ToolImages {
		return
	}
	if len(run.pictures) == scriptPictureLimit {
		run.unshown++
		return
	}
	var fields map[string]any
	_ = json.Unmarshal([]byte(tool.json(result)), &fields)
	path, _ := fields[tool.def.Picture].(string)
	picture, err := os.ReadFile(path)
	if err != nil {
		run.d.logf("agent tools: %s by %s (session %s): its picture: %v", tool.def.Name, run.call.who, run.call.caller.Session, err)
		return
	}
	run.pictures = append(run.pictures, mcpserver.Image(picture, http.DetectContentType(picture)))
}

func (run *scriptRun) attnLines(out script.Output, failed bool, reads string) string {
	var lines []string
	if failed {
		lines = append(lines, run.limitPassed(out), run.whatStands(out))
	}
	return joinParts(append(lines, reads, run.unshownText(), run.ledgerText()), "\n\n")
}

func (run *scriptRun) unshownText() string {
	if run.unshown == 0 {
		return ""
	}
	return fmt.Sprintf("attn shows the first %d pictures of a call; read the other %d from their files.", scriptPictureLimit, run.unshown)
}

func (run *scriptRun) failure(out script.Output) string {
	return joinParts([]string{out.Failed, run.limitPassed(out)}, "\n")
}

func (run *scriptRun) limitPassed(out script.Output) string {
	if run.limit == "" || strings.Contains(out.Failed, run.limit) {
		return ""
	}
	return "The call reached a limit: " + run.limit + ". The script went on, and " + run.limitStops + "."
}

const longestFence = 16 // The longest run of backticks in the repository's markdown and catalog is 4.

var backtickRun = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile("`(?:[\\p{Cf}\\p{Mn}]*`)*") })

func plainBackticks(text string) (string, int) {
	shortened := 0
	plain := backtickRun().ReplaceAllStringFunc(text, func(run string) string {
		if strings.Count(run, "`") < longestFence {
			return run
		}
		shortened += utf8.RuneCountInString(run) - (longestFence - 1)
		return strings.Repeat("`", longestFence-1)
	})
	return plain, shortened
}

func fenceFor(text string) string {
	longest := 0
	for _, run := range backtickRun().FindAllString(text, -1) {
		longest = max(longest, strings.Count(run, "`"))
	}
	return strings.Repeat("`", max(3, longest+1))
}

func joinParts(parts []string, separator string) string {
	var kept []string
	for _, part := range parts {
		if part != "" {
			kept = append(kept, part)
		}
	}
	return strings.Join(kept, separator)
}

func (run *scriptRun) whatStands(out script.Output) string {
	stands := "Nothing changed."
	switch {
	case len(run.ledger) > 0:
		stands = "The changes below stand, so do not run the script again."
	case len(run.readOnce) > 0:
		stands = "Nothing changed, but what the script read is marked read now."
	}
	if out.Line > 0 {
		return fmt.Sprintf("Nothing after line %d ran. %s", out.Line, stands)
	}
	return stands
}

func (run *scriptRun) unshownReads(said string) string {
	var lines []string
	for _, read := range run.readOnce {
		if !readShown(said, read.result) {
			lines = append(lines, read.call+" -> "+read.result)
		}
	}
	if len(lines) == 0 {
		return ""
	}
	return "marked read:\n" + strings.Join(lines, "\n")
}

func readShown(said, result string) bool {
	if strings.Contains(said, result) {
		return true
	}
	contents := inboxContents(result)
	if said == "" || len(contents) == 0 {
		return false
	}
	for _, content := range contents {
		escaped, _ := json.Marshal(content)
		distinct := len(content) >= distinctContentChars
		if !distinct || !strings.Contains(said, content) && !strings.Contains(said, strings.Trim(string(escaped), "\"")) {
			return false
		}
	}
	return true
}

// Of 1,293 inbox items agents read on oma in a week, 45 were empty and one other was under 80 characters; the rest ran from 95 to the median of 341.
const distinctContentChars = 80

func inboxContents(result string) []string {
	var batch protocol.AgentInboxBatchResult
	_ = json.Unmarshal([]byte(result), &batch)
	var contents []string
	for _, item := range batch.Items {
		contents = append(contents, item.Content)
	}
	if batch.Item != nil {
		contents = append(contents, batch.Item.Content)
	}
	if batch.Message != nil {
		contents = append(contents, batch.Message.Content)
	}
	if batch.Text != nil {
		contents = append(contents, *batch.Text)
	}
	return contents
}

func (run *scriptRun) shortReads() string {
	if len(run.readOnce) == 0 {
		return ""
	}
	ids := []string{"marked read; agent_inbox({message: id}) reads one message whole:"}
	said := []string{"what they hold, with long text cut:"}
	for _, read := range run.readOnce {
		ids = append(ids, read.call+" -> "+strings.Join(inboxItemIDs(read.result), ", "))
		said = append(said, read.call+" -> "+ledgerValue(json.RawMessage(read.result), math.MaxInt))
	}
	return strings.Join(ids, "\n") + "\n\n" + strings.Join(said, "\n")
}

func inboxItemIDs(result string) []string {
	var batch protocol.AgentInboxBatchResult
	_ = json.Unmarshal([]byte(result), &batch)
	var ids []string
	for _, item := range batch.Items {
		ids = append(ids, item.ItemID)
	}
	if batch.Item != nil {
		ids = append(ids, batch.Item.ItemID)
	}
	if batch.Message != nil {
		ids = append(ids, batch.Message.MessageID)
	}
	return ids
}

func (run *scriptRun) ledgerText() string {
	if len(run.ledger) == 0 {
		return ""
	}
	return "changed:\n" + strings.Join(run.ledger, "\n")
}

const (
	leftOutNotice    = "attn left out %d of %d characters the script returned, logged or threw. Return only the parts you need."
	shortenedRunNote = " attn shortens each run of backticks to %d."
)

var leftOutNoticeChars = len(fmt.Sprintf(leftOutNotice+shortenedRunNote, math.MaxInt, math.MaxInt, longestFence))

func fitScriptText(said, threw string, dropped, shortened, limit int) (string, string) {
	saidChars, threwChars := utf8.RuneCountInString(said), utf8.RuneCountInString(threw)
	total := saidChars + threwChars + dropped + shortened
	output := joinParts([]string{said, threw}, "\n\n")
	keptSaid, keptThrew := saidChars, threwChars
	if utf8.RuneCountInString(output)+dropped > limit {
		keptThrew = min(threwChars, max(0, limit))
		keptSaid = min(saidChars, max(0, limit-keptThrew-len("\n\n")))
		output = joinParts([]string{string([]rune(said)[:keptSaid]), string([]rune(threw)[:keptThrew])}, "\n\n")
	}
	leftOut := total - keptSaid - keptThrew
	if leftOut == 0 {
		return output, ""
	}
	notice := fmt.Sprintf(leftOutNotice, leftOut, total)
	if shortened > 0 {
		notice += fmt.Sprintf(shortenedRunNote, longestFence-1)
	}
	return output, notice
}

func ledgerCall(name string, args json.RawMessage) string {
	return name + " " + ledgerValue(args, ledgerArgsChars)
}

func ledgerValue(raw json.RawMessage, limit int) string {
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	var out strings.Builder
	writeLedgerValue(&out, decoder)
	return cutEnd(out.String(), limit)
}

func writeLedgerValue(out *strings.Builder, decoder *json.Decoder) {
	token, err := decoder.Token()
	if err != nil {
		return
	}
	switch value := token.(type) {
	case json.Delim:
		out.WriteString(value.String())
		for item := 0; decoder.More(); item++ {
			if item > 0 {
				out.WriteString(", ")
			}
			if value == '{' {
				key, _ := decoder.Token()
				out.WriteString(ledgerKey(key.(string)) + ": ")
			}
			writeLedgerValue(out, decoder)
		}
		closing, _ := decoder.Token()
		fmt.Fprint(out, closing)
	case string:
		out.WriteString(quoted(cutEnd(value, ledgerStringChars)))
	default:
		written, _ := json.Marshal(value)
		out.Write(written)
	}
}

var identifier = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[A-Za-z_$][A-Za-z0-9_$]*$`) })

func ledgerKey(key string) string {
	if identifier().MatchString(key) {
		return key
	}
	return quoted(key)
}

func quoted(text string) string {
	var out strings.Builder
	encoder := json.NewEncoder(&out)
	encoder.SetEscapeHTML(false)
	_ = encoder.Encode(text)
	return strings.TrimSuffix(out.String(), "\n")
}

func cutEnd(text string, limit int) string {
	if utf8.RuneCountInString(text) <= limit {
		return text
	}
	return string([]rune(text)[:limit]) + "…"
}

func (d *Daemon) commandRules(name string) (string, bool) {
	return d.offeredTools().rules(name)
}

func (offered *offeredTools) rules(name string) (string, bool) {
	name = strings.TrimPrefix(strings.NewReplacer(" ", "_", "-", "_").Replace(name), "attn_")
	var parts, family []string
	for _, offeredName := range offered.commandNames {
		def := offered.tools[offeredName].def
		if def.Name == name {
			parts = append(parts, def.rules()+"\n\n"+def.Description)
		}
		if strings.HasPrefix(def.Name, name+"_") {
			family = append(family, def.Signature+": "+def.Title)
		}
	}
	if len(family) > 0 {
		parts = append(parts, strings.Join(family, "\n"))
	}
	return strings.Join(parts, "\n\n"), len(parts) > 0
}

func (def agentToolDefinition) rules() string {
	lines := []string{def.Signature}
	for _, arg := range def.searchArgs() {
		line := "- " + arg.Name + ": " + arg.Type
		if len(arg.Values) > 0 {
			line += ", one of " + strings.Join(arg.Values, ", ")
		}
		if arg.Doc != "" {
			line += ". " + arg.Doc
		}
		lines = append(lines, line)
	}
	return strings.Join(lines, "\n")
}

func (tool agentTool) withRules(refusal *command.Refusal) *command.Refusal {
	if refusal == nil || refusal.Code != command.CodeUsage {
		return refusal
	}
	explained := *refusal
	explained.Fix = strings.TrimSpace(refusal.Fix + "\n" + tool.def.rules())
	return &explained
}

func (tool agentTool) changes() bool { return tool.def.Effect != catalog.EffectRead }
