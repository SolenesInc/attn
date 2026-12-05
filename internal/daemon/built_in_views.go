package daemon

import (
	"bytes"
	"context"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/views"
)

// builtInViewDocument is where a tile that names attn's view name in the
// profile reads it: the profile's folder for that view at the home, which
// holds what attn ships until an edit keeps an override there.
func (d *Daemon) builtInViewDocument(profileID, name string) (tileDocument, error) {
	view, overridden, err := d.store.KeptView(profileID, name)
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

// shipBuiltInView writes what attn ships as its view name into the profile's
// folder for it, unless the folder already holds exactly its files (plus any
// sent responses).
func (d *Daemon) shipBuiltInView(profileID, name string) error {
	files, _ := views.Shipped(name)
	return d.shipViewFiles(profileID, name, files)
}

func (d *Daemon) pluginViewDocument(profileID, name string) (tileDocument, error) {
	_, overridden, err := d.store.KeptView(profileID, name)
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
	d.shipping.Lock()
	defer d.shipping.Unlock()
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
