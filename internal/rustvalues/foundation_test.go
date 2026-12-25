package rustvalues

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/automode"
	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/colors"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/delegationprefs"
	"github.com/victorarias/attn/internal/filetypes"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/logging"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/rankkey"
	"github.com/victorarias/attn/internal/sessionref"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/statemarker"
	"github.com/victorarias/attn/internal/textdiff"
	"github.com/victorarias/attn/internal/unixsock"
	"github.com/victorarias/attn/internal/who"
	"golang.org/x/net/http/httpproxy"
)

type answers map[string]string

type asker func(name string, answer func(string) string, questions ...string)

func (a answers) ask(answer func(string) string, questions ...string) answers {
	for _, question := range questions {
		a[question] = answer(question)
	}
	return a
}

func or(value string, err error) string {
	if err != nil {
		return "error: " + err.Error()
	}
	return value
}

func jsonOf(value any) string {
	raw, err := json.Marshal(value)
	return or(string(raw), err)
}

func read[T any](question string) T {
	var value T
	if err := json.Unmarshal([]byte(question), &value); err != nil {
		panic(question + ": " + err.Error())
	}
	return value
}

func two(question string) (string, string) {
	a, b, _ := strings.Cut(question, "|")
	return a, b
}

func TestTheRustDaemonsFoundationsAnswerAsGos(t *testing.T) {
	t.Setenv("ATTN_DATA_DIR", t.TempDir())
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}

	paths := []string{"", "notes.md", "NOTES.MD", ".bashrc", "/a/b.tar.GZ", "/a.b/c", "Makefile", "x.", "photo.JPeG", "a.avif", "a.ico", "a.svg", "a.m4v", "a.mov", "a.mp4", "a.webm", "a.tif", "a.bmp", "a.webp", "dir/", "a.İ"}
	ask("filetypes.of", filetypes.Of, paths...)
	ask("filetypes.media_type", filetypes.MediaType, paths...)
	ask("filetypes.image_mime", func(kind string) string {
		mime, _ := filetypes.ImageMIME(kind)
		return mime
	}, "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "svg", "PNG", "")
	ask("filetypes.opens_in_system_app", func(kind string) string { return strconv.FormatBool(filetypes.OpensInSystemApp(kind)) }, "pdf", "rst", "png", "mov", "go", "md", "")

	const id = "64cf7d18-728e-41f7-afaa-ac3d8f7ff097"
	short := sessionref.Short(id)
	refs := []string{id, short, "64cf7d18", "64cf7d1", "64CF7D18-728e-41f7-afaa-ac3d8f7ff097", "ag-", "ag-zzzzzz", "ag-000000", "ag-il0000", "ag-0000000", "", "sess-1", "00000000-0000-0000-0000-000000000000", "ffffffff-ffff-ffff-ffff-ffffffffffff", "64cf7d18x728e"}
	ask("sessionref.short", func(ref string) string { return sessionref.Short(protocol.SessionID(ref)) }, refs...)
	ask("sessionref.id_prefix", sessionref.IDPrefix, refs...)
	ask("sessionref.key_of", func(ref string) string {
		key, ok := sessionref.KeyOf(ref)
		return fmt.Sprint(key, ok)
	}, refs...)
	ask("sessionref.names", func(ref string) string { return strconv.FormatBool(sessionref.Names(ref, id)) }, refs...)

	marked := []string{"", "no marker", "done <!-- attn:state=idle -->", "<!--attn:state=IDLE-->\n\n", "<!-- attn:state=idle --> then <!-- attn:state=waiting_input --> \t\r\n", "<!-- attn:state=working -->", "<!--\n\fattn:state=idle\xc2\xa0-->", "<!-- attn:state= -->", "kept  \n", "é<!-- attn:state=idle -->é"}
	ask("statemarker.parse", func(text string) string { return or(statemarker.Parse(text)) }, marked...)
	ask("statemarker.strip", statemarker.Strip, marked...)

	ask("rankkey.between", func(question string) string { return or(rankkey.Between(two(question))) },
		"|", "a|", "|a", "|1", "|01", "|001", "a|b", "a|c", "az|b", "a|a0i", "a|a1", "z|", "zz|", "i|i", "b|a", "9|a", "hz|i", "0|1", "a|ai", "1|11")
	ask("rankkey.seed", func(count string) string {
		n, _ := strconv.Atoi(count)
		return strings.Join(rankkey.Seed(n), " ")
	}, "0", "1", "2", "7", "40", "500")
	ask("rankkey.after", rankkey.After, "", "i", "z", "zzz", "a0")

	ask("textdiff.standing", func(question string) string {
		removed, added := textdiff.Standing(read[[]textdiff.Version](question))
		return jsonOf([][]string{append([]string{}, removed...), append([]string{}, added...)})
	},
		`[]`, `[{"Text":"a\nb"}]`, `[{"Text":"a\nb"},{"Text":"b\na\nc"}]`, `[{"Text":"a\nb\n\n"},{"Text":"b\n \nc"},{"Text":"b\nc\nd","Own":true},{"Text":"d"}]`,
		`[{"Text":"a\na\nb"},{"Text":"b"},{"Text":"a\nb"}]`, `[{"Text":"a"},{"Text":""},{"Text":"x","Own":true},{"Text":"x\ny\ny"}]`, `[{"Text":"a\r\nb"},{"Text":"a\nb"}]`)

	attempts := []string{`{"executable":"/bin/<x>","args":["-l"],"env":[],"cwd":"/a & b","shell_path":"/bin/zsh"}`, `{"args":[],"env":["A=1"],"cleanup_dir":"/tmp/x","unknown":1}`}
	ask("launchcontract.attempt", func(question string) string { return jsonOf(read[launchcontract.PreparedLaunchAttempt](question)) }, attempts...)
	specs := []string{
		`{}`, `{"driver":" "}`, `{"driver":"claude"}`,
		`{"driver":"claude","model":"m","effort":"high","advisor":"a","executable":"/x","approval_product_mode":"auto","approval_driver_mode":"auto","directory_trust":"configured_directory","recovery":"adopt_or_restart_fresh"}`,
		`{"driver":"codex","approval_product_mode":"auto","approval_driver_mode":"auto_review"}`, `{"driver":"x","approval_product_mode":"no\"ne"}`,
		`{"driver":"x","approval_product_mode":"auto","approval_driver_mode":""}`, `{"driver":"x","approval_product_mode":"auto","approval_driver_mode":"auto","directory_trust":"all"}`,
		`{"driver":"x","approval_product_mode":"auto","approval_driver_mode":"auto","directory_trust":"configured_directory","recovery":"never"}`,
	}
	ask("launchcontract.validate", func(question string) string {
		return or("ok", read[launchcontract.UnattendedLaunchSpec](question).Validate())
	}, specs...)
	ask("launchcontract.defaults", func(question string) string {
		return jsonOf(read[launchcontract.UnattendedLaunchSpec](question).WithLegacyDefaults())
	}, specs...)
	ask("launchcontract.route", func(question string) string {
		spec := read[launchcontract.UnattendedLaunchSpec](question)
		var routes []string
		for _, yolo := range []bool{false, true} {
			for _, auto := range []bool{false, true} {
				routes = append(routes, string(launchcontract.ResolveApprovalRoute(yolo, auto, spec)))
			}
		}
		return strings.Join(routes, " ")
	}, specs...)

	ask("automode.convert_glob", func(question string) string {
		glob, decision := two(question)
		rule, ok := automode.ConvertGlob(glob, decision, "because")
		if !ok {
			return "none"
		}
		return jsonOf(rule)
	}, "git status|allow", "git  push *|forbidden", "*|allow", "|allow", "git pu* x|allow", "ls ?|allow", "echo a&b <c>|allow")
	ask("automode.strip_shipped", func(question string) string {
		var rules []automode.Rule
		for _, pattern := range strings.Split(question, ";") {
			rules = append(rules, automode.Rule{Pattern: automode.Tokens(strings.Fields(pattern)...), Decision: "allow"})
		}
		rules = append(rules, automode.Rule{Pattern: []automode.PatternToken{{Alternatives: []string{"a", "b"}}}, Decision: "allow"})
		return jsonOf(automode.StripShippedRules(rules))
	}, "attn automode env;ls", "attn automode;attn automode policy;attn automode rule remove;attn automode host remove", "attn automode env x")

	ask("colors.check_scheme", func(id string) string { return or("ok", colors.CheckScheme(id)) }, "", "attn", "tokyo-night", "Attn", "x\"y")
	ask("colors.check_overrides", func(value string) string { return or("ok", colors.CheckOverrides(value)) },
		"", "  ", "null", "{}", "[]", "5", `"x"`, "true", `{"dark":{"ui":{"bg_app":"#24273a"}}}`, `{"light":{"ui":{"bg_app":"#24273aFF"},"seed":{"ink":"#000000"},"terminal":{}}}`,
		`{"dim":{}}`, `{"dark":[]}`, `{"dark":{"x":{}}}`, `{"dark":{"ui":5}}`, `{"dark":{"terminal":{"nope":"#000000"}}}`, `{"dark":{"seed":{"nope":"#000000"}}}`,
		`{"dark":{"seed":{"ink":"#000000ff"}}}`, `{"dark":{"ui":{"bg_app":"24273a0"}}}`, `{"dark":{"ui":{"bg_app":"<b>"}}}`, `{"dark":{"ui":{"bg_app":12}}}`, `{"dark":{"ui":{"bg_app":null}}}`, `{"dark":{"ui":{"bg_app":"\ud800"}}}`, `{"zed":1,"dark":{"ui":{"zz":1,"aa":2}}}`)

	envs := []string{
		`{"env":[],"attn":""}`, `{"env":["A=1","PATH=/usr/bin:/opt/attn/:/bin:/usr/bin::","B","PATH=/second"],"attn":" /opt/attn/attn "}`, `{"env":["A=1"],"attn":"/opt/attn/attn"}`,
		`{"env":["PATH=/bin"],"attn":"attn"}`, `{"env":["PATH="],"attn":"/x/attn"}`, `{"env":["PATH"],"attn":"/attn"}`,
		`{"env":["PATH=/bin","ATTN_AGENT=old","ATTN_SESSION_ID=s","A=1","A=2"],"name":"claude","caller":"t-1","attn":"/x/attn","own":["A=3","NEW=1"],"routing":["NEW=2","ATTN_AGENT=x","BARE"]}`,
		`{"env":["ATTN_TERMINAL_ID","Z=1"],"name":"codex","caller":"t"}`,
	}
	type given struct {
		Env, Own, Routing  []string
		Name, Caller, Attn string
	}
	ask("launchenv.with_active_attn_first", func(question string) string {
		g := read[given](question)
		return strings.Join(launchenv.WithActiveAttnFirst(g.Env, g.Attn), "\n")
	}, envs...)
	ask("launchenv.agent", func(question string) string {
		g := read[given](question)
		return strings.Join(launchenv.Agent{Name: g.Name, Caller: g.Caller, Attn: g.Attn, Own: g.Own, Routing: g.Routing}.Env(g.Env), "\n")
	}, envs...)
	ask("launchenv.lookup_path", func(question string) string { return launchenv.Lookup(read[given](question).Env, "PATH") }, envs...)
	ask("unixsock.socket_dirs", func(dir string) string { return strings.Join(unixsock.SocketDirs(dir), " ") }, "/home/v/.attn", "")

	askProtocol(ask)
	askProxies(ask)
	askDelegation(ask)
	askProcesses(t, ask)
	askCommands(t, ask)

	references := []string{"", "user", "attn", "supervisor", "session:s-1", "session:", "session:a b", "session:a\xc2\xa0b", "member:chief", "member:Chief", "member:c--9", "member:" + strings.Repeat("a", 40), "member:" + strings.Repeat("a", 41), "seed:s-7k3f9m", "seed:a:b", "client:c-1", "client:", "client:a b", "Seed:x", "nobody", ":x", "bot:x"}
	ask("who.party", func(text string) string {
		p, err := who.ParseParty(text)
		return or(p.String(), err)
	}, references...)
	ask("who.actor", func(text string) string {
		a, err := who.ParseActor(text)
		return or(a.String(), err)
	}, references...)
	ask("who.address", func(text string) string {
		a, err := who.ParseAddress(text)
		return or(a.String(), err)
	}, references...)
	ask("who.stored_session", func(id string) string {
		stored, err := who.Session(protocol.SessionID(id)).Value()
		return or(fmt.Sprint(stored), err)
	}, "s-1", "", "a b")

	keys := []string{"", "asks_enabled", "modules_enabled", "theme", "Theme", "session_cost.price.gpt-6", "session_cost.price.", "session_cost.billed_as.x", "default_terminal_context_window_cap_claude", "claude_terminal_executable", "x_available", "nothing.known", "attnx.openai_key", "brout.typesafe_key"}
	ask("setting.lookup", func(key string) string {
		s, ok := setting.Lookup(key)
		if !ok {
			return fmt.Sprintf("none %d", setting.ClassOf(key))
		}
		return fmt.Sprintf("%s %d %t %t %s %s", s.Key, s.Class, s.IsFamily(), s.ReadOnly(), s.Shown("value"), s.WithDefault(" "))
	}, keys...)
	ask("setting.refusal", func(key string) string {
		s, _ := setting.Lookup(key)
		return s.Refusal().Error() + "|" + s.Applies.Timing()
	}, "asks_enabled", "attn_stack_enabled", "modules_enabled")
	ask("setting.parse_bool", func(value string) string { return strconv.FormatBool(setting.ParseBool(value)) }, "1", " TRUE ", "Yes", "on", "off", "", "2", "t")

	Matches(t, "../../rust/attn-foundation/testdata/values.json", values)
}

