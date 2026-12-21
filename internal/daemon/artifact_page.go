package daemon

import (
	_ "embed"
	"encoding/json"
	"html"
	"net/http"
	"regexp"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/protocol"
)

const (
	artifactPickPath    = "/pick/"
	artifactCommentPath = "/comment"
	artifactPagePolicy  = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; frame-src http://%s; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
)

var (
	//go:embed artifact_page/page.html
	artifactPageHTML string
	//go:embed artifact_page/page.js
	artifactPageScript []byte
	//go:embed artifact_page/page.css
	artifactPageStyle []byte
	//go:embed artifact_page/pick.js
	artifactPickLayer []byte

	artifactDoctype = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`(?is)^\x{FEFF}?(?:\s|<!--.*?-->)*<!doctype[^>]*>`)
	})
)

func withPickLayer(page []byte) []byte {
	at := len(artifactDoctype().Find(page))
	return slices.Concat(page[:at], []byte("<script>"), artifactPickLayer, []byte("</script>"), page[at:])
}

func (d *Daemon) serveArtifactPage(w http.ResponseWriter, r *http.Request, id string) {
	if r.Method == http.MethodPost && r.URL.Path == artifactCommentPath {
		d.serveArtifactPageComment(w, r, id)
		return
	}
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		http.Error(w, "an artifact's page only takes its comments", http.StatusMethodNotAllowed)
		return
	}
	artifact, ok := d.servedArtifact(w, id)
	if !ok {
		return
	}
	switch r.URL.Path {
	case "/":
		_, artifactHost, _ := strings.Cut(strings.ToLower(r.Host), ".")
		w.Header().Set("Content-Security-Policy", strings.Replace(artifactPagePolicy, "%s", artifactHost, 1))
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		_, _ = w.Write([]byte(strings.ReplaceAll(artifactPageHTML, "{{name}}", html.EscapeString(artifact.Name))))
	case "/page.js":
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
		_, _ = w.Write(artifactPageScript)
	case "/page.css":
		w.Header().Set("Content-Type", "text/css; charset=utf-8")
		_, _ = w.Write(artifactPageStyle)
	case "/events":
		d.serveArtifactEvents(w, r, artifact.ProfileID, artifact.ID)
	default:
		http.Error(w, "an artifact's page only serves the page, its events and its comments", http.StatusNotFound)
	}
}

func (d *Daemon) serveArtifactPageComment(w http.ResponseWriter, r *http.Request, id string) {
	if !strings.EqualFold(r.Header.Get("Origin"), "http://"+r.Host) {
		http.Error(w, "only the artifact's page sends comments on it", http.StatusForbidden)
		return
	}
	artifact, ok := d.servedArtifact(w, id)
	if !ok {
		return
	}
	var batch struct {
		Window   protocol.ArtifactWindow    `json:"window"`
		Comments []protocol.ArtifactComment `json:"comments"`
	}
	if err := json.NewDecoder(r.Body).Decode(&batch); err != nil {
		http.Error(w, "the comments are not JSON: "+err.Error(), http.StatusBadRequest)
		return
	}
	if err := d.commentOnArtifact(artifact.ProfileID, protocol.ArtifactCommentMessage{ArtifactID: artifact.ID, Window: batch.Window, Comments: batch.Comments}); err != nil {
		http.Error(w, err.Error(), http.StatusUnprocessableEntity)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}
