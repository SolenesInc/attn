package rustvalues

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"math/rand/v2"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"testing/fstest"
	"time"

	"github.com/victorarias/attn/internal/activity"
	"github.com/victorarias/attn/internal/classifier"
	"github.com/victorarias/attn/internal/hooks"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/transcript"
)

const transcriptValues = "../../rust/attn-transcript/testdata/values.json"

type asker func(name string, answer func(string) string, questions ...string)

func TestTheRustDaemonsTranscriptsAnswerAsGos(t *testing.T) {
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}
	askCosts(ask)
	askCatalogs(ask)
	askLines(ask)
	askTranscripts(t, ask)
	askActivity(ask)
	askClassifier(ask)
	askHooks(ask)
	askHomes(t, ask)
	matches(t, transcriptValues, values)
}

func pick[T any](choices ...T) func(*rand.Rand) T {
	return func(dice *rand.Rand) T { return choices[dice.IntN(len(choices))] }
}

func askCosts(ask asker) {
	usages := []string{
		"{}",
		`{"input_tokens":5,"output_tokens":7,"cache_read_input_tokens":11,"cache_write_5m_input_tokens":13,"cache_write_1h_input_tokens":17,"unclassified_cache_write_tokens":19,"reported_cost_usd":0.25}`,
		`{"input_tokens":1}`, `{"input_tokens":-1}`, `{"input_tokens":9223372036854775807}`, `{"reported_cost_usd":0.1}`, `{"reported_cost_usd":-1}`, `{"reported_cost_usd":1.5e308}`,
	}
	var pairs []string
	for _, a := range usages {
		for _, b := range usages {
			pairs = append(pairs, a+"|"+b)
		}
	}
	ask("sessioncost.usage", func(question string) string {
		first, second := two(question)
		a, b := read[sessioncost.Usage](first), read[sessioncost.Usage](second)
		return fmt.Sprint(jsonOf(a.Add(b)), jsonOf(a.Subtract(b)), a.HasUsage())
	}, pairs...)

	keys := []string{"", "m", "|", "guardian|m", " guardian | m |fast", "agent|m|long-context", "m|long-context|fast", "m|fast|long-context", "a|b|c", "|m", "|fast"}
	ask("sessioncost.key", func(question string) string {
		var key sessioncost.LedgerKey
		err := key.UnmarshalText([]byte(question))
		text, _ := key.MarshalText()
		return or(fmt.Sprintf("%q %q %t %t %s", key.Model, key.Purpose, key.LongContext, key.FastMode, text), err)
	}, keys...)

	models := []string{"claude-fable-5-2", "claude-opus-5-6", "claude-opus-4-6", "claude-sonnet-5-6", "claude-haiku-4-5", "gpt-5.5", "gpt-5-codex", "gpt-5.3-codex", "gpt-6.3-astra", "gpt-6-luna", "codex-auto-review", "unknown", ""}
	const spent = `{"input_tokens":1234567,"output_tokens":89012,"cache_read_input_tokens":3456789,"cache_write_5m_input_tokens":12345,"cache_write_1h_input_tokens":678}`
	const rates = `{"input_usd_per_mtok":1.5,"output_usd_per_mtok":2,"cache_read_usd_per_mtok":0.1,"cache_write_5m_usd_per_mtok":3,"cache_write_1h_usd_per_mtok":4}`
	type summed struct {
		Ledger   sessioncost.Ledger
		Settings map[string]string
	}
	var ledgers []string
	for _, model := range models {
		for _, tier := range []string{"", "|long-context", "|fast", "|long-context|fast"} {
			ledgers = append(ledgers, fmt.Sprintf(`{"Ledger":{"agent|%s%s":%s}}`, model, tier, spent))
		}
		ledgers = append(ledgers,
			fmt.Sprintf(`{"Ledger":{"%s":%s},"Settings":{"session_cost.price.%s":%q}}`, model, spent, model, rates),
			fmt.Sprintf(`{"Ledger":{"%s":%s},"Settings":{"session_cost.price.%s":"{}"}}`, model, spent, model),
			fmt.Sprintf(`{"Ledger":{"%s":{"input_tokens":10,"unclassified_cache_write_tokens":5}}}`, model),
			fmt.Sprintf(`{"Ledger":{"%s|fast":{"input_tokens":10,"reported_cost_usd":0.5}}}`, model),
			fmt.Sprintf(`{"Ledger":{"%s":{"unclassified_cache_write_tokens":5,"reported_cost_usd":0.5}}}`, model))
	}
	ledgers = append(ledgers,
		"{}", `{"Ledger":{"m":{}}}`, `{"Ledger":{"m":{"input_tokens":-1}}}`, `{"Ledger":{"m":{"reported_cost_usd":0.5}}}`,
		`{"Ledger":{"m":{"input_tokens":9223372036854775807,"output_tokens":1}}}`,
		`{"Ledger":{"claude-opus-5-6":{"input_tokens":9223372036854775807},"unknown":{"input_tokens":1}}}`,
		`{"Ledger":{"a":{"input_tokens":1,"reported_cost_usd":1.5e308},"b":{"input_tokens":1,"reported_cost_usd":1.5e308}}}`,
		`{"Ledger":{"guardian|codex-auto-review":`+spent+`,"gpt-6.3-astra":`+spent+`,"gpt-6.3-astra|fast":`+spent+`,"claude-opus-5-6":`+spent+`}}`,
		`{"Ledger":{"guardian|codex-auto-review":`+spent+`},"Settings":{"session_cost.billed_as.codex-auto-review":" gpt-5.5 "}}`,
		`{"Ledger":{"guardian|codex-auto-review|long-context":`+spent+`},"Settings":{"session_cost.billed_as.codex-auto-review":"gpt-5.5","session_cost.price.gpt-5.5":`+jsonOf(rates)+`}}`,
		`{"Ledger":{"codex-auto-review":`+spent+`},"Settings":{"session_cost.billed_as.codex-auto-review":"unknown","session_cost.price.x":" "}}`)
	// Twelve digits of a cost, because Go rounds a product and its sum once on arm64 and twice on amd64.
	ask("sessioncost.summary", func(question string) string {
		of := read[summed](question)
		dollars := func(usd *float64) string {
			if usd == nil {
				return "null"
			}
			rounded, _ := strconv.ParseFloat(strconv.FormatFloat(*usd, 'e', 11, 64), 64)
			return jsonOf(rounded)
		}
		summary := sessioncost.Summarize(of.Ledger, of.Settings)
		usd, known, hasUsage := sessioncost.Price(of.Ledger, of.Settings)
		lines := []string{fmt.Sprintf("%d %s %t %t %t; %s %t %t", summary.TotalTokens, dollars(summary.CostUSD), summary.HasUnpricedUsage, summary.HasUsage, summary.Valid, dollars(&usd), known, hasUsage)}
		for _, row := range summary.Models {
			lines = append(lines, fmt.Sprintf("%q %s %s %d %s %q", row.Model, row.Purpose, jsonOf(row.Usage), row.TotalTokens, dollars(row.CostUSD), row.UnpricedReason))
		}
		return strings.Join(lines, "\n")
	}, ledgers...)

	var requests []string
	for _, model := range models {
		for _, tokens := range []int{1, 128_000, 200_001, 272_000, 272_001, 1_000_000} {
			requests = append(requests, fmt.Sprintf(`%s|{"input_tokens":%d,"output_tokens":999999}`, model, tokens), fmt.Sprintf(`%s|{"cache_read_input_tokens":%d}`, model, tokens))
		}
	}
	ask("sessioncost.request_key", func(question string) string {
		model, usage := two(question)
		text, err := sessioncost.RequestLedgerKey(model, "", read[sessioncost.Usage](usage)).MarshalText()
		return or(string(text), err)
	}, requests...)

	ask("sessioncost.overrides", func(question string) string {
		overrides, err := sessioncost.ParseOverrides(read[map[string]string](question))
		return or(jsonOf(overrides), err)
	}, "{}", `{"session_cost.price.m":`+jsonOf(rates)+`,"other":"x"}`, `{"session_cost.price. ":"x"}`, `{"session_cost.price.m":" "}`, `{"session_cost.price.m":"null"}`,
		`{"session_cost.price.m":"{\"input_usd_per_mtok\":1}"}`, `{"session_cost.price.m":`+jsonOf(strings.Replace(rates, "1.5", "-1.5", 1))+`}`)
	ask("sessioncost.billed_as", func(question string) string {
		key, value := two(question)
		return or("ok", sessioncost.ValidateBilledAs(key, value))
	}, "session_cost.billed_as.codex-auto-review|", "session_cost.billed_as.codex-auto-review| gpt-5.5 ", "session_cost.billed_as.codex-auto-review|nope", "session_cost.billed_as.x|gpt-5.5", "codex-auto-review|gpt-5.5")

	checkpoint := `{"initialized":true,"sources":{"/a":{"root":true,"initialized":true,"cursor":"v1:x","ledger":{"gpt-6.3-astra|long-context":{"input_tokens":5},"guardian|codex-auto-review":{"input_tokens":50}},"observations":{"k":{"observation_id":"k","model":"m","fast_mode":true,"usage":{"input_tokens":1,"reported_cost_usd":1e-7}}},"finalized":["x"]},"/b":{"usage_unavailable":true,"measurement_incomplete":true,"ledger":{"claude-opus-5-6":{"output_tokens":500},"gpt-6.3-astra|long-context":{"input_tokens":2}}}}}`
	ask("sessioncost.checkpoint", func(question string) string {
		state := read[sessioncost.Checkpoint](question)
		totals := state.SourceTotals()
		usage := state.Usage()
		return strings.Join([]string{jsonOf(state), jsonOf(totals), jsonOf(sessioncost.FromSourceTotals(state.Initialized, totals)), fmt.Sprint(usage.UsageUnavailable, usage.MeasurementIncomplete, jsonOf(usage.Ledger)), state.MainLoopModel()}, "\n")
	}, "{}", "null", `{"sources":null}`, `{"sources":{"b":{"root":true,"ledger":null,"cursor":null,"finalized":null,"observations":{"k":null}}}}`, checkpoint, `{"sources":{"/a":{"root":true,"ledger":{"b":{"input_tokens":5},"a":{"input_tokens":5}}}}}`, `{"sources":{"/a":{"root":true,"ledger":{"b":{"input_tokens":-5}}}}}`)
	ask("sessioncost.since", func(question string) string {
		now, earlier := two(question)
		spent, ok := read[sessioncost.Ledger](now).Since(read[sessioncost.Ledger](earlier))
		return fmt.Sprint(len(spent), jsonOf(spent), ok)
	}, "{}|{}", `{"m":{"input_tokens":5}}|{}`, `{"m":{"input_tokens":5}}|{"m":{"input_tokens":5}}`, `{"m":{"input_tokens":5},"n":{"output_tokens":2}}|{"m":{"input_tokens":3}}`, `{"m":{"input_tokens":1}}|{"m":{"input_tokens":2}}`, `{}|{"m":{"input_tokens":2}}`)
	refused := func(question string) string {
		var state sessioncost.Checkpoint
		return fmt.Sprint(json.Unmarshal([]byte(question), &state) != nil)
	}
	ask("sessioncost.refused", refused, "[true]", `{"sources":[]}`, `{"sources":{"a":[true]}}`, `{"sources":{"a":{"ledger":{"m":[1]}}}}`, `{"sources":{"a":{"ledger":["m"]}}}`)
	ask("sessioncost.ledger", func(question string) string { return jsonOf(read[sessioncost.Ledger](question)) }, `{"agent|m":{"input_tokens":1},"m":{"input_tokens":2}}`, `{"m":{"input_tokens":null}}`, `{"m":null}`)
	ask("sessioncost.record", func(question string) string {
		ledger := sessioncost.Ledger{}
		var added []bool
		for _, usage := range strings.Split(question, "|") {
			added = append(added, ledger.Add(sessioncost.LedgerKey{Model: " m "}, read[sessioncost.Usage](usage)))
		}
		return fmt.Sprint(added, jsonOf(ledger))
	}, "{}", `{"input_tokens":1}|{"input_tokens":2}`, `{"input_tokens":-1}`, `{"input_tokens":9223372036854775807}|{"input_tokens":1}`, `{"reported_cost_usd":1}`)
}

