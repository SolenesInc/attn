package views

import (
	"embed"
	"io/fs"
	"path"
)

//go:embed builtin
var builtInFiles embed.FS

// Shipped is what attn ships as its view name: the view file, and the files in
// the folder of the same name beside it.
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