func askProtocol(ask func(string, func(string) string, ...string)) {
	ask("protocol.pr_id", func(id string) string {
		host, repo, number, err := protocol.ParsePRID(id)
		return or(fmt.Sprintf("%s %s %d %s", host, repo, number, protocol.FormatPRID(host, repo, number)), err)
	}, "", " o/r#1 ", "github.com:o/r#12", "ghe:o/r#3", "ghe.corp.com:o/r#3", "a/b:c/d#4", ":o/r#5", "o/r#", "#5", "o/r", "o/r#x", "o/r#+7", "o/r#-7", "repo#1", "host.com:repo#1", "o/r#1#2", "o/r#99999999999999999999", "github.com:#1")
	ask("protocol.parse_duration", func(text string) string {
		d, err := protocol.ParseDuration(text)
		return or(strconv.FormatInt(int64(d), 10), err)
	}, "1d", " 1.5d ", "-2d", "d", "1h", "90m", "1d2h", "xd", "", "30", "0", "0d", "200000d")
	ask("protocol.timestamp", func(text string) string {
		at := protocol.Timestamp(text)
		return strings.TrimSpace(fmt.Sprintf("%t %s", at.IsZero(), protocol.NewTimestamp(at.Time())))
	}, "", "2026-12-24T02:51:52Z", "2026-12-24T02:51:52.120+02:00", "0001-01-01T00:00:00Z", "yesterday", "2026-12-24")
	ask("protocol.chat_sign_in_running", func(phase string) string { return strconv.FormatBool(protocol.ChatSignInPhase(phase).Running()) }, "waiting", "done", "")
	heat := map[string]time.Duration{"hot": protocol.HeatHotDuration, "warm": protocol.HeatWarmDuration, "hot interval": protocol.HeatHotInterval, "warm interval": protocol.HeatWarmInterval, "cold interval": protocol.HeatColdInterval}
	ask("protocol.heat", func(name string) string { return heat[name].String() }, "hot", "warm", "hot interval", "warm interval", "cold interval")
	mentions := []string{"run {attn seed ls} now", "run `{attn seed ls}` now", "{attn a}{attn b}", "{attnx a}", "{attn {x} y}", "`{attn a\nb}", "{attn }", "none"}
	ask("protocol.cli_text", protocol.CLIText, mentions...)
	ask("protocol.mentioned_text", func(text string) string {
		refused := protocol.Refuse(protocol.RefusalLimit, "%s", text)
		wrapped := fmt.Errorf("outer: %w", refused)
		return fmt.Sprintf("%s|%s|%s|%s", wrapped, protocol.MentionedText(wrapped), *protocol.RefusalOf(wrapped), protocol.MentionedText(errors.New(text)))
	}, mentions...)
	ask("protocol.delegate", func(frame string) string {
		var message protocol.DelegateMessage
		err := json.Unmarshal([]byte(frame), &message)
		return or(jsonOf(message.Assignment), err)
	}, `{"cmd":"delegate"}`, `{"cmd":"delegate","plot":"x","brief":null}`, `{"cmd":"delegate","sandbox_mode":1}`)

	id := "t-é"
	frames := map[string]func() ([]byte, error){
		"pty": func() ([]byte, error) {
			return protocol.EncodePtyOutputFrame(protocol.TerminalID(id), 0x01020304, []byte("ab"))
		},
		"pty empty": func() ([]byte, error) { return protocol.EncodePtyOutputFrame("t", 1, nil) },
		"pty no id": func() ([]byte, error) { return protocol.EncodePtyOutputFrame("", 1, nil) },
		"pty long": func() ([]byte, error) {
			return protocol.EncodePtyOutputFrame(protocol.TerminalID(strings.Repeat("x", 256)), 1, nil)
		},
		"kitty":      func() ([]byte, error) { return protocol.EncodeKittyImageFrame("t", 7, 1<<40, 2, 3, 1, []byte{9}) },
		"kitty bare": func() ([]byte, error) { return protocol.EncodeKittyImageFrame("t", 7, 1, 2, 3, 1, nil) },
		"kitty odd":  func() ([]byte, error) { return protocol.EncodeKittyImageFrame("t", 7, 1, 2, 3, 4, []byte{9}) },
		"courier": func() ([]byte, error) {
			return protocol.EncodeCourierFrame(protocol.CourierFrame{Courier: "c-1", N: 9, Fresh: true, Load: []byte("x")})
		},
		"courier no id": func() ([]byte, error) { return protocol.EncodeCourierFrame(protocol.CourierFrame{}) },
		"chunk": func() ([]byte, error) {
			return protocol.EncodeFileChunkFrame(protocol.FileChunkFrame{RequestID: "r", Bytes: []byte("xy")})
		},
		"rows": func() ([]byte, error) {
			return protocol.EncodeChatRowsFrame(protocol.ChatRowsFrame{Page: []byte("[]")})
		},
		"rows long": func() ([]byte, error) {
			return protocol.EncodeChatRowsFrame(protocol.ChatRowsFrame{RequestID: strings.Repeat("x", 256)})
		},
	}
	var names, encoded []string
	for name, encode := range frames {
		names = append(names, name)
		if frame, err := encode(); err == nil {
			for end := range len(frame) + 1 {
				encoded = append(encoded, hex.EncodeToString(frame[:end]))
			}
			frame[1] = 0
			encoded = append(encoded, hex.EncodeToString(frame))
		}
	}
	encoded = append(encoded, "020174000000070000010000000000000000020000000304ff")
	ask("protocol.encode", func(name string) string {
		frame, err := frames[name]()
		return or(hex.EncodeToString(frame), err)
	}, names...)
	ask("protocol.decode", func(question string) string {
		frame, _ := hex.DecodeString(question)
		id, seq, data, err := protocol.DecodePtyOutputFrame(frame)
		pty := or(fmt.Sprintf("%s %d %x", id, seq, data), err)
		image, err := protocol.DecodeKittyImageFrame(frame)
		kitty := or(fmt.Sprintf("%s %d %d %d %d %d %x", image.TerminalID, image.ImageID, image.Generation, image.Width, image.Height, image.Format, image.Pixels), err)
		c, err := protocol.DecodeCourierFrame(frame)
		courier := or(fmt.Sprintf("%s %d %t %x", c.Courier, c.N, c.Fresh, c.Load), err)
		f, err := protocol.DecodeFileChunkFrame(frame)
		chunk := or(fmt.Sprintf("%s %x", f.RequestID, f.Bytes), err)
		r, err := protocol.DecodeChatRowsFrame(frame)
		return strings.Join([]string{pty, kitty, courier, chunk, or(fmt.Sprintf("%s %x", r.RequestID, r.Page), err)}, "|")
	}, encoded...)
}

