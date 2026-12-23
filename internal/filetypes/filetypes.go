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
	"html", "ini", "java", "js", "json", "jsonc", "jsonl", "jsx", "kt", "kts", "less", "log", "lua", "luau", "mjs", "php", "ps1", "py",
	"rb", "rs", "sass", "scala", "scss", "sh", "sql", "swift", "text", "toml", "ts", "tsv", "tsx", "txt", "xml", "yaml",
	"yml", "zsh",
}

var TextNames = []string{"brewfile", "dockerfile", "license", "makefile", "readme"}

// Scripts are the text types that a system may run when it opens one.
var Scripts = []string{
	"bash", "cjs", "fish", "htm", "html", "js", "lua", "mjs", "php", "ps1", "py", "rb", "sh", "xml", "zsh",
}

var SystemDocuments = []string{"pdf", "rst", "text", "txt"}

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

var videoMIME = map[string]string{
	"m4v":  "video/x-m4v",
	"mov":  "video/quicktime",
	"mp4":  "video/mp4",
	"webm": "video/webm",
}

func Videos() []string { return slices.Sorted(maps.Keys(videoMIME)) }

// Playable lists the videos the desktop app's own player plays. It has no WebM.
func Playable() []string { return []string{"m4v", "mov", "mp4"} }

func Images() []string { return slices.Sorted(maps.Keys(imageMIME)) }

func ImageMIME(fileType string) (string, bool) {
	mime, ok := imageMIME[fileType]
	return mime, ok
}

var pictureMIMEWithoutSystemApp = map[string]string{
	"avif": "image/avif",
	"ico":  "image/x-icon",
	"svg":  "image/svg+xml",
}

func MediaType(path string) string {
	fileType := Of(path)
	if mime, ok := imageMIME[fileType]; ok {
		return mime
	}
	if mime, ok := pictureMIMEWithoutSystemApp[fileType]; ok {
		return mime
	}
	if mime, ok := videoMIME[fileType]; ok {
		return mime
	}
	return "application/octet-stream"
}

func Of(path string) string {
	name := filepath.Base(path)
	extension := filepath.Ext(name)
	if extension == name {
		return ""
	}
	return strings.ToLower(strings.TrimPrefix(extension, "."))
}

func OpensInSystemApp(fileType string) bool {
	_, image := imageMIME[fileType]
	_, video := videoMIME[fileType]
	return image || video || slices.Contains(SystemDocuments, fileType)
}
