package daemon

import (
	"bytes"
	"context"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/views"
)

func (d *Daemon) builtInViewDocument(profileID, name string) (tileDocument, error) {
	view, overridden, err := d.profileStore(profileID).KeptView(name)
	if err != nil {
		return tileDocument{}, err
	}
	folder, err := keptViewFolder(profileID, name)
	if err != nil {
		return tileDocument{}, err
	}
	file := filepath.Join(folder, views.ViewFile)
	if !overridden {
		return tileDocument{path: file}, d.shipBuiltInView(profileID, name)
	}
	if view.FolderVersion != view.Version {
		d.placeKeptViewLater(profileID, name)
	}
	return tileDocument{path: file}, nil
}

func (d *Daemon) shipBuiltInView(profileID, name string) error {
	files, _ := views.Shipped(name)
	return d.shipViewFiles(profileID, name, files)
}

func (d *Daemon) pluginViewDocument(profileID, name string) (tileDocument, error) {
	_, overridden, err := d.profileStore(profileID).KeptView(name)
	if err != nil {
		return tileDocument{}, err
	}
	if overridden {
		return d.keptViewDocument(profileID, name)
	}
	folder, err := keptViewFolder(profileID, name)
	if err != nil {
		return tileDocument{}, err
	}
	return tileDocument{path: filepath.Join(folder, views.ViewFile)}, d.shipPluginView(profileID, name)
}

func (d *Daemon) shipPluginView(profileID, name string) error {
	files, err := d.pluginViewFiles(name)
	if err != nil {
		return err
	}
	return d.shipViewFiles(profileID, name, files)
}

func (d *Daemon) shipViewFiles(profileID, name string, files views.Files) error {
	d.home.shipping.Lock()
	defer d.home.shipping.Unlock()
	folder, err := keptViewFolder(profileID, name)
	if err != nil {
		return err
	}
	responses := filepath.Base(viewResponsesPath(filepath.Join(folder, views.ViewFile)))
	held := true
	for fileName, content := range files {
		current, err := os.ReadFile(filepath.Join(folder, fileName))
		held = held && err == nil && bytes.Equal(current, content)
	}
	if held {
		_ = filepath.WalkDir(folder, func(path string, entry os.DirEntry, walkErr error) error {
			if walkErr != nil {
				held = false
				return filepath.SkipAll
			}
			if entry.IsDir() {
				return nil
			}
			rel, relErr := filepath.Rel(folder, path)
			if relErr != nil || (rel != responses && files[rel] == nil) {
				held = false
				return filepath.SkipAll
			}
			return nil
		})
	}
	if held {
		return nil
	}
	write := protocol.ViewFolderWriteMessage{ProfileID: profileID, View: name, Files: encodedViewFiles(files)}
	_, err = d.writeViewFolder(context.Background(), write)
	return err
}