func askCatalogs(ask asker) {
	type given struct {
		Files      map[string]string
		Recipients []prompts.Recipient
		Values     prompts.Values
	}
	const files = `"Files":{"a.md":"Hello {{name}}.\n","b.md":"Bye.\n\n","split.md":" system \n{{USER}}\n{{VALUE}}\n","logic.md":"{{if .x}}\n","twice.md":"{{name}} {{name}}\n","verb.md":"{{raw}}\n"}`
	event := func(body, values string) string {
		return `{` + files + `,"Recipients":[{"id":"r","description":"","events":[{"id":"e","delivery":"d","description":"","body":` + body + `}]}],"Values":` + values + `}`
	}
	const text = `{"name":"name","kind":"text","description":""}`
	const trimmed = `{"name":"name","kind":"text","description":"","trim_space":true}`
	const flag = `{"name":"on","kind":"flag","description":""}`
	bound := func(field string) string {
		return `{"kind":"text","id":"a","source":"a.md","bindings":[{"name":"name","node":{"kind":"input","field":` + field + `}}]}`
	}
	const bye = `{"kind":"text","id":"b","source":"b.md"}`
	choose := func(test, field, yes, no string) string {
		return `{"kind":"choose","condition":{"field":` + field + `,"test":"` + test + `"},"children":[` + yes + `,` + no + `]}`
	}
	part := func(index string) string {
		return `{"kind":"text","id":"s","source":"split.md","part":{"marker":"{{USER}}","index":` + index + `},"bindings":[{"name":"VALUE","node":{"kind":"input","field":` + text + `}}]}`
	}
	ask("prompts.catalog", func(question string) string {
		of := read[given](question)
		sources := fstest.MapFS{}
		for name, content := range of.Files {
			sources[name] = &fstest.MapFile{Data: []byte(content)}
		}
		catalog, err := prompts.New(sources, of.Recipients...)
		if err != nil {
			return "error: " + err.Error()
		}
		result, err := catalog.Render("r", "e", of.Values)
		return or(jsonOf(result), err)
	},
		event(bound(text), `{"name":" Ada {{name}} "}`), event(bound(trimmed), `{"name":" Ada "}`), event(bound(text), `{}`), event(bound(text), `{"nope":"x"}`), event(bye, `{}`),
		event(`{"kind":"compose","children":[`+choose("present", trimmed, bound(trimmed), bye)+`,{"kind":"when","condition":{"field":`+flag+`,"test":"enabled"},"children":[`+bye+`]}]}`, `{"name":" x ","on":"true"}`),
		event(`{"kind":"compose","children":[`+choose("present", trimmed, bound(trimmed), bye)+`,{"kind":"when","condition":{"field":`+flag+`,"test":"enabled"},"children":[`+bye+`]}]}`, `{"name":" "}`),
		event(choose("enabled", flag, bye, bye), `{"on":"yes"}`), event(choose("enabled", text, bye, bye), `{}`), event(choose("other", flag, bye, bye), `{}`), event(`{"kind":"when","condition":null,"children":[`+bye+`]}`, `{}`),
		event(`{"kind":"join","separator":"--","children":[`+bye+`,`+bound(text)+`]}`, `{"name":"N"}`), event(`{"kind":"trim","children":[`+part("0")+`]}`, `{}`), event(`{"kind":"trim","children":[`+part("1")+`]}`, `{"name":"{{USER}}"}`), event(part("2"), `{}`),
		event(`{"kind":"trim"}`, `{}`), event(`{"kind":"odd"}`, `{}`), event(`{"kind":"input"}`, `{}`), event(`{"kind":"input","quote":true,"field":`+text+`}`, `{"name":"a \"b\"\n"}`),
		event(`{"kind":"text","id":"a","source":"a.md"}`, `{}`), event(`{"kind":"text","id":"l","source":"logic.md"}`, `{}`), event(`{"kind":"text","id":"m","source":"missing.md"}`, `{}`), event(`{"kind":"text","source":"b.md"}`, `{}`),
		event(`{"kind":"text","id":"b","source":"b.md","bindings":[{"name":"x","node":`+bye+`}]}`, `{}`), event(`{"kind":"text","id":"b","source":"b.md","keep_final_newline":true}`, `{}`), event(`{"kind":"text","id":"v","source":"verb.md","verbatim":true}`, `{}`),
		event(`{"kind":"text","id":"v","source":"verb.md","verbatim":true,"bindings":[{"name":"raw","node":`+bye+`}]}`, `{}`), event(`{"kind":"compose","children":[{"kind":"text","id":"b","source":"b.md"},{"kind":"text","id":"b","source":"verb.md","verbatim":true}]}`, `{}`),
		event(`{"kind":"compose","children":[`+bound(text)+`,`+bound(trimmed)+`]}`, `{"name":"x"}`), event(`{"kind":"input","field":{"name":"name","kind":"number","description":""}}`, `{}`),
		event(`{"kind":"input","field":{"name":"name","kind":"text","description":"","from":"r/none"}}`, `{}`),
		`{"Recipients":[{"id":"r","description":"","events":[]},{"id":"r","description":"","events":[]}]}`, `{"Recipients":[{"id":"r","description":"","events":[]}]}`, `{}`)
	ask("prompts.placeholders", func(template string) string {
		literals, names := prompts.SplitPlaceholders(template)
		return jsonOf([][]string{append([]string{}, literals...), append([]string{}, names...)})
	}, "", "x", "{{a}}", "a {{b}} c {{d_1}}", "{{ a }}", "{{a", "}}{{a}}{{b}}", "{{{a}}}", "é{{A9}}é", "{{a-b}}")
	ask("prompts.cut", func(question string) string {
		text, limit := two(question)
		return prompts.CutAtRune(text, read[int](limit))
	}, "héllo|0", "héllo|1", "héllo|2", "héllo|3", "héllo|99", "日本|4", "日本|5", "日本|6", "|3")
}

