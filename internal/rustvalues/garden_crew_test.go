package rustvalues

import (
	"encoding/base64"
	"fmt"
	"math/rand/v2"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/protocol"
)

var icons = []string{
	`<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 24 24" onload="alert(1)">
<title>Owl &amp; "friend"</title>
<script>alert(1)</script>
<style>circle { fill: url(https://evil.example/x) }</style>
<foreignObject><div>hi</div></foreignObject>
<image href="https://evil.example/owl.png" width="24" height="24"/>
<defs><linearGradient id="g"><stop offset="0" stop-color="#a60"/></linearGradient></defs>
<circle cx="12" cy="12" r="10" fill="url(#g)" stroke="url(https://evil.example/s)" onclick="x()"/>
<use xlink:href="https://evil.example/a.svg#b"/>
<use href="#g"/>
<a href="javascript:alert(1)"><path d="M4 4h16"/></a>
</svg>`,
	`<svg viewBox="0 0 24 24"><rect width="24" height="24" fill="#f00"/></svg>`,
	`<svg viewBox="0 0 24 24"><rect x="4" y="6" width="10" height="8" rx="2" fill="purple" stroke="navy" stroke-width="2"/></svg>`,
	`<svg viewBox="0 0 24 24" color="teal"><path d="M4 4h16v16H4z" fill="currentColor"/></svg>`,
	`<svg viewBox="0 0 24 24"><g color="red"><path d="M4 4h16v16H4z" fill="none" stroke="currentColor" stroke-width="3" stroke-linejoin="round"/></g></svg>`,
	`<svg viewBox="0 0 24 24"><path d="M3 12a9 9 0 1118 0 9 9 0 01-18 0z" fill="rgb(10%, 20, 200)"/></svg>`,
	`<svg viewBox="0 0 24 24"><path d="M3 12a9 9 0 0118 0" fill="none" stroke="#123456" stroke-width="2" stroke-linecap="round"/></svg>`,
	`<svg viewBox="0 0 48 24"><circle cx="24" cy="12" r="12" fill="hsl(120, 50%, 50%)"/></svg>`,
	`<svg viewBox="-10 -10 20 20" width="100" height="10"><circle r="8" fill="rgba(255,0,0,0.5)"/></svg>`,
	`<svg viewBox="0 0 24 24"><defs><linearGradient id="grad" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><rect width="24" height="24" fill="url('#grad') #0f0"/></svg>`,
	`<svg viewBox="0 0 24 24"><rect width="24" height="24" fill="url(#late)"/><radialGradient id="late" cx="0.5" cy="0.5" r="0.5"><stop offset="0%" stop-color="white"/><stop offset="100%" stop-color="black"/></radialGradient></svg>`,
	`<svg viewBox="0 0 24 24"><linearGradient id="x"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="24" height="24" style="fill: URL(&quot;#x&quot;) ; stroke: lime !important; stroke-width:4;font:3px a"/></svg>`,
	`<svg viewBox="0 0 24 24"><defs><path id="p" d="M2 2h20v20z"/></defs><use href="#p"/></svg>`,
	`<svg viewBox="0 0 24 24"><symbol id="s"><circle cx="12" cy="12" r="10"/></symbol><use href="#s"/></svg>`,
	`<svg viewBox="0 0 24 24"><polygon points="12,2 22,22 2,22" fill="orange"/><polyline points="2 2 6 6 10 2" fill="none" stroke="black"/><line x1="0" y1="24" x2="24" y2="0" stroke="gray"/><ellipse cx="6" cy="18" rx="4" ry="2" fill="yellow"/></svg>`,
	`<svg viewBox="0 0 24 24"><g transform="translate(12 12) rotate(45)"><rect x="-5" y="-5" width="10" height="10" fill="green"/></g></svg>`,
	`<svg viewBox="0 0 24 24"><g fill="blue" opacity="0.5"><rect width="12" height="12"/><rect x="12" y="12" width="12" height="12" fill-opacity="0.5"/></g></svg>`,
	`<svg viewBox="0 0 24 24"><path fill-rule="evenodd" d="M2 2h20v20H2zM8 8h8v8H8z"/></svg>`,
	`<svg viewBox="0 0 24 24" preserveAspectRatio="none"><path d="M12 2C6 2 2 6 2 12s4 10 10 10 10-4 10-10S18 2 12 2q-3 5 0 10t0 5" stroke="maroon" stroke-dasharray="2 1" fill="transparent"/></svg>`,
	`<svg viewBox="0 0 24 24"><rect width="24" height="24" fill="url('#grad&quot;)" stroke="url(#g) url(https://evil.example/x)" clip-path="url('#c') #ff0000"/></svg>`,
	`<svg:svg xmlns:svg="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><svg:circle cx="12" cy="12" r="6"/><other:circle xmlns:other="urn:x" r="9"/></svg:svg>`,
	`<svg viewBox="0 0 24 24"><clipPath id="c"><circle cx="12" cy="12" r="6"/></clipPath><mask id="m"><rect width="9" height="9" fill="white"/></mask><rect width="24" height="24" fill="red" clip-path="url(#c)"/><g style="mask:url(#m)"><circle cx="12" cy="12" r="5"/></g></svg>`,
	`<svg viewBox="-4-4 8 .8e1"><circle r="3"/></svg>`,
	`<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd"><!-- a comment --><svg viewBox="0 0 24 24"><desc><![CDATA[a < b]]></desc><circle cx="12" cy="12" r="6"/></svg>`,
}

