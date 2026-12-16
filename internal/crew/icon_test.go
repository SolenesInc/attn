package crew

import (
	"bytes"
	"image/png"
	"os"
	"regexp"
	"slices"
	"strings"
	"testing"
)

func TestBuiltinIconsAreTheIconsTheMacAppDrawsByName(t *testing.T) {
	source, err := os.ReadFile("../../native/crates/attn-app/src/desktop/role_icon.rs")
	if err != nil {
		t.Fatal(err)
	}
	var drawn []string
	for _, match := range regexp.MustCompile(`\(\s*"([a-z]+)",\s*stroked!`).FindAllSubmatch(source, -1) {
		drawn = append(drawn, string(match[1]))
	}
	if !slices.Equal(drawn, BuiltinIcons) {
		t.Errorf("role_icon.rs draws %q, BuiltinIcons names %q", drawn, BuiltinIcons)
	}
}

func TestParseIconTakesANamedIconOrOneEmoji(t *testing.T) {
	for raw, want := range map[string]string{"": "", "  ": "", "Bug": "bug", "🦉": "🦉", "❤️": "❤️", "🇵🇹": "🇵🇹", "👨‍👩‍👧‍👦": "👨‍👩‍👧‍👦"} {
		if got, err := ParseIcon(raw); err != nil || got != want {
			t.Errorf("ParseIcon(%q) = %q, %v, want %q", raw, got, err, want)
		}
	}
	for _, raw := range []string{"owl", "A", "🦉 owl", "日本", "^", "`"} {
		if got, err := ParseIcon(raw); err == nil {
			t.Errorf("ParseIcon(%q) = %q, want a refusal", raw, got)
		}
	}
}

const owlSVG = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 24 24" onload="alert(1)">
<title>Owl</title>
<script>alert(1)</script>
<style>circle { fill: url(https://evil.example/x) }</style>
<foreignObject><div>hi</div></foreignObject>
<image href="https://evil.example/owl.png" width="24" height="24"/>
<defs><linearGradient id="g"><stop offset="0" stop-color="#a60"/></linearGradient></defs>
<circle cx="12" cy="12" r="10" fill="url(#g)" stroke="url(https://evil.example/s)" onclick="x()"/>
<use xlink:href="https://evil.example/a.svg#b"/>
<use href="#g"/>
<a href="javascript:alert(1)"><path d="M4 4h16"/></a>
</svg>`

func TestParseIconSVGKeepsOnlyWhatDrawsInsideTheFile(t *testing.T) {
	drawing, err := ParseIconSVG(owlSVG)
	if err != nil {
		t.Fatal(err)
	}
	for _, gone := range []string{"script", "alert", "style", "foreignObject", "<image", "evil.example", "onclick", "onload", "javascript", "<a", "M4 4h16"} {
		if strings.Contains(drawing.SVG, gone) {
			t.Errorf("the kept SVG still holds %q:\n%s", gone, drawing.SVG)
		}
	}
	for _, kept := range []string{`viewBox="0 0 24 24"`, `fill="url(#g)"`, `<use href="#g">`, "<title>Owl</title>", `stop-color="#a60"`} {
		if !strings.Contains(drawing.SVG, kept) {
			t.Errorf("the kept SVG lost %q:\n%s", kept, drawing.SVG)
		}
	}
	picture, err := png.Decode(bytes.NewReader(drawing.PNG))
	if err != nil {
		t.Fatalf("the phone's PNG does not decode: %v", err)
	}
	if size := picture.Bounds().Size(); size.X != IconPNGSide || size.Y != IconPNGSide {
		t.Errorf("the phone's PNG is %v, want %d square", size, IconPNGSide)
	}
	if _, _, _, alpha := picture.At(IconPNGSide/2, IconPNGSide/2).RGBA(); alpha == 0 {
		t.Error("the phone's PNG is empty where the circle is")
	}
}

func TestParseIconSVGRefusesWhatIsNoIcon(t *testing.T) {
	for name, raw := range map[string]string{
		"no viewBox": `<svg xmlns="http://www.w3.org/2000/svg"><circle r="4"/></svg>`,
		"not svg":    `<html><svg viewBox="0 0 1 1"/></html>`,
		"not xml":    `<svg viewBox="0 0 1 1">`,
		"empty":      ``,
		"too large":  `<svg viewBox="0 0 1 1">` + strings.Repeat(" ", MaxIconSVGBytes) + `</svg>`,
		"an entity":  `<!DOCTYPE svg [<!ENTITY x "y">]><svg viewBox="0 0 1 1">&x;</svg>`,
		"empty area": `<svg viewBox="0 0 0 0"><circle r="4"/></svg>`,
	} {
		if drawing, err := ParseIconSVG(raw); err == nil {
			t.Errorf("%s: kept %q, want a refusal", name, drawing.SVG)
		}
	}
}

func TestParseIconSVGSpacesArcFlagsWithoutChangingWhatAPathDraws(t *testing.T) {
	for d, want := range map[string]string{
		"M3 12a9 9 0 11-18 0":                   "M3 12a 9 9 0 1 1 -18 0",
		"M3 12A9 9 0 0121 12 9 9 0 013 12z":     "M3 12A 9 9 0 0 1 21 12 9 9 0 0 1 3 12 z",
		"M3 3a.9.9 0 011e1.5l4 4":               "M3 3a .9 .9 0 0 1 1e1 .5 l4 4",
		"M3,3A9,9,-30,0,1,21,12":                "M3 3A 9 9 -30 0 1 21 12",
		"M2 12a10 10 0 0 1 20 M4 4h16":          "M2 12a 10 10 0 0 1 20 M4 4h16",
		"M2 2a10 10 0 2 0 5 5":                  "M2 2a 10 10 0 2 0 5 5",
		"M2 2a9 9 0 0 1 8 8 9 9 0 0 1 18 L4 4z": "M2 2a 9 9 0 0 1 8 8 9 9 0 0 1 18 L4 4z",
	} {
		drawing, err := ParseIconSVG(`<svg viewBox="0 0 24 24"><path d="` + d + `"/></svg>`)
		if err != nil {
			t.Errorf("%q: %v", d, err)
			continue
		}
		_, after, _ := strings.Cut(drawing.SVG, ` d="`)
		kept, _, _ := strings.Cut(after, `"`)
		separated := func(r rune) bool { return r == ' ' || r == ',' }
		if got := strings.FieldsFunc(kept, separated); !slices.Equal(got, strings.FieldsFunc(want, separated)) {
			t.Errorf("%q was kept as %q, want the values of %q", d, kept, want)
		}
	}
}
