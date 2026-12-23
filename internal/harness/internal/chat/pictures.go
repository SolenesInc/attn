package chat

import (
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
)

// Block is one part of a message as a harness takes it: words, or a picture's bytes in base64.
type Block struct {
	Text      string
	MediaType string
	Data      string
}

func (b Block) IsPicture() bool { return b.MediaType != "" }

// Blocks is what the person sent, for a harness that takes pictures: the words, then each picture, after its name when
// the words call it by that name.
func Blocks(log *chatlog.Chat, text string, pictures []protocol.ChatPicture) ([]Block, error) {
	var blocks []Block
	if text != "" {
		blocks = append(blocks, Block{Text: text})
	}
	for i, picture := range pictures {
		data, err := log.ReadPicture(picture.ID)
		if err != nil {
			return nil, err
		}
		if name := pictureName(i); strings.Contains(text, "["+name+"]") {
			blocks = append(blocks, Block{Text: "[" + name + "]"})
		}
		blocks = append(blocks, Block{MediaType: picture.MediaType, Data: data})
	}
	return blocks, nil
}

// Written is what the person sent, for a reader who takes only text: the words, then the file of each picture, by its
// name when the words call it by that name.
func Written(log *chatlog.Chat, text string, pictures []protocol.ChatPicture) string {
	var parts []string
	if text != "" {
		parts = append(parts, text)
	}
	for i, picture := range pictures {
		name := pictureName(i)
		if !strings.Contains(text, "["+name+"]") {
			name = "picture"
		}
		parts = append(parts, "["+name+": "+log.PicturePath(picture.ID)+"]")
	}
	return strings.Join(parts, "\n")
}

// pictureName is what a message's words call its picture at index, in brackets, as the app's composer writes it.
func pictureName(index int) string { return fmt.Sprintf("Picture %d", index+1) }
