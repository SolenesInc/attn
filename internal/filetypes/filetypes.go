// Package filetypes is the one list of the file types attn opens, by lower-case extension without its dot.
package filetypes

import (
	"maps"
	"path/filepath"
	"slices"
	"strings"
)

var Markdown = []string{"attndoc", "markdown", "md"}

var Text = []string{
	"bash", "c", "cc", "cfg", "cjs", "conf", "cpp", "cs", "css", "csv", "cxx", "env", "fish", "go", "h", "hpp", "htm",
	"html", "ini", "java", "js", "json", "jsonc", "jsonl", "jsx", "kt", "kts", "less", "log", "mjs", "php", "ps1", "py",
	"rb", "rs", "sass", "scala", "scss", "sh", "sql", "swift", "text", "toml", "ts", "tsv", "tsx", "txt", "xml", "yaml",
	"yml", "zsh",
}

// TextNames are the text files known by their lower-case name.
var TextNames = []string{"brewfile", "dockerfile", "license", "makefile", "readme"}

// Documents are the types besides images that a link hands to the machine's own app.
var Documents = []string{"pdf", "rst", "text", "txt"}

var imageMIME = map[string]string{
	"bmp":  "image/bmp",
	"gif":  "image/gif",
	"jpeg": "image/jpeg",
	"jpg":  "image/jpeg",
	"png":  "image/png",
	"tif":  "image/tiff",
	"tiff": "image/tiff",
	"webp": "image/webp",
}

func Images() []string { return slices.Sorted(maps.Keys(imageMIME)) }

func ImageMIME(fileType string) (string, bool) {
	mime, ok := imageMIME[fileType]
	return mime, ok
}

func Of(path string) string {
	name := filepath.Base(path)
	extension := filepath.Ext(name)
	if extension == name {
		return ""
	}
	return strings.ToLower(strings.TrimPrefix(extension, "."))
}

// System says whether a link hands files of the type to the machine's own app.
func System(fileType string) bool {
	_, image := imageMIME[fileType]
	return image || slices.Contains(Documents, fileType)
}

// Linked says whether a link in a document opens the type when no tile was chosen for it.
func Linked(fileType string) bool {
	return System(fileType) || slices.Contains(Markdown, fileType)
}