var refusedIcons = []string{
	"", " ", "<svg", "<svg>", "<svg/>", "text", `<svg viewBox="0 0 1 1">`, `<svg viewBox="0 0 1 1"/>`, `<svg viewBox="0 0 1 1"/><svg viewBox="0 0 1 1"/>`, `<html><svg viewBox="0 0 1 1"/></html>`, `<svg viewBox="0 0 1 1"></g>`, `<svg viewBox="0 0 1 1"><g></svg>`, "</svg>",
	`<x:svg viewBox="0 0 1 1"/>`, `<svg xmlns="urn:x" viewBox="0 0 1 1"><circle r="1"/></svg>`, `<svg viewBox="0 0 0 0"><circle r="4"/></svg>`, `<svg viewBox="0 0 24"><circle r="4"/></svg>`, `<svg viewBox=""><circle r="4"/></svg>`, `<svg viewBox="a b c d"><circle r="4"/></svg>`, `<svg viewBox="0 0 inf inf"><circle r="4"/></svg>`, `<svg viewBox="0 0 -4 4"><circle r="4"/></svg>`,
	`<!DOCTYPE svg [<!ENTITY x "y">]><svg viewBox="0 0 1 1">&x;</svg>`, `<svg viewBox="0 0 1 1">&#0;</svg>`, `<svg viewBox="0 0 1 1">&#xZ;</svg>`, `<svg viewBox="0 0 1 1">& </svg>`, `<svg viewBox="0 0 1 1">&amp</svg>`, `<svg viewBox="0 0 1 1">&#x110000;</svg>`, `<svg viewBox="0 0 1 1">]]></svg>`,
	`<svg viewBox=0><circle r="4"/></svg>`, `<svg viewBox><circle r="4"/></svg>`, `<svg viewBox="<"/>`, `<svg viewBox="0 0 1 1" /x>`, `<svg viewBox="0 0 1 1"><a:b:c/></svg>`, `<svg viewBox="0 0 1 1"><1/></svg>`, `<svg viewBox="0 0 1 1" 1="2"/>`, "<svg viewBox=\"0 0 1 1\">\x01</svg>",
	`<?xml version="1.1"?><svg viewBox="0 0 1 1"/>`, `<?xml version="1.0" encoding="latin-1"?><svg viewBox="0 0 1 1"/>`, `<?xml version='1.0' encoding='utf-8'?><svg viewBox="0 0 1 1"/>`, `<? x?><svg/>`, `<?xml`, `<!- -><svg/>`, `<!-- a -- b --><svg/>`, `<!-- a`, `<![CDAT[`, `<svg viewBox="0 0 1 1"><![CDATA[x</svg>`, `<!DOCTYPE`,
	`<svg viewBox="0 0 24 24"><defs><clipPath id="c"><rect width="24" height="24"/></clipPath></defs><text>A</text></svg>`, `<svg viewBox="0 0 24 24"><symbol id="s"><rect width="24" height="24"/></symbol></svg>`, `<svg viewBox="0 0 24 24"><defs><clipPath id="c"><rect width="24" height="24"/></clipPath></defs><use href="#c"/></svg>`,
	`<svg viewBox="0 0 24 24"><defs><use id="a" href="#b"/><use id="b" href="#a"/></defs><use href="#a"/></svg>`, "<svg viewBox=\"0 0 1 1\">\n\n<g>\n</svg>", `<svg viewBox="0 0 1 1"></svg x>`, `<svg viewBox="0 0 1 1"></>`, `<`, `</`, `<svg viewBox="0 0 1 1" a:b:c="d"/>`,
}

