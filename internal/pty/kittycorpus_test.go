//go:build cgo && ((darwin && arm64) || (linux && amd64) || (linux && arm64))

package pty

import (
	"encoding/base64"
	"fmt"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/ghosttyvt"
)

type kittyCorpusInput struct {
	name       string
	cols, rows int
	chunks     []string
}

func kittyCorpusPixels(w, h int) []byte {
	pix := make([]byte, w*h*3)
	for i := range pix {
		pix[i] = byte((i*7 + 13) % 251)
	}
	return pix
}

func kittyPlaceRGBChunked(id uint32, w, h, payloadChunk int) string {
	encoded := base64.StdEncoding.EncodeToString(kittyCorpusPixels(w, h))
	var out strings.Builder
	first := true
	for len(encoded) > 0 {
		take := min(payloadChunk, len(encoded))
		part := encoded[:take]
		encoded = encoded[take:]
		more := 0
		if len(encoded) > 0 {
			more = 1
		}
		if first {
			fmt.Fprintf(&out, "\x1b_Ga=T,i=%d,f=24,t=d,s=%d,v=%d,m=%d;%s\x1b\\", id, w, h, more, part)
			first = false
			continue
		}
		fmt.Fprintf(&out, "\x1b_Gm=%d;%s\x1b\\", more, part)
	}
	return out.String()
}