func dated(at time.Time) string {
	if at.IsZero() {
		return "none"
	}
	return fmt.Sprint(at.UnixNano())
}

func claudeLines() []string {
	return []string{
		`{"type":"user","uuid":"u-1","version":"2.1.233","timestamp":"2026-07-19T10:00:00Z","message":{"role":"user","content":"Please deploy the thing with token=super-secret-value"}}`,
		`{"type":"user","timestamp":"2026-07-19T10:00:01.5Z","origin":{"kind":"human"},"message":{"role":"user","content":[{"type":"text","text":" Now fix the tests "},{"type":"text","text":" "},{"type":"text","text":"and lint"}]}}`,
		`{"type":"user","origin":{"kind":"task-notification"},"message":{"role":"user","content":"A task ended"}}`,
		`{"type":"user","origin":null,"message":{"role":"user","content":"Null origin"}}`,
		`{"type":"user","isCompactSummary":true,"message":{"role":"user","content":" The summary so far "}}`,
		`{"type":"assistant","uuid":" a-1 ","version":"2.1.354","timestamp":"2026-07-19T12:00:02+02:00","message":{"id":" msg_1 ","role":"assistant","model":" claude-opus-5-6 ","content":[{"type":"thinking","thinking":"Let me think"},{"type":"text","text":"I will run it"},{"type":"tool_use","id":"t-1","name":"Bash","input":{"command":"curl","api_key":"hidden","n":1.50,"big":12345678901234567890,"list":[1e3,null,true,"token: abc"],"<b>":"&"}}],"usage":{"input_tokens":10,"output_tokens":20,"cache_creation_input_tokens":30,"cache_read_input_tokens":40,"cache_creation":{"ephemeral_5m_input_tokens":5,"ephemeral_1h_input_tokens":6},"speed":"fast"}}}`,
		`{"type":"assistant","message":{"id":"msg_1","role":"assistant","model":"claude-opus-5-6","content":[{"type":"text","text":"Done.\n\n<!-- attn:state=idle -->"}],"usage":{"input_tokens":10,"output_tokens":25,"iterations":[{"input_tokens":3,"output_tokens":4,"cache_creation_input_tokens":2,"cache_creation":{"ephemeral_5m_input_tokens":9}},{"input_tokens":5}]}}}`,
		`{"type":"assistant","message":{"id":"msg_2","role":"assistant","content":[{"type":"text","text":"<!-- attn:state=waiting_input -->"}],"usage":{"input_tokens":-1}}}`,
		`{"type":"assistant","message":{"id":"msg_3","role":"assistant","content":"plain text answer é日本","usage":{"input_tokens":9223372036854775807,"iterations":[{"input_tokens":9223372036854775807},{"input_tokens":1}]}}}`,
		`{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t-1","is_error":true,"content":"{\"password\":\"x\",\"ok\":[1.0,2]}"},{"type":"tool_result","tool_use_id":"t-2","content":[{"type":"text","text":"Authorization: Bearer abc.def"}]},{"type":"tool_result","tool_use_id":"t-3","content":null},{"type":"tool_result","content":" 5 "}]}}`,
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"toolCall","id":"c","name":"token=abc","arguments":"not json password=hunter2"},{"type":"tool_use","input":{"a":1e999}}]}}`,
		`{"type":"system","subtype":"api_error","timestamp":" 2026-07-19T10:00:03Z ","error":"","message":{"content":[{"type":"text","text":"overloaded"}]}}`,
		`{"type":"system","subtype":"init","message":"hello"}`,
		`{"type":"result","is_error":true,"result":" ","error":" ","message":"it failed"}`,
		`{"type":"result","is_error":true,"result":"it broke","message":5}`,
		`{"type":"user","interruptedMessageId":"m","promptSource":"typed","timestamp":"2026-07-19T10:00:04Z","message":{"content":[{"type":"text","text":"hi"}]}}`,
		`{"type":"user","message":{"role":"user","content":[{"type":"text","text":" [Request interrupted by user for tool use] "}]}}`,
		`{"type":"user","origin":null,"message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}`,
		`{"type":"user","permissionMode":"plan","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}`,
		`{"type":"user","timestamp":"yesterday","message":{"role":"user","content":"[Request interrupted by user]"}}`,
		`{"type":"custom-title","customTitle":"  A \n title  "}`, `{"type":"custom-title","customTitle":" "}`, `{"type":"custom-title","customTitle":5}`,
		`{"type":"user.message","data":{"content":" from data "}}`, `{"type":"assistant.message","data":{"content":"answer in data"}}`,
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"half \ud83d and \ud83d\ude00 and «ff»"}]}}`,
		`{"type":"assistant","message":null}`, `{"type":"assistant","message":{"content":{"type":"text"}}}`, `{"type":"assistant","message":{"role":"assistant","content":[null,{"type":"text","text":"after null"}]}}`,
		`{"type":"assistant","message":["assistant","a list"]}`, `{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Too deep","input":` + strings.Repeat("[", 10_001) + `{"password":"hunter2"}` + strings.Repeat("]", 10_001) + `}]}}`,
		`{"type":"assistant","uuid":0,"message":{"content":"a number for an id"}}`, `["assistant",{"id":"m","usage":{"input_tokens":1}}]`,
		`{"type":"assistant","message":{"id":"m4","usage":[1,2,3]}}`, `{"type":"assistant","message":{"id":"m5","usage":[]}}`, `{"type":"assistant","message":{"id":"m6","usage":{"input_tokens":4,"iterations":[null]}}}`,
		`{"message":{"role":"assistant","content":"no type"}}`, `null`, `5`, `{`, `not json «ff»`, ``, `  `, `{"type":"assistant"} trailing`, `{"type":"user","message":{"role":"user","content":"\u003ckey\u003e -----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY----- kept"}}`,
	}
}