func askCrew(t *testing.T, ask asker) {
	ask("crew.icon_picture", func(raw string) string {
		drawn, err := crew.ParseIconSVG(raw)
		if err != nil {
			return "error: " + err.Error()
		}
		return drawn.SVG + "\n" + base64.StdEncoding.EncodeToString(drawn.PNG)
	}, icons...)
	ask("crew.icon_refused", func(raw string) string {
		drawn, err := crew.ParseIconSVG(raw)
		if err != nil {
			return "error: " + err.Error()
		}
		return "drawn: " + drawn.SVG
	}, append(refusedIcons, "\xef\xbb\xbf"+icons[1])...)
	large := `<svg viewBox="0 0 1 1">` + strings.Repeat(" ", crew.MaxIconSVGBytes) + `</svg>`
	ask("crew.icon_large", func(string) string {
		_, err := crew.ParseIconSVG(large)
		return err.Error()
	}, "")
	paints := []string{"red", "RED", "none", "None", "", "transparent", "inherit", "currentcolor", "#fff", "#ffff", "#12345g", "#ABCDEF", "rgb(1,2,3)", "rgb(1,2)", "rgb(1 2 3)", "rgb(1%,2 %,300)", "rgb(1.5,2,3)", "rgb(+1,-2,3", "rgba(1,2,3,.5)", "rgba(1,2,3,50%)", "rgba(1,2,3)", "rgba(1,2,3,x)", "hsl(1,2%,3%)", "hsl(1.5,2,3)", "hsl(1,2,3)", "hsl(1,2,%)", "lab(1 2 3)", "url(#a)", "URL( '#a' ) red", "url(#a) blurple", "url(#a", "url(#é1)", "url(#a b)", "url(x#a)", "url(\"#a\")none", "url(#)", "context-fill", "rebeccapurple"}
	ask("crew.icon_paint", func(paint string) string {
		var told []string
		for _, svg := range []string{`<svg viewBox="0 0 9 9"><path style="fill:%s;color:%[1]s;stop-color:%[1]s"/></svg>`, `<svg viewBox="0 0 9 9"><path fill="%s" clip-path="%[1]s"/></svg>`} {
			drawn, err := crew.ParseIconSVG(fmt.Sprintf(svg, strings.ReplaceAll(paint, `"`, "&quot;")))
			told = append(told, or(drawn.SVG, err))
		}
		return strings.Join(told, "\n")
	}, paints...)
	arcs := []string{"M3 12a9 9 0 11-18 0", "M3 12A9 9 0 0121 12 9 9 0 013 12z", "M3 3a.9.9 0 011e1.5l4 4", "M3,3A9,9,-30,0,1,21,12", "M2 12a10 10 0 0 1 20 M4 4h16", "M2 2a10 10 0 2 0 5 5", "M2 2a9 9 0 0 1 8 8 9 9 0 0 1 18 L4 4z", "a", "A1", "M1 1a1 1 0 00\n1 1e2", "M0 0a1e0 1.5. 0 1,1 +2-3Z", "aaA"}
	ask("crew.icon_arcs", func(path string) string {
		drawn, err := crew.ParseIconSVG(`<svg viewBox="0 0 24 24"><path d="` + path + `"/></svg>`)
		return or(drawn.SVG, err)
	}, arcs...)
	ask("crew.icon", func(raw string) string { return kept(crew.ParseIcon(raw)) },
		"", "  ", "Bug", " SPARK ", "owl", "A", "🦉", "🦉 owl", "❤️", "🇵🇹", "👨‍👩‍👧‍👦", "👩🏽‍💻", "日本", "^", "`", "©", "¨", "\xe2\x80\x8d", strings.Repeat("🦉", 16), strings.Repeat("🦉", 17), "1️⃣", "\xf0\x9f\xab\xaa", "\xf0\x9f\x9b\x98")
	names := []string{"", " ", "trellis", "Trellis", "a", "1a", "a-b", "a_b", "é", "attn", "Attn", "chief", "Chief", " chief ", "CHIEF", "user", "You", "a-abc123", "A-ABCDEF", "a-abc12", strings.Repeat("a", 40), strings.Repeat("a", 41), "straße", "ßa", "s-", "-a", "member:trellis"}
	taken := map[string]bool{"Trellis": true, "Trellis-2": true, strings.Repeat("a", 40): true, "é": true}
	ask("crew.names", func(name string) string {
		return strings.Join([]string{verdict(crew.ValidateID(name)), verdict(crew.ValidateName(name)), verdict(crew.ValidateChiefName(name)), strconv.Quote(crew.DisplayName(name)), strconv.Quote(crew.NameFromKey(name)), strconv.Quote(crew.UnusedName(name, func(name string) bool { return taken[name] }))}, "\n")
	}, names...)
	members := []crew.Member{{ID: "trellis", Name: "Trellis", ProfileID: "p-1"}, {ID: "keel", Name: "Straße", ProfileID: "p-1"}, {ID: "attn-1", Name: "", ProfileID: "p-1"}}
	ask("crew.resolve", func(ref string) string {
		found, ok := crew.Resolve(ref, members)
		keyed, held := crew.Keyed(ref, members)
		return fmt.Sprint(found.ID, ok, keyed.ID, held)
	}, "trellis", " TRELLIS ", "member:trellis", "member:KEEL", "member:", "keel", "straße", "STRASSE", "ſtraße", "", "attn-1", "member:attn-1")
	ask("crew.stored_member", func(raw string) string {
		member, err := crew.Decode([]byte(raw))
		if err != nil {
			return "error"
		}
		again, err := member.Encode()
		pending, ok := member.PendingOnboarding()
		letter, filed := member.FiledLetterFor("one")
		_, filedByNobody := member.FiledLetterFor("")
		return strings.Join([]string{or(string(again), err), fmt.Sprintf("%q %v %q %v %v %v", pending, ok, letter, filed, filedByNobody, member.InDataDir()), member.HomeDir("/data"), member.CharterPath("/data/"), strconv.Quote(member.Harness()), string(member.SessionKind())}, "\n")
	}, "", "{}", "null", "[]", `{"id":"trellis","cwd":"/w","agent":" Claude ","model":"m","effort":"high","awareness_dirs":["/a"],"binding_session":"one","letter_file":"/l.md","letter_session":"one"}`, `{"id":"trellis","home_dir":"/h/t/","kind":"chat","icon":"bug","icon_svg":"<svg/>","icon_png":"AAEC","switching_session":"two","first_day":{"onboarding":"tour","previous_chief":"zero"}}`,
		`{"id":"trellis","awareness_dirs":null,"first_day":{},"icon_png":null,"letter_session":"one"}`, `{"first_day":{"onboarding":"other"},"icon_png":""}`, `{"id":"trellis","profile_id":"p-2"}`, `{"icon_png":"!"}`, `{"icon_png":"AA==\n"}`, `{"id":3}`)
	ask("crew.members_schema", func(string) string { return describedSchemas(crew.MembersSchema()) }, "")
	long := strings.Repeat("日", 30000)
	ask("crew.priming", func(question string) string {
		priming := read[crew.Priming](question)
		if priming.Handoff == "long" {
			priming.Handoff = long
		}
		cut := func(text string) string { return strings.ReplaceAll(text, strings.Repeat("日", 390), "…") }
		return cut(priming.Block()) + "\n====\n" + cut(priming.GardenSection()) + fmt.Sprint("\n", crew.CharterWritten(priming.Charter))
	}, each(60, 30, aPriming)...)
	ask("crew.handoff_names", func(question string) string {
		names := read[[]string](question)
		crew.SortHandoffNames(names)
		return jsonOf(names)
	}, `[]`, `["2026-08-13T22-20Z-a.md","2026-08-14T01-00Z-a.md","2025-01-01T00-00Z-b.md"]`)
	askHandoffs(t, ask)
}

