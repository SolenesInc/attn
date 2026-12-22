package chatlog

import (
	"encoding/base64"
	"fmt"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/protocol"
)

// PicturesDir is where the machine that runs a chat keeps the pictures the person sent to it, until the chat closes. They
// stay on that machine when the home moves, as the chat does.
func PicturesDir(dataRoot, chat string) string {
	return filepath.Join(dataRoot, "chat-pictures", chat)
}

func (c *Chat) PicturePath(id string) string {
	return filepath.Join(PicturesDir(c.log.dir, c.id), id)
}

// KeepPictures writes the pictures of an input to files. A picture kept already stays as it is.
func (c *Chat) KeepPictures(sent []protocol.SessionPlacePicture) ([]protocol.ChatPicture, error) {
	var kept []protocol.ChatPicture
	for _, picture := range sent {
		if err := keepPicture(c.PicturePath(picture.ID), picture.DataBase64); err != nil {
			return nil, fmt.Errorf("keep the picture %s: %w", picture.ID, err)
		}
		kept = append(kept, protocol.ChatPicture{ID: picture.ID, MediaType: picture.MediaType, Width: picture.Width, Height: picture.Height})
	}
	return kept, nil
}

func keepPicture(path, encoded string) error {
	if _, err := os.Stat(path); err == nil || !os.IsNotExist(err) {
		return err
	}
	data, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	unfinished, err := os.CreateTemp(filepath.Dir(path), ".unfinished-*")
	if err != nil {
		return err
	}
	defer os.Remove(unfinished.Name())
	_, err = unfinished.Write(data)
	if closed := unfinished.Close(); err == nil {
		err = closed
	}
	if err != nil {
		return err
	}
	return os.Rename(unfinished.Name(), path)
}

// ReadPicture is a kept picture's bytes in base64, as an agent takes them.
func (c *Chat) ReadPicture(id string) (string, error) {
	data, err := os.ReadFile(c.PicturePath(id))
	if err != nil {
		return "", err
	}
	return base64.StdEncoding.EncodeToString(data), nil
}
