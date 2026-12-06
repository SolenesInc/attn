package protocol

import (
	"bytes"
	"testing"
)

func TestKittyImageFrameRoundTripsEveryPixelLayout(t *testing.T) {
	pixels := []byte{0xde, 0xad, 0xbe, 0xef, 0x00, 0x01, 0x7f, 0x80}
	layouts := map[byte]string{
		KittyImageFormatCodeRGB:       "rgb",
		KittyImageFormatCodeRGBA:      "rgba",
		KittyImageFormatCodeGrayAlpha: "gray_alpha",
		KittyImageFormatCodeGray:      "gray",
	}

	for code, wantName := range layouts {
		frame, err := EncodeKittyImageFrame("sess-1", 4242, 1<<40, 1800, 1200, code, pixels)
		if err != nil {
			t.Fatalf("encode format %d: %v", code, err)
		}
		decoded, err := DecodeKittyImageFrame(frame)
		if err != nil {
			t.Fatalf("decode format %d: %v", code, err)
		}
		if decoded.TerminalID != "sess-1" {
			t.Errorf("format %d: session id = %q, want sess-1", code, decoded.TerminalID)
		}
		if decoded.ImageID != 4242 {
			t.Errorf("format %d: image id = %d, want 4242", code, decoded.ImageID)
		}
		if decoded.Generation != 1<<40 {
			t.Errorf("format %d: generation = %d, want %d", code, decoded.Generation, uint64(1)<<40)
		}
		if decoded.Width != 1800 || decoded.Height != 1200 {
			t.Errorf("format %d: size = %dx%d, want 1800x1200", code, decoded.Width, decoded.Height)
		}
		if decoded.Format != code {
			t.Errorf("format %d: decoded format = %d", code, decoded.Format)
		}
		if !bytes.Equal(decoded.Pixels, pixels) {
			t.Errorf("format %d: pixels = %x, want %x", code, decoded.Pixels, pixels)
		}
		if name, ok := KittyImageFormatName(code); !ok || name != wantName {
			t.Errorf("format %d: name = %q (ok=%v), want %q", code, name, ok, wantName)
		}
	}
}