func askDelegation(ask func(string, func(string) string, ...string)) {
	var questions []string
	for _, model := range []string{"default", "opus", "claude-opus-5", "gpt-6.1-sol", "gpt-6-astra", "sonnet", "gpt-5.6-terra", "haiku", "gpt-6-luna", "claude-haiku-future-sol", "gemini-3-flash", "opus-extra", "", "claude/haiku"} {
		for _, family := range []string{"", "haiku", "default"} {
			questions = append(questions, "pi|"+model+"|"+family, "claude|"+model+"|"+family)
		}
	}
	overrides, err := modeltiers.ParseOverrides(`[{"harness":"pi","model":"gpt-6-luna","tier":"deep"},{"harness":"pi","model":"default","tier":"deep"},{"harness":"pi","model":"gemini-3-flash","tier":"light"},{"harness":"pi","kind":"chat","model":"opus","tier":"light"}]`)
	if err != nil {
		panic(err)
	}
	ask("modeltiers.assign", func(question string) string {
		harness, rest := two(question)
		model, family := two(rest)
		a := modeltiers.Assign(overrides, modeltiers.Key{Harness: harness, Kind: protocol.SessionKindTerminal, Model: model}, family)
		return fmt.Sprintf("%s %s %s", a.Tier, a.Source, a.Shipped)
	}, questions...)
	ask("modeltiers.parse_overrides", func(raw string) string {
		overrides, err := modeltiers.ParseOverrides(raw)
		var lines []string
		for key, tier := range overrides {
			lines = append(lines, fmt.Sprintf("%s %s %s %s", key.Harness, key.Kind, key.Model, tier))
		}
		slices.Sort(lines)
		return or(strings.Join(lines, "\n"), err)
	}, "", " \n", "null", "[]", "[] []", "[] ", "[null]", `[{"harness":"pi","model":"m","tier":"deep"}]`, `[{"harness":"pi","model":"m","tier":"deep","kind":null},{"harness":"pi","model":"m","tier":"light","kind":"chat"}]`,
		`[{"harness":"pi","model":"m","tier":"deep"},{"harness":"pi","model":"m","tier":"light","kind":"terminal"}]`, `[{"harness":"P i","model":"m","tier":"deep"}]`, `[{"harness":"pi","model":"m m","tier":"deep"}]`,
		`[{"harness":"pi","model":"m","tier":"Deep"}]`, `[{"harness":"pi","model":"m","tier":"deep","kind":"x"}]`, `[{"harness":"pi","tier":"deep"}]`)

	selection := `"selection":{"harness":"claude","model":"opus","effort":"high"}`
	roles := `{"id":"a","name":"A","enabled":true,"default_choice_id":"one","choices":[{"id":"one","name":"One",` + selection + `},{"id":"two","name":"Two","when":"big","selection":{"harness":"codex","model":"","effort":"","kind":"chat"}},{"id":"three","name":"Three","when":" ",` + selection + `}]},{"id":"b","builtin":"builder","enabled":true,"default_choice_id":"one","choices":[{"id":"one","name":"One","selection":{}}]},{"id":"c","name":"C","enabled":false,"icon":"i","default_choice_id":"one","choices":[{"id":"one","name":"One",` + selection + `}]}`
	whole := func(rest string) string {
		return `{"enabled":true,"workflow_skill_enabled":true,"revision":7,"fallback":{"instructions":"f",` + selection + `},"roles":[` + rest + `]}`
	}
	one := func(role string) string {
		return whole(`{"id":"a","name":"A","default_choice_id":"one",` + role + `}`)
	}
	config := func(text string) delegationprefs.Config { return read[delegationprefs.Config](text) }
	choice := func(rest string) string { return `"choices":[{"id":"one","name":"One",` + rest + `}]` }
	ask("delegationprefs.validate", func(text string) string { return or("ok", delegationprefs.Validate(config(text))) },
		"{}", whole(roles), `{"revision":-1}`, whole(roles+","+roles), whole(`{"id":"A"}`), whole(`{"id":"-a"}`), whole(`{"id":"a"}`), whole(`{"id":"a","name":" "}`), whole(`{"id":"a","builtin":"x"}`), whole(`{"id":"a","builtin":"builder","icon":"x"}`), whole(`{"id":"a","builtin":"builder","icon":" "}`),
		`{"roles":[{"id":"a","builtin":"builder"}]}`, one(`"choices":[]`), one(`"choices":[{"id":"O"}]`), one(`"choices":[{"id":"one","name":""}]`), one(choice(`"selection":{"model":"m"}`)), one(choice(`"selection":{"harness":"C"}`)), one(choice(`"selection":{"harness":"c","effort":"a b"}`)), one(choice("\"selection\":{\"harness\":\"c\",\"effort\":\"a\xc2\xa0b\"}")),
		`{"fallback":{"selection":{"effort":"x"}}}`)
	ask("delegationprefs.active", func(text string) string { return jsonOf(delegationprefs.Active(config(text))) }, "{}", whole(roles), whole(""), `{"enabled":true}`)
	type request struct {
		Role, Choice                 string
		Fallback                     bool
		Revision                     *int
		Harness, Kind, Model, Effort *string
	}
	ask("delegationprefs.resolve", func(question string) string {
		asked, text := two(question)
		r := read[request](asked)
		resolved, err := delegationprefs.Resolve(config(text), delegationprefs.Request{Role: r.Role, Choice: r.Choice, Fallback: r.Fallback, Revision: r.Revision, Harness: r.Harness, Kind: (*protocol.SessionKind)(r.Kind), Model: r.Model, Effort: r.Effort})
		return or(jsonOf(resolved), err)
	}, "{}|{}", "{}|"+whole(roles), `{"Role":"a","Revision":6}|`+whole(roles), `{"Role":"a","Revision":7}|`+whole(roles), `{"Role":"a","Fallback":true}|`+whole(roles), `{"Choice":"x","Fallback":true}|`+whole(roles), `{"Fallback":true}|`+whole(roles),
		`{"Role":"z"}|`+whole(roles), `{"Role":"c"}|`+whole(roles), `{"Role":"b"}|`+whole(roles), `{"Role":"b","Harness":"pi"}|`+whole(roles), `{"Role":"a","Choice":"two"}|`+whole(roles), `{"Role":"a","Choice":"three"}|`+whole(roles), `{"Role":"a","Choice":"four"}|`+whole(roles),
		`{"Role":"a","Kind":"terminal"}|`+whole(roles), `{"Role":"a","Kind":"chat"}|`+whole(roles), `{"Role":"a","Choice":"two","Kind":"terminal"}|`+whole(roles), `{"Role":"a","Model":"opus"}|`+whole(roles), `{"Role":"a","Model":"haiku"}|`+whole(roles), `{"Role":"a","Model":"haiku","Effort":"low"}|`+whole(roles),
		`{"Role":"a","Harness":"claude"}|`+whole(roles), `{"Role":"a","Harness":"codex","Model":"m"}|`+whole(roles), `{"Role":"a","Model":"a b"}|`+whole(roles))
	noKind := strings.ReplaceAll(roles, `,"kind":"chat"`, "")
	changed := strings.NewReplacer(`"id":"two","name":"Two","when":"big"`, `"id":"four","name":"Four"`, `"name":"C","enabled":false,"icon":"i"`, `"name":"C \"2\"","enabled":false,"description":"d"`, `"id":"one","name":"One","selection":{}`, `"id":"one","name":"Uno","when":"w","selection":{"harness":"pi"}`).Replace(noKind)
	reordered := `{"id":"c","name":"C","default_choice_id":"two","enabled":true,"choices":[{"id":"two"},{"id":"one"}]},{"id":"a","builtin":"builder","choices":[{"id":"three"},{"id":"one"}]},{"id":"new"}`
	ask("delegationprefs.changes", func(question string) string {
		before, after := two(question)
		return strings.Join(delegationprefs.Changes(config(before), config(after)), "\n")
	}, "{}|{}", "{}|"+whole(noKind), whole(noKind)+"|{}", whole(noKind)+"|"+whole(changed), whole(noKind)+"|"+whole(reordered), whole(reordered)+"|"+whole(noKind))
}