func codexLines() []string {
	usage := func(input, cached, written, output int) string {
		return fmt.Sprintf(`{"timestamp":"2026-07-19T10:00:09Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":%d,"cached_input_tokens":%d,"cache_write_input_tokens":%d,"output_tokens":%d}}}}`, input, cached, written, output)
	}
	return []string{
		`{"timestamp":"2026-07-19T10:00:00Z","type":"session_meta","payload":{"id":"native-id","cli_version":"0.147.0","source":"cli"}}`,
		`{"timestamp":"2026-07-19T10:00:01Z","type":"event_msg","payload":{"type":"user_message","message":" deploy with token=super-secret-value "}}`,
		`{"timestamp":"2026-07-19T10:00:02Z","type":"event_msg","payload":{"type":"agent_message","message":"checking now"}}`,
		`{"timestamp":"2026-07-19T10:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"checking now"}]}}`,
		`{"timestamp":"2026-07-19T10:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"something else"}]}}`,
		`{"timestamp":"2026-07-19T10:00:03Z","type":"response_item","payload":{"type":"custom_tool_call","name":"shell","call_id":"call-1","status":"FAILED","input":"{\"cmd\":\"curl\",\"api_key\":\"hidden-value\"}"}}`,
		`{"type":"response_item","payload":{"type":"function_call","name":"shell","call_id":"call-2","input":" ","arguments":"{\"cmd\":[\"ls\",1.0]}"}}`,
		`{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"call-1","output":[{"type":"input_text","text":"Authorization: Bearer abcdefghijklmnop"}]}}`,
		`{"type":"response_item","payload":{"type":"function_call_output","call_id":"call-2","output":"Process exited with code 2"}}`,
		`{"type":"response_item","payload":{"type":"function_call_output","call_id":"call-3","output":"{\"exit_code\": 0}"}}`,
		`{"type":"response_item","payload":{"type":"function_call_output","call_id":"call-4","error":"x","output":{"exit_code":12}}}`,
		`{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"unstamped"}]}}`,
		`{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"stamped"}],"internal_chat_message_metadata_passthrough":{"content_item_kinds":["other",null,"user.text"]}}}`,
		`{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"context"}],"internal_chat_message_metadata_passthrough":{"content_item_kinds":["context"]}}}`,
		`{"type":"response_item","payload":{"type":"some_error","error":"response failed"}}`,
		`{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"paginated user"}]}}}`,
		`{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"Other"},"error":"late error"}}`,
		`{"type":"event_msg","payload":{"type":"agent_reasoning","text":"thinking hard"}}`,
		`{"type":"event_msg","payload":{"type":"stream_error","message":"reconnecting","error":" "}}`,
		`{"type":"event_msg","timestamp":"2026-07-19T10:00:05Z","payload":{"type":"turn_aborted","reason":" interrupted ","turn_id":"turn-1"}}`,
		`{"type":"event_msg","payload":{"type":"turn_aborted","reason":""}}`, `{"type":"event_msg","payload":{"type":"turn_aborted","reason":"replaced"}}`,
		`{"type":"error","payload":{"message":"plain error"}}`, `{"type":"error","payload":{"message":"kept","error":{"code":1}}}`, `{"type":"error","payload":"x"}`, `{"type":"error"}`,
		`{"type":"turn_context","payload":{"model":" gpt-6.3-astra "}}`, `{"type":"turn_context","payload":{"model":"gpt-5.5"}}`, `{"type":"turn_context","payload":null}`, `{"type":"turn_context"}`,
		`{"type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":{"service_tier":"priority"}}}`, `{"type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":{"service_tier":null}}}`, `{"type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":null}}`,
		usage(100, 40, 10, 7), usage(100, 40, 10, 7), usage(10, 20, 0, 1), usage(5, 0, 0, -1), usage(8, 0, 0, 0),
		`{"type":"event_msg","payload":{"type":"token_count","info":null}}`, `{"type":"event_msg"}`, `{"type":"event_msg","payload":[]}`, `garbage`, ``,
		`{"type":"turn_context","payload":["a list"]}`, `{"type":"event_msg","payload":["agent_message","a list"]}`, `{"type":"event_msg","payload":{"type":"token_count","info":[[9,2,0,1]]}}`,
	}
}