func kittyCorpusInputs() []kittyCorpusInput {
	return []kittyCorpusInput{
		{
			name: "image placed at a cursor in the middle of the screen",
			cols: 20, rows: 8,
			chunks: []string{"\x1b[4;6Hxy", kittyPlaceRGB(1, 16, 32, "")},
		},
		{
			name: "image on the bottom row scrolls the screen",
			cols: 20, rows: 8,
			chunks: []string{"top\r\nsecond\r\n\x1b[8;1Hbottom", kittyPlaceRGB(2, 16, 32, "")},
		},
		{
			name: "image taller than the rows left below the cursor",
			cols: 20, rows: 8,
			chunks: []string{"\x1b[6;3Hhere", kittyPlaceRGB(3, 16, 96, "")},
		},
		{
			name: "image placed inside a scroll region",
			cols: 20, rows: 8,
			chunks: []string{
				"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix",
				"\x1b[3;6r\x1b[6;1Hin-region",
				kittyPlaceRGB(4, 16, 32, ""),
			},
		},
		{
			name: "cursor on the bottom margin, image taller than the rows below it",
			cols: 20, rows: 8,
			chunks: []string{
				"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven",
				"\x1b[3;6r\x1b[6;1Hedge",
				kittyPlaceRGB(13, 16, 48, ""),
			},
		},
		{
			name: "cursor below the bottom margin of a scroll region",
			cols: 20, rows: 8,
			chunks: []string{
				"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven\r\neight",
				"\x1b[2;5r\x1b[8;1Hlast",
				kittyPlaceRGB(14, 16, 64, ""),
			},
		},
		{
			name: "image placed on the alternate screen, then back",
			cols: 20, rows: 8,
			chunks: []string{
				"primary line\r\n",
				"\x1b[?1049h\x1b[3;3Halt",
				kittyPlaceRGB(5, 16, 32, ""),
				"\x1b[?1049l",
			},
		},
		{
			name: "chunked transmission split across feed calls",
			cols: 20, rows: 8,
			chunks: splitEvery(kittyPlaceRGB(6, 16, 32, ""), 97),
		},
		{
			name: "the introducer split across three feed chunks",
			cols: 20, rows: 8,
			chunks: []string{"hi\x1b", "_", "G" + strings.TrimPrefix(kittyPlaceRGB(23, 8, 16, ""), "\x1b_G")},
		},
		{
			name: "multi-escape m=1 transmission split mid-payload across feed chunks",
			cols: 20, rows: 8,
			chunks: splitEvery("\x1b[2;2Hbefore"+kittyPlaceRGBChunked(15, 16, 48, 512)+"after", 137),
		},
		{
			name: "a held escape, then text and a half image in one chunk",
			cols: 20, rows: 8,
			chunks: []string{
				"abc\x1b",
				"[1mmore" + halfOf(kittyPlaceRGB(9, 16, 32, "")),
				restOf(kittyPlaceRGB(9, 16, 32, "")) + "end",
			},
		},
		{
			name: "delete removes the placement without touching the grid",
			cols: 20, rows: 8,
			chunks: []string{"\x1b[2;2Hkeep", kittyPlaceRGB(7, 16, 32, ""), "\x1b_Ga=d\x1b\\"},
		},
		{
			name: "delete and re-place of the same image id in one chunk",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[2;2Hkeep",
				kittyPlaceRGB(16, 16, 32, ""),
				"\x1b_Ga=d,d=i,i=16\x1b\\" + kittyPlaceRGB(16, 16, 48, ""),
			},
		},
		{
			name: "two images with text between them in one chunk",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[2;1Hstart",
				kittyPlaceRGB(17, 16, 32, "") + " gap " + kittyPlaceRGB(18, 24, 32, "") + " tail",
			},
		},
		{
			name: "placement with the no-cursor-move flag",
			cols: 20, rows: 8,
			chunks: []string{"\x1b[3;4Hxy", kittyPlaceRGB(19, 16, 32, ",C=1")},
		},
		{
			name: "no-cursor-move placement on the bottom row",
			cols: 20, rows: 8,
			chunks: []string{"a\r\nb\r\nc\r\n\x1b[8;1Hbottom", kittyPlaceRGB(20, 16, 96, ",C=1")},
		},
		{
			name: "support query between text in one chunk",
			cols: 20, rows: 8,
			chunks: []string{"before \x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\ after"},
		},
		{
			name: "an APC abandoned by a stray escape mid-payload",
			cols: 20, rows: 8,
			chunks: []string{"A\x1b_Ga=T,i=21,f=24,t=d,s=16,v=32;AAAA\x1b[32mZ\x1b[0m done"},
		},
		{
			name: "osc 133 markers interleaved with images",
			cols: 40, rows: 10,
			chunks: []string{
				"\x1b]133;A\x1b\\$ ",
				"\x1b]133;B\x1b\\icat pic.png",
				"\r\n\x1b]133;C;cmdline_url=icat%20pic.png\x1b\\",
				kittyPlaceRGB(8, 16, 32, ""),
				"\r\n\x1b]133;D;0\x1b\\\x1b]133;A\x1b\\$ ",
			},
		},
		{
			name: "first line of a fresh primary screen, image tall enough to scroll",
			cols: 20, rows: 8,
			chunks: []string{kittyPlaceRGB(22, 16, 160, "")},
		},
		{
			name: "an apc pattern inside an sos string",
			cols: 20, rows: 8,
			chunks: []string{"\x1bX\x1b_G\x1b\\0 done"},
		},
		{
			name: "a c1 control ends an apc before its terminator",
			cols: 20, rows: 8,
			chunks: []string{"\x1b_Ga=T,i=41,f=24,t=d,s=8,v=16;\x840 done\x1b\\"},
		},
		{
			name: "an apc opened by the escape that abandoned the previous one",
			cols: 20, rows: 8,
			chunks: []string{"A" + kittyIntro + "a=T;AA" + kittyPlaceRGB(43, 8, 16, "") + "B"},
		},
		{
			name: "an apc that cancels an unfinished csi",
			cols: 20, rows: 8,
			chunks: []string{"\x1b[1" + kittyPlaceRGB(44, 8, 16, "") + " done"},
		},
		{
			name: "an undescribed image displayed and deleted in one chunk",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[2;2Hkeep",
				undescribed(kittyPlaceRGB(47, 16, 32, "")) + undescribed("\x1b_Ga=d\x1b\\"),
			},
		},
		{
			name: "an undescribed re-place of a live placement at a new position",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[2;2Hkeep",
				kittyPlaceRGB(52, 16, 32, ",p=7"),
				"\x1b[6;9Hmove" + undescribed("\x1b_Ga=p,i=52,p=7\x1b\\"),
			},
		},
		{
			name: "an undescribed retransmission under a live placement id",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[2;2Hkeep",
				kittyPlaceRGB(53, 16, 32, ""),
				undescribed(kittyTransmitRGB(53, 8, 16)),
			},
		},
		{
			name: "an undescribed image, then an extractable apc in the same chunk",
			cols: 20, rows: 8,
			chunks: []string{
				strings.TrimSuffix(kittyPlaceRGB(57, 16, 32, ""), "\x1b\\") + "\x1bi" + "\x1b_G\x1b\\",
			},
		},
		{
			name: "an undescribed placement and a described one in the same chunk",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[2;2Hkeep",
				undescribed(kittyPlaceRGB(58, 16, 32, ",C=1")) + kittyPlaceRGB(59, 16, 32, ""),
			},
		},
		{
			name: "an undescribed delete of a live placement",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[2;2Hkeep",
				kittyPlaceRGB(54, 16, 32, ""),
				undescribed("\x1b_Ga=d,d=i,i=54\x1b\\") + " tail",
			},
		},
		{
			name: "placement inside left and right margins under origin mode",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[?69h\x1b[4;14s\x1b[?6h\x1b[3;2Hxy",
				kittyPlaceRGB(62, 16, 32, ""),
			},
		},
		{
			name: "placement inside margins with origin mode off",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[?69h\x1b[4;14s\x1b[6;6Hxy",
				kittyPlaceRGB(63, 16, 32, ""),
			},
		},
		{
			name: "wide placement pushing the cursor right inside margins",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[?69h\x1b[2;18s\x1b[?6h\x1b[2;2Hxy",
				kittyPlaceRGB(64, 48, 32, ""),
			},
		},
		{
			name: "placement scrolling the box while left and right margins are set",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[1;1Htop\x1b[?69h\x1b[4;14s\x1b[32;5Hxy",
				kittyPlaceRGB(65, 16, 32, ""),
			},
		},
		{
			name: "placement claiming far more rows than the screen holds",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b[2;2Hkeep",
				kittyPlaceRGB(66, 16, 32, ",r=15"),
				"\r\ntail",
			},
		},
		{
			name: "placement on a row that is already full",
			cols: 20, rows: 8,
			chunks: []string{
				strings.Repeat("0", 20),
				kittyPlaceRGB(67, 8, 16, ""),
				"0",
			},
		},
		{
			name: "a foreign string split across feed chunks around an apc pattern",
			cols: 20, rows: 8,
			chunks: []string{"\x1b]0;ti", "tle\x1b_Ga=T,i=42;AA", "\x07", kittyPlaceRGB(45, 8, 16, ""), " done"},
		},
		{
			name: "a marker cut short by a stray escape",
			cols: 20, rows: 8,
			chunks: []string{"\x1b]133;A\x1b0Z done"},
		},
		{
			name: "a marker whose introducer was never in ground",
			cols: 20, rows: 8,
			chunks: []string{"\x1b\x1b]133;A\x1b\\00 done"},
		},
		{
			name: "a character split around a stripped apc at the last column",
			cols: 20, rows: 8,
			chunks: []string{strings.Repeat("0", 19) + "\xe1", kittyDirectRGB, "\xa5 done"},
		},
		{
			name: "an incomplete character left pending by a stripped apc at the last column",
			cols: 20, rows: 8,
			chunks: []string{strings.Repeat("0", 19) + "\xe1", kittyDirectRGB},
		},
		{
			name: "the zeros ladder at 18, a character split around a stripped apc",
			cols: 20, rows: 8,
			chunks: []string{strings.Repeat("0", 18) + "\xe1", kittyDirectRGB, "\xa5 done"},
		},
		{
			name: "the zeros ladder at 19, a character split around a stripped apc",
			cols: 20, rows: 8,
			chunks: []string{strings.Repeat("0", 19) + "\xe1", kittyDirectRGB, "\xa5 done"},
		},
		{
			name: "the zeros ladder at 20, a character split around a stripped apc",
			cols: 20, rows: 8,
			chunks: []string{strings.Repeat("0", 20) + "\xe1", kittyDirectRGB, "\xa5 done"},
		},
		{
			name: "the zeros ladder at 21, a character split around a stripped apc",
			cols: 20, rows: 8,
			chunks: []string{strings.Repeat("0", 21) + "\xe1", kittyDirectRGB, "\xa5 done"},
		},
		{
			name: "a prompt marker splitting a character",
			cols: 20, rows: 8,
			chunks: []string{"000\xe1", "\x1b]133;A\x1b\\", "\xa5 done"},
		},
		{
			name: "a prompt marker splitting a character at the wrap column",
			cols: 20, rows: 8,
			chunks: []string{strings.Repeat("0", 20) + "\xe1", "\x1b]133;A\x1b\\", "\xa5 done"},
		},
		{
			name: "a c1-terminated apc still leaves the seven-bit st",
			cols: 20, rows: 8,
			chunks: []string{"ab", kittyIntro + "a=T,f=24,s=2,v=2;QUJDRA==\x9c", " done"},
		},
		{
			name: "a prompt marker after output with no trailing newline",
			cols: 20, rows: 8,
			chunks: []string{"out", "\x1b]133;A\x1b\\", "$ ls\r\n", "\x1b]133;D;0\x07"},
		},
		{
			name: "markers split across feed chunks around an image",
			cols: 20, rows: 8,
			chunks: []string{
				"\x1b]13", "3;A\x07$ \x1b]133;C;cmdline_url=ic",
				"at\x07", kittyPlaceRGB(46, 16, 32, ""),
				"\r\n\x1b]133;D;0\x1b", "\\done",
			},
		},
		{
			name: "image taller than an alternate screen that keeps no history",
			cols: 20, rows: 6,
			chunks: []string{
				"\x1b[?1049h",
				"alt0\r\nalt1\r\nalt2\r\nalt3\r\nalt4\r\n\x1b[6;1Halt5",
				kittyPlaceRGB(12, 16, 128, ""),
			},
		},
	}
}

func writeAsClient(client *ghosttyvt.Terminal, wire []byte) {
	client.Write(wire)
}

var kittyGroundProbeBytes = []byte{
	0x00, 0x07, 0x18, 0x1a, 0x1b, 0x20, 0x28, 0x30, 0x47, 0x50, 0x5b, 0x5c,
	0x5d, 0x5e, 0x5f, 0x6d, 0x7f, 0x80, 0x84, 0x90, 0x98, 0x9b, 0x9c, 0x9d,
	0x9e, 0x9f, 0xff,
}

var kittyGroundNamedPrefixes = []string{
	"",
	"\x1b",
	"\x1b\x1b",
	"\x1b(",
	"\x1b[1",
	"\x1b]0;t",
	"\x1bP:",
	"\x1bP1",
	"\x1bP1<",
	"\x1bP1$",
	"\x1bP1$r",
	"\x1bXsos",
	"\x1b^pm",
	"\x1b_Zvendor",
	"\x1b_Ga=T,f=24;AA",
	"\x1b_Ga=T;AA\x1b",
	"\x1b_Ga=T;AA\x18",
	"\x1b]0;t\x1b",
	"\x1b[1\x1b",
	"\x1b]1",
	"\x1b]133",
	"\x1b]133;",
	"\x1b]133;A",
	"\x1b]133;C;cmdline_url=ma",
	"\x1b]133;A\x1b",
	"\x1b\x1b]133;A",
}

func ghosttyInGround(t *testing.T, input string) bool {
	t.Helper()
	term, err := ghosttyvt.New(20, 4, ghosttyvt.Options{})
	if err != nil {
		t.Fatalf("ghosttyvt.New: %v", err)
	}
	defer term.Close()
	term.Write([]byte(input))
	term.Write([]byte("\r"))
	beforeCol, beforeRow := term.CursorPos()
	term.Write([]byte("Z"))
	afterCol, afterRow := term.CursorPos()
	return afterCol != beforeCol || afterRow != beforeRow
}

func segmenterInGround(t *testing.T, input string) bool {
	t.Helper()
	var seg feedSegmenter
	rebuilt := make([]byte, 0, len(input))
	seg.Feed([]byte(input), func(e feedSegment) {
		rebuilt = append(rebuilt, e.Bytes...)
	})
	if got := string(rebuilt) + string(seg.pending); got != input {
		t.Fatalf("emissions rebuild %q, want %q", got, input)
	}
	return seg.mode == kittySegGround && len(seg.pending) == 0
}

func assertGroundAgrees(t *testing.T, input string) {
	t.Helper()
	want := ghosttyInGround(t, input)
	if got := segmenterInGround(t, input); got != want {
		t.Errorf("after %q: segmenter ground=%v, ghostty ground=%v", input, got, want)
	}
}

func TestKittySegmenterGroundMatchesGhostty(t *testing.T) {
	for _, prefix := range kittyGroundNamedPrefixes {
		for b := range 0x100 {
			assertGroundAgrees(t, prefix+string([]byte{byte(b)}))
		}
	}
	for _, prefix := range kittyGroundNamedPrefixes {
		for _, a := range kittyGroundProbeBytes {
			for _, b := range kittyGroundProbeBytes {
				assertGroundAgrees(t, prefix+string([]byte{a, b}))
			}
		}
	}
	for _, a := range kittyGroundProbeBytes {
		for _, b := range kittyGroundProbeBytes {
			for _, c := range kittyGroundProbeBytes {
				assertGroundAgrees(t, string([]byte{a, b, c}))
			}
		}
	}
	for _, a := range kittyGroundProbeBytes {
		for _, b := range kittyGroundProbeBytes {
			assertGroundAgrees(t, "\x1b_G"+string([]byte{a, b}))
			assertGroundAgrees(t, "\x1b_Ga=T;AA"+string([]byte{a, b}))
			assertGroundAgrees(t, string([]byte{a, b})+"\x1b_G")
		}
	}
}