type otherError struct{ error }

func (e otherError) Unwrap() error { return e.error }

func askCommands(t *testing.T, ask func(string, func(string) string, ...string)) {
	handlers := map[string]command.Handler{}
	fail := errors.New("plain")
	_, missing := command.New(handlers)
	for _, problem := range strings.Split(strings.TrimPrefix(missing.Error(), "command layer: "), "; ") {
		name := read[string](strings.TrimPrefix(problem, "no handler for "))
		handlers[name] = func(context.Context, command.Caller, json.RawMessage) (any, error) { return nil, fail }
	}
	ask("command.without_daemon", func(string) string {
		_, err := command.WithoutDaemon(map[string]command.Handler{"nope": nil, "agent msg": nil})
		return or("ok", err)
	}, "")
	layer, err := command.New(handlers)
	if err != nil {
		t.Fatal(err)
	}
	ask("command.callers", func(name string) string {
		told := []string{command.CallerRole(name), strconv.FormatBool(command.SessionFlagNamesTarget(name))}
		for _, caller := range []command.Caller{{Terminal: "t-1"}, {Terminal: "t-1", Profile: "p"}} {
			_, refusal := layer.Run(context.Background(), caller, name, nil)
			told = append(told, refusal.Code, refusal.Message, refusal.Fix)
		}
		for _, profile := range []string{"", "p"} {
			_, refusal := layer.Run(context.Background(), command.Caller{Principal: command.PrincipalClient, ClientID: "c-1", Profile: profile}, name, nil)
			told = append(told, refusal.Code, refusal.Message, refusal.Fix)
		}
		return strings.Join(told, "|")
	}, "activity", "session bell", "agent msg", "agent list", "automation list", "agent inbox", "nope", "")
	errs := map[string]error{
		"plain":   fail,
		"usage":   fmt.Errorf("outer: %w", command.Usage("pass {attn ask}")),
		"fixed":   otherError{command.Refuse(command.CodeNoSender, "no sender")},
		"has fix": &command.Refusal{Code: command.CodeNoSender, Message: "m", Fix: "own"},
		"refused": fmt.Errorf("outer: %w", protocol.Refuse(protocol.RefusalConflict, "see {attn ask}")),
		"nothing": nil,
	}
	var kinds []string
	for kind := range errs {
		kinds = append(kinds, kind)
	}
	ask("command.response", func(kind string) string {
		handlers["agent msg"] = func(context.Context, command.Caller, json.RawMessage) (any, error) {
			return map[string]string{"a": "<b>"}, errs[kind]
		}
		return jsonOf(command.Response(layer.Run(context.Background(), command.Caller{}, "agent msg", nil)))
	}, kinds...)
	ask("command.typed", func(raw string) string {
		handler := command.Typed(func(_ context.Context, _ command.Caller, args command.BotSetArgs) (any, error) {
			return fmt.Sprintf("%s %s %s %s", args.Bot, protocol.DerefOr(args.Description, "unset"), protocol.DerefOr(args.Instructions, "unset"), args.Model), nil
		})
		result, err := handler(context.Background(), command.Caller{}, json.RawMessage(raw))
		return or(fmt.Sprint(result), err)
	}, "", " ", "null", "{}", `{"bot":"b","description":"","instructions":null,"model":null}`, `{"bot":"b","colour":"red"}`)
	ask("command.json_argument", func(raw string) string {
		handler := command.Typed(func(_ context.Context, _ command.Caller, args command.AutomationRunArgs) (any, error) {
			return string(args.Input), nil
		})
		result, err := handler(context.Background(), command.Caller{}, json.RawMessage(raw))
		return or(fmt.Sprint(result), err)
	}, "{}", `{"input":null}`, `{"input": {"b":1.0, "a":12345678901234567890123}}`)
}

