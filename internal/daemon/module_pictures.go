package daemon

import (
	"encoding/base64"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"syscall"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
)

// handleModulePictureRead answers the app that asked with a picture its module's programs wrote into
// the module's files folder, for a screen that draws it.
func (d *Daemon) handleModulePictureRead(client *wsClient, msg *protocol.ModulePictureReadMessage) {
	d.life.Go("handleModulePictureRead", func() {
		result := protocol.ModulePictureReadResultEvent{Event: protocol.EventModulePictureReadResult, RequestID: msg.RequestID}
		uri, err := d.readModulePicture(msg)
		result.Success = err == nil
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.DataUri = protocol.Ptr(uri)
		}
		d.sendToClient(client, &result)
	})
}

func (d *Daemon) readModulePicture(msg *protocol.ModulePictureReadMessage) (string, error) {
	profile, err := d.modulesProfile(command.Caller{Profile: msg.ProfileID})
	if err != nil {
		return "", err
	}
	if _, err := d.modules.Running(profile, msg.Module); err != nil {
		return "", refusedModule(err)
	}
	mimeType, err := assetMimeTypeFor(msg.Path)
	if err != nil || !strings.HasPrefix(mimeType, "image/") {
		return "", fmt.Errorf("%s is not a picture attn shows", msg.Path)
	}
	root, err := os.OpenRoot(d.modules.FilesFolder(profile, msg.Module))
	if err != nil {
		return "", err
	}
	defer root.Close()
	file, err := root.OpenFile(filepath.FromSlash(msg.Path), os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		return "", fmt.Errorf("%s is not a file in %s's files folder: %w", msg.Path, msg.Module, err)
	}
	defer file.Close()
	content, err := readAsset(file, msg.Path)
	if err != nil {
		return "", err
	}
	return "data:" + mimeType + ";base64," + base64.StdEncoding.EncodeToString(content), nil
}