func askLines(ask asker) {
	lines := append(claudeLines(), codexLines()...)
	aborted := func(abort transcript.TurnAbort, ok bool) string {
		return fmt.Sprintf("%q %q %t %s %t", abort.Reason, abort.Turn, abort.UserHalt, dated(abort.At), ok)
	}
	ask("transcript.line", func(question string) string {
		line := []byte(strings.TrimSpace(unmarked(question)))
		title, titled := transcript.ClaudeCustomTitle(line)
		return strings.Join([]string{transcript.ExtractAssistantContent(line), fmt.Sprintf("%q %t", title, titled), aborted(transcript.ClaudeTurnAborted(line)), aborted(transcript.CodexTurnAborted(line))}, "\n")
	}, lines...)

	texts := []string{
		"", "nothing", "Authorization: Bearer abc.def.ghi", "password=hunter2", "PASSWORD : 'a b' and \"secret\": \"x\"", "my_token=abc", "token = \"a b\", next", "api-key:x,y;z}", "access_token=1 auth-token=2 passwd=3 cookie: a=b; c", "private key: x", "private_key: x",
		"github_pat_abcdefghijklmnop end", "gho_" + strings.Repeat("a", 20), "gho_" + strings.Repeat("a", 19), "sk-" + strings.Repeat("a", 20) + ".", "AKIA" + strings.Repeat("A", 16), "xAKIA" + strings.Repeat("A", 16), "https://user:password@example.com/repo.git", "http://a:b:c@d", "éa token=ü", "étoken=x", "token\x0b=x", "token\xc2\xa0=x", "bearer\n\tabc",
		"-----BEGIN PRIVATE KEY-----\nprivate\n-----END PRIVATE KEY-----", "-----BEGIN PRIVATE KEY-----\nprivate",
	}
	ask("transcript.redact", transcript.RedactText, texts...)
	values := []string{
		"", " ", "null", " null ", "5", "1.0", "-0", "1e21", "1e20", "1e-7", "0.000001", "123456789012345678901234567890", "0.1", "1e999", "true", `"x"`, `"5.0"`, `"null"`, `"{\"a\":\"token=x\"}"`, `" [1, 2] "`, `"{broken"`, `"a <b> & \u2028"`,
		`{"b":1,"a":{"Auth-Token":{"x":1},"client_secret":5,"keys":["a"],"cookie":null,"my password":"x"}}`, `{"text":"password=x","nested":["bearer abc"]}`, "{", `"\ud800"`, `{"a":"\ud800\u0000"}`, `{"a":1,"a":2}`, "[]", "{}", `"\b\f\u007f"`,
	}
	for _, depth := range []int{200, 9_998, 10_001} {
		values = append(values, strings.Repeat("[", depth)+`{"password":"hunter2"}`+strings.Repeat("]", depth))
	}
	values = append(values, strings.Repeat(`{"a":`, 9_999)+`{"password":"hunter2"}`+strings.Repeat("}", 9_999))
	ask("transcript.render_json", func(raw string) string { return transcript.RenderJSON(json.RawMessage(raw)) }, values...)
}