func askProcesses(t *testing.T, ask func(string, func(string) string, ...string)) {
	ask("buildinfo.patched", func(string) string {
		slot := make([]byte, 4096)
		copy(slot, "attn-buildinfo-slot-v1:\x9f\x2c\xd4\x71\x08\xe3\x55\xb6\x1a")
		patched, err := buildinfo.Patch(slot, buildinfo.Override{Version: "1.2.3", Channel: "beta", BuildTime: "then", SourceFingerprint: "tree:abc", GitCommit: "c0", SnapshotFormat: "7", RepositoryPath: "/rpo"})
		if err != nil {
			t.Fatal(err)
		}
		return hex.EncodeToString(patched[:128])
	}, "")
	ask("logging.truncated", func(string) string {
		t.Setenv("DEBUG", "")
		path := filepath.Join(t.TempDir(), "daemon.log")
		var old strings.Builder
		for n := range 1_400_000 {
			fmt.Fprintf(&old, "line %09d\n", n)
		}
		if err := os.WriteFile(path, []byte(old.String()), 0o600); err != nil {
			t.Fatal(err)
		}
		logger, err := logging.New(path)
		if err != nil {
			t.Fatal(err)
		}
		defer logger.Close()
		logger.Info("one\n")
		logger.Error("two")
		logger.Debug("three")
		raw, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		lines := strings.Split(strings.TrimSuffix(string(raw), "\n"), "\n")
		told := func(line string) string {
			_, rest, _ := strings.Cut(line, "] ")
			return rest
		}
		last := len(lines) - 1
		return fmt.Sprintf("%s|%s|%s|%s|%d lines|%d bytes", told(lines[0]), lines[1], told(lines[last-1]), told(lines[last]), len(lines), len(raw))
	}, "")
}

