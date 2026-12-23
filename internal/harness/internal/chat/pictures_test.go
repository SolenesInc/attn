package chat

import (
	"encoding/base64"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestAMessageTellsEachPictureByTheNameItsWordsCallIt(t *testing.T) {
	log, _ := chatOf(t)
	encoded := func(s string) string { return base64.StdEncoding.EncodeToString([]byte(s)) }
	kept, err := log.KeepPictures([]protocol.SessionPlacePicture{
		{ID: "before", MediaType: "image/png", DataBase64: encoded("old")},
		{ID: "after", MediaType: "image/png", DataBase64: encoded("new")},
	})
	if err != nil {
		t.Fatal(err)
	}
	old, new := Block{MediaType: "image/png", Data: encoded("old")}, Block{MediaType: "image/png", Data: encoded("new")}
	before, after := log.PicturePath("before"), log.PicturePath("after")
	for _, c := range []struct {
		text    string
		blocks  []Block
		written string
	}{
		{"", []Block{old, new}, "[picture: " + before + "]\n[picture: " + after + "]"},
		{"look", []Block{{Text: "look"}, old, new}, "look\n[picture: " + before + "]\n[picture: " + after + "]"},
		{
			"is [Picture 2] like [Picture 1]?",
			[]Block{{Text: "is [Picture 2] like [Picture 1]?"}, {Text: "[Picture 1]"}, old, {Text: "[Picture 2]"}, new},
			"is [Picture 2] like [Picture 1]?\n[Picture 1: " + before + "]\n[Picture 2: " + after + "]",
		},
		{
			"only [Picture 2] and [Picture 3]",
			[]Block{{Text: "only [Picture 2] and [Picture 3]"}, old, {Text: "[Picture 2]"}, new},
			"only [Picture 2] and [Picture 3]\n[picture: " + before + "]\n[Picture 2: " + after + "]",
		},
	} {
		blocks, err := Blocks(log, c.text, kept)
		if err != nil {
			t.Fatal(err)
		}
		if !slices.Equal(blocks, c.blocks) {
			t.Errorf("%q goes to a harness that takes pictures as %+v, want %+v", c.text, blocks, c.blocks)
		}
		if written := Written(log, c.text, kept); written != c.written {
			t.Errorf("%q is written as %q, want %q", c.text, written, c.written)
		}
	}
}