func unmarked(text string) string { return strings.ReplaceAll(text, "«ff»", "\xff") }

func askTranscripts(t *testing.T, ask asker) {
	var recorded, made []string
	for _, name := range []string{"claude-2.1.233", "codex-0.147.0", "codex-service-tiers"} {
		content, err := os.ReadFile("../transcript/testdata/usage/" + name + ".jsonl")
		if err != nil {
			t.Fatal(err)
		}
		recorded = append(recorded, string(content))
	}
	claude, codex := strings.Join(claudeLines(), "\n"), strings.Join(codexLines(), "\n")
	recorded = append(recorded, "", "\n", "{}", claude+"\n", codex+"\n", claude, strings.ReplaceAll(codex, "\n", "\r\n"))
	dice := rand.New(rand.NewPCG(1, 2))
	for range 60 {
		lines := append(claudeLines(), claudeLines()...)
		if dice.IntN(2) == 0 {
			lines = append(codexLines(), codexLines()...)
		}
		dice.Shuffle(len(lines), func(a, b int) { lines[a], lines[b] = lines[b], lines[a] })
		var content strings.Builder
		content.WriteString(pick("", "", `{"type":"session_meta","payload":{"cli_version":"9"}}`+"\n")(dice))
		for _, line := range lines[:1+dice.IntN(9)] {
			content.WriteString(line + pick("\n", "\n", "\n", "\r\n", " \n")(dice))
		}
		content.WriteString(pick("", "", `{"type":"assistant","message":{"role":"assistant","content":"cut`, `{"type":"assistant","message":{"role":"assistant","content":"whole, no newline"}}`)(dice))
		made = append(made, content.String())
	}
	ask("transcript.follow", func(question string) string { return followGrowing(t, question) }, made[:20]...)
	report := func(question string) map[string]string {
		path := filepath.Join(t.TempDir(), "transcript.jsonl")
		if err := os.WriteFile(path, []byte(unmarked(question)), 0o600); err != nil {
			t.Fatal(err)
		}
		parts := map[string]string{"codex version": transcript.CodexVersion(path), "claude version": transcript.ClaudeVersion(path)}
		for name, format := range map[string]transcript.Format{"claude": transcript.FormatClaude, "codex": transcript.FormatCodex, "none": transcript.FormatNone} {
			for part, text := range eventsReport(path, format) {
				parts[name+" "+part] = text
			}
		}
		parts["turns"] = turnsReport(path)
		parts["slices"] = slicesReport(path)
		return parts
	}
	ask("transcript.recorded", func(question string) string { return jsonOf(report(question)) }, recorded...)
	ask("transcript.made", func(question string) string {
		hashes := map[string]string{}
		for part, text := range report(question) {
			hashes[part] = fmt.Sprintf("%x", sha256.Sum256([]byte(text)))[:16]
		}
		return jsonOf(hashes)
	}, made...)
	ask("transcript.long", func(question string) string {
		var content strings.Builder
		for at, size := range read[[]int](question) {
			role := []string{"user", "assistant"}[at%2]
			fmt.Fprintf(&content, `{"type":%q,"message":{"role":%q,"content":"%d %s"}}`+"\n", role, role, at, strings.Repeat("é-", size))
		}
		hashes := map[string]string{}
		for part, text := range report(content.String()) {
			hashes[part] = fmt.Sprintf("%x", sha256.Sum256([]byte(text)))[:16]
		}
		return jsonOf(hashes)
	}, "[5,30000,1]", "[21812,21815]")
}

const grownBy = 97

func followGrowing(t *testing.T, content string) string {
	path := filepath.Join(t.TempDir(), "transcript.jsonl")
	raw := []byte(unmarked(content))
	var told []string
	for _, format := range []transcript.Format{transcript.FormatClaude, transcript.FormatCodex} {
		write := func(content []byte) {
			if err := os.WriteFile(path, content, 0o600); err != nil {
				t.Fatal(err)
			}
		}
		write(nil)
		follower, err := transcript.NewFollower(path, format, 0)
		if err != nil {
			t.Fatal(err)
		}
		read := func() {
			batch, err := follower.Read()
			text := []string{fmt.Sprint(len(batch.Records)), jsonOf(append([]transcript.Event{}, batch.Events...))}
			for _, usage := range batch.Usage {
				text = append(text, usageText(&usage))
			}
			told = append(told, or(strings.Join(text, " "), err), follower.Cursor())
		}
		for end := range len(raw)/grownBy + 1 {
			write(raw[:end*grownBy])
			read()
		}
		write(raw)
		read()
		write([]byte("{}\n"))
		read()
		write([]byte("a different first line\n" + string(raw) + "\nand more\n"))
		read()
	}
	return strings.ReplaceAll(strings.Join(told, "\n"), path, "PATH")
}

func readable(text string) string { return string([]rune(text)) }

func pageText(page transcript.EventPage, err error) string {
	if err != nil {
		return "error: " + err.Error() + " " + transcript.ReadErrorKind(err)
	}
	return jsonOf([]any{append([]transcript.Event{}, page.Events...), page.NextCursor, page.AtEnd, page.BeforeCursor, page.AtStart})
}