func aPriming(r *rand.Rand) crew.Priming {
	priming := crew.Priming{
		Member: pick("trellis", "trellis", "trellis", " ")(r), Name: pick("Trellis", "")(r), HomeDir: pick("/homes/trellis", "/homes/trellis/", "")(r), CharterPath: "/x", CWD: pick("", " /w ")(r), AwarenessDirs: some(r, 3, "/a", " /b ", "", "/c"), Chief: r.IntN(3) == 0, NotebookRoot: pick("", "/nb")(r),
		PreviousChief: pick("", "session one")(r), Onboarding: pick[protocol.OnboardingPath]("", "", "full", "tour")(r), AgentTools: r.IntN(2) == 0, Charter: pick("", " \n", "I keep the gate.")(r), Handoff: pick("", " Where I left off. ", "long")(r), HandoffName: pick("", "2026-08-13T22-20Z-trellis.md")(r),
		OlderHandoffs: some(r, 3, "b.md", "a.md", " "), GardenRead: r.IntN(4) != 0,
	}
	for i := range r.IntN(4) {
		priming.Held = append(priming.Held, crew.HeldSeed{ID: seedID(i), Slug: fmt.Sprint("seed-", i), Title: "Mend <it>", Handoff: pick("", " It stands. ", strings.Repeat("日", 700), strings.Repeat("x", 1200))(r)})
	}
	priming.HeldTotal = len(priming.Held) + pick(0, 0, 7)(r)
	for i := range r.IntN(3) {
		priming.Plots = append(priming.Plots, crew.PlotReady{ID: seedID(i + 5), Slug: fmt.Sprint("plot-", i), Title: "Plot", Ready: i})
	}
	return priming
}

