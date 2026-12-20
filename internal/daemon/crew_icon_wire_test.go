package daemon_test

import (
	"bytes"
	"encoding/base64"
	"image/png"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

func setCrewIcon(t *testing.T, cli *client.Client, member, icon string) (*protocol.CrewMember, error) {
	t.Helper()
	return cli.CrewSetMessage(protocol.CrewSetMessage{Member: member, Icon: protocol.Ptr(icon)})
}

func TestACrewMemberKeepsTheIconItWasGivenUntilItIsCleared(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	chief := profileChief(t, w)

	for _, step := range []struct{ member, icon, want string }{
		{chief.ID, "🦉", "🦉"},
		{"keel", " Spark ", "spark"},
		{"alder", "👩🏽‍🚀", "👩🏽‍🚀"},
	} {
		set, err := setCrewIcon(t, cli, step.member, step.icon)
		if err != nil {
			t.Fatalf("set %s's icon to %q: %v", step.member, step.icon, err)
		}
		if got := protocol.Deref(set.Icon); got != step.want {
			t.Errorf("set %s's icon to %q answered %q, want %q", step.member, step.icon, got, step.want)
		}
		if got := protocol.Deref(crewRosterMember(t, cli, step.member).Icon); got != step.want {
			t.Errorf("roster %s icon = %q, want %q", step.member, got, step.want)
		}
	}

	for _, refused := range []string{"owl", "ab🦉", "sun"} {
		_, err := setCrewIcon(t, cli, "keel", refused)
		crewErrorContains(t, err, "is not an icon", "layers")
	}
	if got := protocol.Deref(crewRosterMember(t, cli, "keel").Icon); got != "spark" {
		t.Errorf("a refused icon left keel with %q, want spark", got)
	}

	if _, err := setCrewIcon(t, cli, "keel", ""); err != nil {
		t.Fatalf("clear keel's icon: %v", err)
	}
	if got := crewRosterMember(t, cli, "keel").Icon; got != nil {
		t.Errorf("a cleared icon left keel with %q, want none", *got)
	}
	_, err := cli.CrewSetMessage(protocol.CrewSetMessage{Member: "keel", Icon: protocol.Ptr("🦉"), Home: protocol.Ptr(w.Path("elsewhere"))})
	crewErrorContains(t, err, "--home is a change of its own")
}

const drawnIcon = `<svg viewBox="0 0 10 10"><script>alert(1)</script><circle cx="5" cy="5" r="4" fill="#a60"/></svg>`

func TestACrewMemberDrawnAsAnSVGKeepsOnlyTheDrawingUntilAnIconReplacesIt(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	if _, err := setCrewIcon(t, cli, "keel", "bug"); err != nil {
		t.Fatal(err)
	}
	drawn, err := cli.CrewSetMessage(protocol.CrewSetMessage{Member: "keel", IconSvg: protocol.Ptr(drawnIcon)})
	if err != nil {
		t.Fatalf("draw keel: %v", err)
	}
	svg := protocol.Deref(drawn.IconSvg)
	if drawn.Icon != nil || !strings.Contains(svg, "<circle") || strings.Contains(svg, "script") {
		t.Errorf("drawn keel = icon %v svg %q, want the circle alone and no icon", drawn.Icon, svg)
	}
	_, err = cli.CrewSetMessage(protocol.CrewSetMessage{Member: "keel", IconSvg: protocol.Ptr(`<svg><circle r="1"/></svg>`)})
	crewErrorContains(t, err, "needs a viewBox")
	_, err = cli.CrewSetMessage(protocol.CrewSetMessage{Member: "keel", IconSvg: protocol.Ptr(`<svg viewBox="0 0 100 100"><text y=".9em" font-size="90">🦉</text></svg>`)})
	crewErrorContains(t, err, "nothing in it draws", "convert <text> to paths")
	_, err = cli.CrewSetMessage(protocol.CrewSetMessage{Member: "keel", Icon: protocol.Ptr("bug"), IconSvg: protocol.Ptr(drawnIcon)})
	crewErrorContains(t, err, "not both")
	if got := crewRosterMember(t, cli, "keel"); protocol.Deref(got.IconSvg) != svg {
		t.Errorf("refused changes left keel drawn as %q, want %q", protocol.Deref(got.IconSvg), svg)
	}
	if _, err := setCrewIcon(t, cli, "keel", "🦉"); err != nil {
		t.Fatal(err)
	}
	if got := crewRosterMember(t, cli, "keel"); got.IconSvg != nil || protocol.Deref(got.Icon) != "🦉" {
		t.Errorf("an emoji after the drawing left icon %v svg %v, want 🦉 alone", got.Icon, got.IconSvg)
	}
}

func TestASVGThatCrashesTheRendererIsRefusedAndTheDaemonStaysUp(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	if _, err := setCrewIcon(t, cli, "keel", "bug"); err != nil {
		t.Fatal(err)
	}
	nestedShapeUsedTwice := `<svg viewBox="0 0 24 24"><defs><g><circle id="eye" cx="5" cy="5" r="3"/></g></defs><use href="#eye"/><use href="#eye" x="10"/></svg>`
	_, err := cli.CrewSetMessage(protocol.CrewSetMessage{Member: "keel", IconSvg: protocol.Ptr(nestedShapeUsedTwice)})
	crewErrorContains(t, err, "attn cannot draw this SVG")
	if got := crewRosterMember(t, cli, "keel"); protocol.Deref(got.Icon) != "bug" || got.IconSvg != nil {
		t.Errorf("a refused drawing left keel with icon %v svg %v, want bug alone", got.Icon, got.IconSvg)
	}
}

func drawKeel(t *testing.T, cli *client.Client, svg string) string {
	t.Helper()
	drawn, err := cli.CrewSetMessage(protocol.CrewSetMessage{Member: "keel", IconSvg: protocol.Ptr(svg)})
	if err != nil {
		t.Fatalf("draw keel as %s: %v", svg, err)
	}
	return protocol.Deref(drawn.IconSvg)
}

func TestACrewMemberDrawingKeepsTheColorsItsStyleAttributesName(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	svg := drawKeel(t, w.Client(), `<svg viewBox="0 0 10 10"><rect width="8" height="8" fill="#123456" style="fill: #ff8800 !important; fill:color(display-p3 1 0.5 0); stroke:transparent; clip-path:url(https://evil.example/c)"/></svg>`)
	if !strings.Contains(svg, `fill="#ff8800"`) || !strings.Contains(svg, `stroke="none"`) || strings.Contains(svg, "#123456") || strings.Contains(svg, "evil.example") {
		t.Errorf("keel's styled drawing = %q, want the style's readable fill over the attribute's, no stroke and no outside reference", svg)
	}
}

func TestACrewMemberDrawingTakesCurrentColorFromItsColorOrAGreyBothThemesShow(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	svg := drawKeel(t, w.Client(), `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor"><circle cx="12" cy="12" r="10"/><g style="color:#cc0000"><path d="M4 4h16v16z" fill="currentColor"/></g></svg>`)
	if !strings.Contains(svg, `stroke="#808080"`) || !strings.Contains(svg, `fill="#cc0000"`) || strings.Contains(svg, "currentColor") {
		t.Errorf("keel's drawing = %q, want grey where no color is named and the group's color inside it", svg)
	}
}

func TestACrewMemberDrawingMayNameAGradientDefinedAfterTheShape(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	svg := drawKeel(t, w.Client(), `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="url(#late)"/><defs><linearGradient id="late"><stop offset="0" stop-color="#ff8800"/></linearGradient></defs></svg>`)
	if !strings.Contains(svg, `fill="url(#late)"`) || !strings.Contains(svg, `stop-color="#ff8800"`) {
		t.Errorf("keel's drawing = %q, want the circle still painted with the gradient", svg)
	}
}

func TestHomeGatewayShowsEachCrewMembersIcon(t *testing.T) {
	inProcess(t, needsPhoneStream)
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	chief := profileChief(t, w)
	for member, icon := range map[string]string{chief.ID: "🦉", "keel": "bug"} {
		if _, err := setCrewIcon(t, cli, member, icon); err != nil {
			t.Fatal(err)
		}
	}
	compactArcs := `<svg viewBox="0 0 24 24"><path d="M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/></svg>`
	if _, err := cli.CrewSetMessage(protocol.CrewSetMessage{Member: "alder", IconSvg: protocol.Ptr(compactArcs)}); err != nil {
		t.Fatal(err)
	}
	keel := startCrew(t, cli, "keel", "")
	w.Launched(string(keel.SessionID))

	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.hello(homegateway.APIVersion)
	frame := phone.sessionsFrameUntil(func(homegateway.HomeGatewaySessions) bool { return true })

	if session, ok := sessionOfMember(frame, "keel"); !ok || protocol.Deref(session.CrewMemberIcon) != "bug" {
		t.Errorf("Keel's session = %+v, want it marked with the bug icon", session)
	}
	between := map[string]*string{}
	for _, member := range frame.CrewBetweenSessions {
		between[member.CrewMember] = member.CrewMemberIcon
		if member.CrewMember == "alder" {
			picture, err := base64.StdEncoding.DecodeString(protocol.Deref(member.CrewMemberIconPng))
			decoded, decodeErr := png.Decode(bytes.NewReader(picture))
			if err != nil || decodeErr != nil || decoded.Bounds().Dx() != crew.IconPNGSide {
				t.Fatalf("Alder's drawing reached the phone as %d bytes (%v, %v), want a %d pixel PNG", len(picture), err, decodeErr, crew.IconPNGSide)
			}
			if _, _, _, alpha := decoded.At(crew.IconPNGSide/2, crew.IconPNGSide/2).RGBA(); alpha == 0 {
				t.Error("Alder's circle of compact arcs reached the phone blank")
			}
		}
	}
	if got := protocol.Deref(between[chief.ID]); got != "🦉" {
		t.Errorf("the Chief between sessions has icon %q, want 🦉", got)
	}
	if got, listed := between["trellis"]; !listed || got != nil {
		t.Errorf("Trellis between sessions is listed %t with icon %v, want it listed with none", listed, got)
	}

	if _, err := setCrewIcon(t, cli, chief.ID, ""); err != nil {
		t.Fatal(err)
	}
	phone.sessionsFrameUntil(func(frame homegateway.HomeGatewaySessions) bool {
		for _, member := range frame.CrewBetweenSessions {
			if member.CrewMember == chief.ID {
				return member.CrewMemberIcon == nil
			}
		}
		return false
	})
}
