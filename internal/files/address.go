package files

import (
	"errors"

	"github.com/victorarias/attn/internal/protocol"
)

type Address interface{ address() }

type Path struct{ Host, Path string }

type AskPicture struct{ AskID, Path string }

type Attachment struct{ ID string }

type NotebookFile struct{ Root, Path string }

type SeedFile struct{ SeedID, Filename string }

type ModuleFile struct{ Module, Path string }

// Brought is a file in a machine's cache of files brought for the viewer's profile.
type Brought struct{ Path string }

// ModuleSource is a file in the folder a person edits a module in.
type ModuleSource struct{ Module, Path string }

func (Path) address()         {}
func (AskPicture) address()   {}
func (Attachment) address()   {}
func (NotebookFile) address() {}
func (SeedFile) address()     {}
func (ModuleFile) address()   {}
func (ModuleSource) address() {}
func (Brought) address()      {}

func ParseAddress(wire protocol.FileAddress) (Address, error) {
	var named []Address
	if a := wire.Path; a != nil {
		named = append(named, Path{Host: protocol.Deref(a.Host), Path: a.Path})
	}
	if a := wire.AskPicture; a != nil {
		named = append(named, AskPicture{AskID: a.AskID, Path: a.Path})
	}
	if a := wire.Attachment; a != nil {
		named = append(named, Attachment{ID: a.ID})
	}
	if a := wire.NotebookFile; a != nil {
		named = append(named, NotebookFile{Root: protocol.Deref(a.Root), Path: a.Path})
	}
	if a := wire.SeedFile; a != nil {
		named = append(named, SeedFile{SeedID: a.SeedID, Filename: a.Filename})
	}
	if a := wire.ModuleFile; a != nil {
		named = append(named, ModuleFile{Module: a.Module, Path: a.Path})
	}
	if len(named) != 1 {
		return nil, errors.New("a file address names exactly one file")
	}
	return named[0], nil
}
