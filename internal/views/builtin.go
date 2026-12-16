package views

import (
	"embed"
	"io/fs"
	"path"
)

//go:embed builtin
var builtInFiles embed.FS

func Shipped(name string) (Files, bool) {
	if !BuiltIn(name) {
		return nil, false
	}
	content, err := builtInFiles.ReadFile(path.Join("builtin", name+".md"))
	if err != nil {
		return nil, false
	}
	files := Files{ViewFile: content}
	folder := path.Join("builtin", name)
	entries, _ := fs.ReadDir(builtInFiles, folder)
	for _, entry := range entries {
		if content, err := builtInFiles.ReadFile(path.Join(folder, entry.Name())); err == nil {
			files[entry.Name()] = content
		}
	}
	return files, true
}