func usageText(usage *transcript.TokenUsage) string {
	if usage == nil {
		return "none"
	}
	return fmt.Sprintf("%s %t %q %t %t %d %d %d %d %d %d", usage.Key, usage.Final, usage.Model, usage.FastMode, usage.HasTokens(), usage.InputTokens, usage.OutputTokens, usage.CacheWrite5mTokens, usage.CacheWrite1hTokens, usage.CacheWriteUnclassifiedTokens, usage.CacheReadTokens)
}

func followText(follower *transcript.Follower, err error) string {
	if err != nil {
		return "error: " + err.Error()
	}
	started := follower.Cursor()
	batch, err := follower.Read()
	if err != nil {
		return "error: " + err.Error()
	}
	lines := []string{started, follower.Cursor()}
	for _, record := range batch.Records {
		lines = append(lines, fmt.Sprintf("%s %s %s", jsonOf(readable(string(record.Raw))), jsonOf(append([]transcript.Event{}, record.Events...)), usageText(record.Usage)))
	}
	return strings.Join(lines, "\n")
}

func eventsReport(path string, format transcript.Format) map[string]string {
	parts := map[string]string{"head": or(transcript.HeadCursor(path))}
	cursors := []string{"", " ", "x", "v1:" + strings.Repeat("0", 32) + ":0:0", "v1:" + strings.Repeat("g", 32) + ":0:0", "v2:" + strings.Repeat("0", 32) + ":0:0", "v1:" + strings.Repeat("0", 32) + ":-1:0"}
	for _, limit := range []int{0, 1, 3} {
		var pages []string
		for at := ""; ; {
			page, err := transcript.ReadEventPage(path, format, at, limit)
			pages = append(pages, pageText(page, err))
			for _, event := range page.Events {
				cursors = append(cursors, event.Cursor)
			}
			cursors = append(cursors, page.NextCursor)
			if err != nil || page.AtEnd {
				break
			}
			at = page.NextCursor
		}
		parts[fmt.Sprint("forward ", limit)] = strings.Join(pages, "\n")
		pages = nil
		for at := ""; ; {
			page, err := transcript.ReadPage(path, format, transcript.PageOptions{Cursor: at, Limit: limit})
			pages = append(pages, pageText(page, err))
			if err != nil || page.AtStart {
				break
			}
			at = page.BeforeCursor
		}
		parts[fmt.Sprint("backward ", limit)] = strings.Join(pages, "\n")
	}
	for _, query := range []string{"THE", "É日", "zzz"} {
		for _, forward := range []bool{false, true} {
			parts[fmt.Sprintf("query %s %t", query, forward)] = pageText(transcript.ReadPage(path, format, transcript.PageOptions{Forward: forward, Query: query, Limit: 2}))
		}
	}
	for _, cursor := range slices.Clone(cursors) {
		if at := strings.LastIndex(cursor, ":"); at > 0 {
			before := cursor[:strings.LastIndex(cursor[:at], ":")]
			cursors = append(cursors, cursor[:at]+":0", cursor[:at]+":9", before+":3:0", before+":99999999:0")
		}
	}
	slices.Sort(cursors)
	var read []string
	for _, cursor := range slices.Compact(cursors) {
		for _, forward := range []bool{false, true} {
			read = append(read, cursor, pageText(transcript.ReadPage(path, format, transcript.PageOptions{Forward: forward, Cursor: cursor, Limit: 2})))
		}
		read = append(read, followText(transcript.NewFollowerAfterCursor(path, format, cursor)))
	}
	parts["cursors"] = fmt.Sprintf("%d %x", len(read), sha256.Sum256([]byte(strings.Join(read, "\n"))))
	parts["follow"] = followText(transcript.NewFollower(path, format, 0))

	window, err := activity.Read(path, format, "")
	parts["window"] = or(fmt.Sprintf("%d %s %s\n%s", len(window.Events), window.NextCursor, window.Report, window.Render()), err)
	annotatable := transcript.NewAssistantWindow(transcript.AssistantWindowLimits{MaxMessages: 2, MaxMessageChars: 14, MaxTotalChars: 20})
	changed := []bool{annotatable.Apply(window.Events), annotatable.Apply(nil), annotatable.Apply(window.Events)}
	messages, dropped := annotatable.Snapshot()
	told := []string{fmt.Sprintf("%t %d %d %d %t", changed, dropped.DroppedOversize, dropped.LargestDropped, dropped.DroppedOld, dropped.Truncated())}
	for _, message := range messages {
		told = append(told, message.Key+" "+jsonOf(message.Content))
	}
	parts["annotatable"] = strings.Join(told, "\n")
	return parts
}

func turnsReport(path string) string {
	turn := func(turn transcript.AssistantTurn, err error) string {
		return or(fmt.Sprintf("%s %s %s %q", jsonOf(readable(turn.Content)), dated(turn.Timestamp), dated(turn.UserTimestamp), turn.UUID), err)
	}
	var lines []string
	for _, most := range []int{0, 5, 13, 1 << 20} {
		lines = append(lines, turn(transcript.ExtractLastAssistantTurn(path, most)), turn(transcript.ExtractLastAssistantTurnAfterLastUser(path, most)))
	}
	start := time.Date(2026, 7, 19, 10, 0, 0, 0, time.UTC)
	for from := range 5 {
		for to := range 5 {
			lines = append(lines, or(transcript.ExtractLastAssistantMessageBetween(path, 1<<20, start.Add(time.Duration(from)*time.Second), start.Add(time.Duration(to)*time.Second))))
		}
	}
	return strings.Join(lines, "\n")
}

func slicesReport(path string) string {
	var parts []string
	for _, opts := range []transcript.SliceOptions{{}, {MaxRescopingTurns: 1, MaxAgentTurns: 2, TurnCharCap: 9, SummaryCharCap: 6}} {
		slice, err := transcript.ExtractConversationSlice(path, opts)
		parts = append(parts, or(fmt.Sprintf("%d %d %t\n%s", slice.HumanCount, slice.AgentCount, slice.Empty(), slice.Render()), err))
	}
	return strings.Join(parts, "\n")
}