func askProxies(ask asker) {
	var questions []string
	settings := []string{
		"http://web:3128|https://user:p%40ss@secure:3129|", "socks5://sock:1081|web:8080|", "|socks5h://sock:1081|", "bad url%|http://web:3128|*", "http://web:3128||",
		"http://web:3128|http://web:3128| Cloud.Test , .inner.test:8443,*.wild.test,192.0.2.0/24,198.51.100.7:8080,[2001:db8::1]:443,2001:db8:1::/48,::ffff:203.0.113.9,:99,bad/33",
		"http://web:3128||::ffff:192.0.2.0/120,::ffff:10.0.0.0/90", "http://web:3128||::ffff:0.0.0.0/96", "http://web:3128||::/0",
	}
	for _, setting := range settings {
		for _, url := range []string{
			"http://cloud.test/x", "https://cloud.test/x", "https://sub.cloud.test", "https://mycloud.test", "https://inner.test:8443", "https://a.inner.test:8443", "https://a.inner.test",
			"http://wild.test", "http://a.wild.test", "http://localhost:4300", "http://127.0.0.1:4300", "http://127.9.9.9", "https://[::1]:9", "http://192.0.2.200", "http://192.0.3.1", "http://198.51.100.7:8080",
			"http://198.51.100.7", "https://[2001:db8::1]", "http://[2001:db8::1]:81", "http://[2001:db8:1:2::3]", "http://203.0.113.9", "http://[::ffff:192.0.2.5]", "http://10.0.0.1", "ftp://cloud.test",
		} {
			questions = append(questions, setting+"|"+url)
		}
	}
	ask("http.proxies", func(question string) string {
		asked := strings.Split(question, "|")
		config := httpproxy.Config{HTTPProxy: asked[0], HTTPSProxy: asked[1], NoProxy: asked[2]}
		to, _ := url.Parse(asked[3])
		proxy, err := config.ProxyFunc()(to)
		if err != nil {
			return "error: " + err.Error()
		}
		if proxy == nil {
			return "none"
		}
		password, _ := proxy.User.Password()
		return strings.Join([]string{proxy.Scheme, proxy.Host, proxy.User.Username(), password}, " ")
	}, questions...)
}