func askHandoffs(t *testing.T, ask asker) {
	ask("crew.handoff_note", func(note string) string { return verdict(crew.ValidateHandoffNote(note)) }, "", " \n", "Hello", strings.Repeat("x", 64000), strings.Repeat("x", 64001))
	ask("crew.handoff", func(question string) string {
		session, note := two(question)
		home := t.TempDir()
		path, err := crew.FileHandoff(home, "trellis", note, gardenNow, protocol.SessionID(session))
		if err != nil {
			return strings.ReplaceAll(err.Error(), home, "HOME")
		}
		told := filepath.Base(path)[:len("2026-12-24T09-30Z-trellis_15.250000000-")] + "\n"
		entries, _ := os.ReadDir(filepath.Dir(path))
		for _, entry := range entries {
			info, _ := entry.Info()
			raw, _ := os.ReadFile(filepath.Join(filepath.Dir(path), entry.Name()))
			told += fmt.Sprintf("%s %v %q\n", strings.ReplaceAll(entry.Name(), filepath.Base(path), "LETTER"), info.Mode(), raw)
		}
		filedBy, err := crew.HandoffSession(path)
		return told + or(string(filedBy), err)
	}, "one|Hello", "|Hello\n", "a\"<b>|Hello\n\n", "one| ")
	homes := t.TempDir()
	for _, home := range []string{"trellis", "keel", "Bad", "attn", "empty", "é"} {
		if err := os.MkdirAll(filepath.Join(homes, home), 0o755); err != nil {
			t.Fatal(err)
		}
		if home != "empty" {
			if err := os.WriteFile(filepath.Join(homes, home, crew.CharterFileName), []byte("x"), 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
	if err := os.WriteFile(filepath.Join(homes, "file"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	ask("crew.homes", func(below string) string {
		var told []string
		members, err := crew.ScanHomes(filepath.Join(homes, below), func(format string, args ...any) { told = append(told, fmt.Sprintf(format, args...)) })
		for _, member := range members {
			told = append(told, member.ID)
		}
		return strings.ReplaceAll(or(strings.Join(told, "\n"), err), homes, "HOMES")
	}, "", "absent", "file", "empty")
}
