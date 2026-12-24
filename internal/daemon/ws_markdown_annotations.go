package daemon

import (
	"encoding/json"
	"fmt"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const (
	annotationSourceFile = "file"
	annotationSourceSeed = "seed"
)

type annotationDocumentSource struct {
	documentURI string
	kind        string
	path        string
	host        string
	seedID      string
	draftKey    store.HostPath
	seedTitle   string
}

func encodeURIComponent(value string) string {
	const hex = "0123456789ABCDEF"
	var out strings.Builder
	for _, b := range []byte(value) {
		if (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z') || (b >= '0' && b <= '9') || strings.ContainsRune("-_.!~*'()", rune(b)) {
			out.WriteByte(b)
			continue
		}
		out.WriteByte('%')
		out.WriteByte(hex[b>>4])
		out.WriteByte(hex[b&15])
	}
	return out.String()
}

func seedDocumentURI(seedID string) string {
	return "attn://seed/" + encodeURIComponent(seedID)
}

func fileDocumentURI(host, path string) string {
	uri := "attn://file/" + encodeURIComponent(filepath.Clean(path))
	if host != "" {
		uri += "?host=" + encodeURIComponent(host)
	}
	return uri
}

func (d *Daemon) resolveAnnotationDocumentSource(documentURI, kind string, path, host, seedID *string) (annotationDocumentSource, error) {
	source := annotationDocumentSource{
		documentURI: documentURI,
		kind:        strings.TrimSpace(kind),
		path:        strings.TrimSpace(protocol.Deref(path)),
		host:        strings.TrimSpace(protocol.Deref(host)),
		seedID:      strings.TrimSpace(protocol.Deref(seedID)),
	}
	if strings.TrimSpace(source.documentURI) == "" {
		return source, fmt.Errorf("document_uri is required")
	}
	switch source.kind {
	case annotationSourceFile:
		if source.path == "" {
			return source, fmt.Errorf("path is required for file source")
		}
		if source.seedID != "" {
			return source, fmt.Errorf("seed_id is not valid for file source")
		}
		if !filepath.IsAbs(source.path) {
			return source, fmt.Errorf("path must be absolute for file source: %s", source.path)
		}
		source.path = filepath.Clean(source.path)
		source.draftKey = store.HostPath{Host: d.machineFor(source.host).ID(), Path: source.path}
		if canonical := fileDocumentURI(source.host, source.path); source.documentURI != canonical {
			return source, fmt.Errorf("document_uri does not match typed file source: want %s", canonical)
		}
	case annotationSourceSeed:
		if source.seedID == "" {
			return source, fmt.Errorf("seed_id is required for seed source")
		}
		if source.path != "" || source.host != "" {
			return source, fmt.Errorf("path and host are not valid for seed source")
		}
		seed, _, err := d.readSeed(source.seedID)
		if err != nil {
			return source, err
		}
		source.seedID = seed.ID
		source.seedTitle = seed.Title
		canonical := seedDocumentURI(seed.ID)
		source.draftKey = store.HostPath{Host: d.store.MachineID(), Path: canonical}
		if source.documentURI != canonical {
			return source, fmt.Errorf("document_uri does not match typed seed source: want %s", canonical)
		}
	default:
		return source, fmt.Errorf("source_kind must be file or seed")
	}
	return source, nil
}

func annotationSourcePointers(source annotationDocumentSource) (path, host, seedID *string) {
	if source.path != "" {
		path = protocol.Ptr(source.path)
	}
	if source.host != "" {
		host = protocol.Ptr(source.host)
	}
	if source.seedID != "" {
		seedID = protocol.Ptr(source.seedID)
	}
	return
}

func (d *Daemon) handleMarkdownAnnotationsGet(client *wsClient, msg *protocol.MarkdownAnnotationsGetMessage) {
	source, sourceErr := d.resolveAnnotationDocumentSource(msg.DocumentUri, msg.SourceKind, msg.Path, msg.Host, msg.SeedID)
	if sourceErr == nil && source.seedID != "" {
		sourceErr = d.requireSeedInProfile(source.seedID, client.selectedProfile(), false)
	}
	path, host, seedID := annotationSourcePointers(source)
	result := protocol.MarkdownAnnotationsGetResultMessage{
		Event: protocol.EventMarkdownAnnotationsGetResult, RequestID: msg.RequestID,
		DocumentUri: source.documentURI, SourceKind: source.kind, Path: path, Host: host, SeedID: seedID,
		Annotations: []protocol.MarkdownAnnotation{},
	}
	defer func() { d.sendToClient(client, result) }()
	if sourceErr != nil {
		result.Error = protocol.Ptr("markdown_annotations_get: " + sourceErr.Error())
		return
	}
	draft, err := d.store.GetMarkdownAnnotationDraft(source.draftKey)
	if err != nil {
		d.logf("markdown_annotations_get: %s: %v", source.draftKey, err)
		result.Error = protocol.Ptr(err.Error())
		return
	}
	annotations, err := decodeMarkdownAnnotations(draft.Annotations)
	if err != nil {
		d.logf("markdown_annotations_get: %s: corrupt stored draft: %v", source.draftKey, err)
		result.Error = protocol.Ptr("stored annotation draft is corrupt: " + err.Error())
		return
	}
	result.Success, result.Annotations, result.Generation = true, annotations, draft.Generation
}

func (d *Daemon) handleMarkdownAnnotationsSave(client *wsClient, msg *protocol.MarkdownAnnotationsSaveMessage) {
	source, err := d.resolveAnnotationDocumentSource(msg.DocumentUri, msg.SourceKind, msg.Path, msg.Host, msg.SeedID)
	if err == nil && source.seedID != "" {
		err = d.requireSeedInProfile(source.seedID, client.selectedProfile(), false)
	}
	path, host, seedID := annotationSourcePointers(source)
	result := protocol.MarkdownAnnotationsSaveResultMessage{
		Event: protocol.EventMarkdownAnnotationsSaveResult, RequestID: msg.RequestID,
		DocumentUri: source.documentURI, SourceKind: source.kind, Path: path, Host: host, SeedID: seedID,
		Annotations: []protocol.MarkdownAnnotation{},
	}
	if err != nil {
		result.Error = protocol.Ptr("markdown_annotations_save: " + err.Error())
		d.sendToClient(client, result)
		return
	}
	annotations, generation, err := d.store.ChangeMarkdownAnnotations(source.draftKey, msg.Upserts, msg.RemovedIds, d.clock.Wall())
	if err != nil {
		d.logf("markdown_annotations_save: %s: %v", source.draftKey, err)
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
		return
	}
	result.Success = true
	result.Annotations = annotations
	result.Generation = generation
	d.sendToClient(client, result)
}

func decodeMarkdownAnnotations(raw string) ([]protocol.MarkdownAnnotation, error) {
	if strings.TrimSpace(raw) == "" {
		return []protocol.MarkdownAnnotation{}, nil
	}
	var annotations []protocol.MarkdownAnnotation
	if err := json.Unmarshal([]byte(raw), &annotations); err != nil {
		return nil, err
	}
	if annotations == nil {
		annotations = []protocol.MarkdownAnnotation{}
	}
	return annotations, nil
}
