// Package artifactsnap folds an HTML file and what its tags load by relative path into one self-contained document.
package artifactsnap

import (
	"bytes"
	"encoding/base64"
	"mime"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"sync"

	"golang.org/x/net/html"
)

var typeByExtension = map[string]string{
	".svg": "image/svg+xml", ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".gif": "image/gif", ".webp": "image/webp",
	".avif": "image/avif", ".ico": "image/x-icon", ".woff": "font/woff", ".woff2": "font/woff2", ".ttf": "font/ttf", ".otf": "font/otf",
	".mp4": "video/mp4", ".webm": "video/webm", ".mp3": "audio/mpeg", ".wav": "audio/wav", ".json": "application/json", ".css": "text/css", ".js": "text/javascript",
}

var (
	cssURL    = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`url\(\s*(?:"([^"]*)"|'([^']*)'|([^)\s]*))\s*\)`) })
	cssImport = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`@import\s+(?:url\(\s*)?["']?([^"');\s]+)["']?\s*\)?[^;]*;`)
	})
)

const cssImportDepth = 4

// MaxBytes refuses a version the phone cannot show: its web view shows 14 MiB and goes blank at 15 to 16 MiB on
// Android; the largest of 243 real pages is 6.5 MB, 15.2 MB only with a video inlined.
const MaxBytes = 12 << 20

// WarnBytes warns on a version that reaches a phone slowly: 90% of real pages are under 1.2 MB, and 2 MB takes 0.9 s
// to reach a phone on broadband.
const WarnBytes = 2 << 20

func relative(ref string) bool {
	ref = strings.TrimSpace(ref)
	if ref == "" || strings.HasPrefix(ref, "#") || strings.HasPrefix(ref, "//") {
		return false
	}
	parsed, err := url.Parse(ref)
	return err == nil && parsed.Scheme == "" && parsed.Host == "" && parsed.Path != ""
}

type snapshot struct {
	warnings []string
	seen     map[string]bool
}

func (s *snapshot) warn(text string) {
	if !s.seen[text] {
		s.seen[text] = true
		s.warnings = append(s.warnings, text)
	}
}

func (s *snapshot) read(dir, ref string) (string, []byte, bool) {
	parsed, err := url.Parse(strings.TrimSpace(ref))
	if err != nil || parsed.Path == "" {
		return "", nil, false
	}
	path := parsed.Path
	if !filepath.IsAbs(path) {
		path = filepath.Join(dir, path)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		s.warn(ref + " is missing, so the artifact shows it broken")
		return "", nil, false
	}
	return path, data, true
}

func (s *snapshot) dataURI(dir, ref string) (string, bool) {
	if !relative(ref) {
		return "", false
	}
	path, data, ok := s.read(dir, ref)
	if !ok {
		return "", false
	}
	kind := typeByExtension[strings.ToLower(filepath.Ext(path))]
	if kind == "" {
		kind = mime.TypeByExtension(filepath.Ext(path))
	}
	if kind == "" {
		kind = "application/octet-stream"
	}
	return "data:" + kind + ";base64," + base64.StdEncoding.EncodeToString(data), true
}

func (s *snapshot) css(dir, text string, depth int) string {
	text = cssImport().ReplaceAllStringFunc(text, func(match string) string {
		ref := cssImport().FindStringSubmatch(match)[1]
		if !relative(ref) || depth >= cssImportDepth {
			return match
		}
		path, data, ok := s.read(dir, ref)
		if !ok {
			return match
		}
		return s.css(filepath.Dir(path), string(data), depth+1)
	})
	return cssURL().ReplaceAllStringFunc(text, func(match string) string {
		groups := cssURL().FindStringSubmatch(match)
		if uri, ok := s.dataURI(dir, groups[1]+groups[2]+groups[3]); ok {
			return `url("` + uri + `")`
		}
		return match
	})
}

func attribute(token *html.Token, key string) (string, int) {
	for i, a := range token.Attr {
		if a.Key == key {
			return a.Val, i
		}
	}
	return "", -1
}

func dropAttributes(token *html.Token, keys ...string) {
	kept := token.Attr[:0]
	for _, a := range token.Attr {
		dropped := false
		for _, key := range keys {
			dropped = dropped || a.Key == key
		}
		if !dropped {
			kept = append(kept, a)
		}
	}
	token.Attr = kept
}