func askActivity(ask asker) {
	ask("activity.sanitize", func(raw string) string {
		line, ok := activity.Sanitize(raw)
		return fmt.Sprintf("%q %t", line, ok)
	}, "", " \n\t", "Fixing tests", "- Fixing tests.", "* Fixing…", "```\nFixing\n```", "`Fixing`", "\"Fixing tests.\"", "'Fixing'", "\"Fixing'", "\"", "''", "- ", "...", "- * x", "x . .", strings.Repeat("é", 90), strings.Repeat("é", 91), strings.Repeat("a", 85)+" - ,;"+strings.Repeat("b", 20), "\r\nWindows\r\n", "\"a\" and \"b\"")
	type sized struct {
		Kind        string
		Error       bool
		Size, Pages int
		PerPage     int
	}
	ask("activity.window", func(question string) string {
		of := read[sized](question)
		page := 0
		window, err := activity.ReadPages("start", func(at string, limit int) (transcript.EventPage, error) {
			page++
			events := make([]transcript.Event, of.PerPage)
			for i := range events {
				events[i] = transcript.Event{Kind: of.Kind, IsError: of.Error, ToolName: "Bash", Text: fmt.Sprint(at, " ", page, "\n ", i, " ", strings.Repeat("é ", of.Size))}
			}
			return transcript.EventPage{Events: events, NextCursor: fmt.Sprint(limit, "-", page), AtEnd: page == of.Pages}, nil
		})
		return or(fmt.Sprintf("%d %s %s %x", len(window.Events), window.NextCursor, window.Report, sha256.Sum256([]byte(window.Render()))), err)
	}, `{"Kind":"assistant","Pages":1}`, `{"Kind":"assistant","Pages":1,"PerPage":3,"Size":300}`, `{"Kind":"user","Pages":3,"PerPage":70,"Size":5}`, `{"Kind":"thinking","Pages":1,"PerPage":200,"Size":400}`, `{"Kind":"thinking","Pages":2,"PerPage":201,"Size":400}`,
		`{"Kind":"tool_call","Pages":1,"PerPage":5,"Size":100}`, `{"Kind":"tool_result","Error":true,"Pages":1,"PerPage":5,"Size":100}`, `{"Kind":"tool_result","Pages":50,"PerPage":201}`, `{"Kind":"assistant","Pages":51,"PerPage":1}`)
}

func askClassifier(ask asker) {
	verdict := func(verdict string, ok bool) string { return fmt.Sprintf("%q %t", verdict, ok) }
	replies := []string{
		"", " ", "WAITING", "waiting_input", " done. ", "IDLE!", "Parked (nothing to do)", "VERDICT: DONE", "verdict = parked - because", "DONE: all good", "DONE:all", "DONE it is", "The verdict is DONE", "x\nDONE\nWAITING", "WAITING\x0b", "par\xe2\x84\xaaed", "DONE (a\nb)",
		`{"verdict":"DONE"}`, `{"verdict":"nope","state":"waiting"}`, `{"status":"idle"}`, `{"classification":{"verdict":"PARKED"}}`, `{"needs_input":true}`, `{"needs_input":false}`, `{"needs_input":"yes"}`, `"WAITING"`, `["DONE"]`, "null", "5",
		"```json\n{\"verdict\":\"DONE\"}\n```", `first {"verdict":"DONE"} then {"verdict":"WAITING"} end {"other":1}`, `{ {"verdict":"DONE"}`, `{"a":{"verdict":"DONE"}} x`, `x {"verdict":"DONE","n":1e999}`, `{"verdict":"DONE\ud800"}`, `x {"verdict":"DONE","y":"\ud800"}`, "DONE {", "{}\nPARKED",
	}
	deep := `{"verdict":"DONE","x":` + strings.Repeat("[", 9_999) + strings.Repeat("]", 9_999) + "}"
	replies = append(replies, deep, "It said "+deep+" and no more", "["+deep+"]", `x {"a":1e400,"r":{"verdict":"DONE"}}`, `{"verdict":"WAITING"} then {"n":1e400,"x":{"verdict":"DONE"}}`)
	ask("classifier.structured", func(reply string) string { return verdict(classifier.ParseVerdict(json.RawMessage(reply))) }, replies...)
	ask("classifier.text", func(reply string) string { return verdict(classifier.ParseVerdictText(reply)) }, replies...)
	ask("classifier.yield_input", func(question string) string {
		last, tasks := two(question)
		return classifier.ComposeYieldInput(last, strings.Split(tasks, ","))
	}, "Waiting.|a,b", "|")
	ask("classifier.log", classifier.TruncateForLog, "", strings.Repeat("a", 600), strings.Repeat("a", 601), strings.Repeat("a", 599)+"é")
	ask("classifier.schema", func(string) string { return classifier.VerdictSchema }, "")
}

func askHooks(ask asker) {
	type given struct {
		Session, Socket, Wrapper, Map string
		Env                           map[string]string
		Allow                         []string
	}
	long := strings.Repeat("row é😀 $HOME ${CLAUDE_PLUGIN_ROOT} <x>\n", 700)
	ask("hooks.generate", func(question string) string {
		of := read[given](question)
		return hooks.Generate(of.Session, of.Socket, of.Wrapper, of.Map, of.Env, of.Allow)
	}, "{}", `{"Session":"s-1","Socket":" /tmp/it's/attn.sock ","Wrapper":" /opt/a b/attn ","Env":{"B":"<2>","A":"1"},"Allow":["Bash(attn:*)","x&y"]}`, `{"Session":"s","Socket":"/s","Map":"a map\nof $two rows"}`, `{"Allow":[]}`)
	ask("hooks.subagents", func(question string) string { return jsonOf(hooks.ForSubagents(question)) }, "a", "a\n", "\n", long, strings.Repeat("x", 10_001), strings.Repeat("x", 9_999)+"\ny", strings.Repeat("x", 9_999)+"\n", strings.Repeat("x", 10_000)+"\n"+strings.Repeat("y", 10))
}