// Snapshot returns the file at path as one document, with a warning for each reference it could not fold in.
func Snapshot(path string) ([]byte, []string, error) {
	source, err := os.ReadFile(path)
	if err != nil {
		return nil, nil, err
	}
	dir := filepath.Dir(path)
	s := &snapshot{warnings: []string{}, seen: map[string]bool{}}
	var out bytes.Buffer
	z := html.NewTokenizer(bytes.NewReader(source))
	inStyle := false
	for {
		kind := z.Next()
		if kind == html.ErrorToken {
			break
		}
		raw := append([]byte(nil), z.Raw()...)
		switch kind {
		case html.TextToken:
			if inStyle {
				out.WriteString(s.css(dir, string(raw), 0))
			} else {
				out.Write(raw)
			}
			continue
		case html.EndTagToken:
			inStyle = false
			out.Write(raw)
			continue
		case html.StartTagToken, html.SelfClosingTagToken:
		default:
			out.Write(raw)
			continue
		}
		token := z.Token()
		changed := false
		inline := func(key string) {
			value, at := attribute(&token, key)
			if at < 0 {
				return
			}
			if uri, ok := s.dataURI(dir, value); ok {
				token.Attr[at].Val = uri
				changed = true
			}
		}
		if style, at := attribute(&token, "style"); at >= 0 && strings.Contains(style, "url(") {
			if rewritten := s.css(dir, style, 0); rewritten != style {
				token.Attr[at].Val = rewritten
				changed = true
			}
		}
		switch token.Data {
		case "img", "source", "audio", "video", "track", "input":
			inline("src")
			inline("poster")
			if value, at := attribute(&token, "srcset"); at >= 0 {
				candidates := strings.Split(value, ",")
				for i, candidate := range candidates {
					fields := strings.Fields(candidate)
					if len(fields) == 0 {
						continue
					}
					if uri, ok := s.dataURI(dir, fields[0]); ok {
						fields[0] = uri
						candidates[i] = strings.Join(fields, " ")
						changed = true
					}
				}
				token.Attr[at].Val = strings.Join(candidates, ", ")
			}
		case "image", "feimage":
			inline("href")
			inline("xlink:href")
		case "iframe", "frame", "object", "embed":
			for _, key := range []string{"src", "data"} {
				if value, at := attribute(&token, key); at >= 0 && relative(value) {
					s.warn("the frame of " + value + " is not folded in, so it shows empty")
				}
			}
		case "a", "area":
			if value, at := attribute(&token, "href"); at >= 0 && relative(value) && !strings.HasPrefix(strings.ToLower(strings.TrimSpace(value)), "javascript:") {
				s.warn("link to " + value + " is dead")
			}
		case "link":
			rel, _ := attribute(&token, "rel")
			href, _ := attribute(&token, "href")
			rel = strings.ToLower(rel)
			switch {
			case strings.Contains(rel, "stylesheet") && relative(href):
				sheet, data, ok := s.read(dir, href)
				if !ok {
					break
				}
				out.WriteString("<style")
				if media, _ := attribute(&token, "media"); media != "" {
					out.WriteString(` media="` + html.EscapeString(media) + `"`)
				}
				out.WriteString(">")
				out.WriteString(strings.ReplaceAll(s.css(filepath.Dir(sheet), string(data), 0), "</style", "<\\/style"))
				out.WriteString("</style>")
				continue
			case strings.Contains(rel, "icon") || strings.Contains(rel, "preload"):
				inline("href")
			}
		case "script":
			src, at := attribute(&token, "src")
			if at < 0 || !relative(src) {
				break
			}
			_, data, ok := s.read(dir, src)
			if !ok {
				break
			}
			dropAttributes(&token, "src", "integrity", "crossorigin")
			out.WriteString(token.String())
			out.WriteString(strings.NewReplacer("</script", "<\\/script", "<!--", "<\\!--").Replace(string(data)))
			if kind == html.SelfClosingTagToken {
				out.WriteString("</script>")
			}
			continue
		case "style":
			inStyle = kind == html.StartTagToken
		}
		if changed {
			out.WriteString(token.String())
		} else {
			out.Write(raw)
		}
	}
	return out.Bytes(), s.warnings, nil
}
