package daemon

import (
	"context"
	"errors"
	"fmt"
	"net/url"
	posixpath "path"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

type docWriteResult struct {
	hash     string
	conflict bool
	version  int
}

type docBacking interface {
	Key() string
	Display() string
	Host() string
	Path() string
	LocalRoot() string
	IsNotebook() bool
	Read(ctx context.Context) (content string, exists bool, err error)
	Write(ctx context.Context, text, baseHash string) (docWriteResult, error)
	WithWriteLock(fn func() (hash string, wrote bool))
	AfterWrite(text string, res docWriteResult)
	NotifyChanged()
	Move(newRel string) docBacking
}

type localDocBacking struct {
	d        *Daemon
	root     string
	rel      string
	abs      string
	notebook bool
}

type remoteDocBacking struct {
	d         *Daemon
	profileID string
	host      string
	path      string
}

func docBackingKey(host, cleanPath string) string {
	if host == "" {
		return filepath.Clean(cleanPath)
	}
	return "attn://file/" + encodeURIComponent(posixpath.Clean(cleanPath)) + "?host=" + encodeURIComponent(host)
}

func (d *Daemon) backingFromStoredKey(profileID, key string) (docBacking, bool) {
	if rest, ok := strings.CutPrefix(key, "attn://file/"); ok {
		encPath, encHost, hasHost := strings.Cut(rest, "?host=")
		if !hasHost {
			return nil, false
		}
		rawPath, err := url.PathUnescape(encPath)
		if err != nil || !strings.HasPrefix(rawPath, "/") {
			return nil, false
		}
		host, err := url.PathUnescape(encHost)
		if err != nil || host == "" {
			return nil, false
		}
		return remoteDocBacking{d: d, profileID: profileID, host: host, path: posixpath.Clean(rawPath)}, true
	}
	clean := filepath.Clean(key)
	if !filepath.IsAbs(clean) {
		return nil, false
	}
	if nbRoot, err := d.notebookRoot(profileID); err == nil {
		if rel, err := filepath.Rel(nbRoot, clean); err == nil && rel != "." && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
			if cleanRel, cleanErr := fsdoc.CleanPath(filepath.ToSlash(rel)); cleanErr == nil {
				return d.notebookDocBacking(nbRoot, cleanRel), true
			}
		}
	}
	if err := d.allowedDocumentWrite(profileID, clean); err != nil {
		d.logf("live document %s stays closed: %v", clean, err)
		return nil, false
	}
	return localDocBacking{
		d:    d,
		root: filepath.Dir(clean),
		rel:  filepath.Base(clean),
		abs:  clean,
	}, true
}

func (d *Daemon) notebookDocBacking(root, rel string) docBacking {
	cleanRel := posixpath.Clean(strings.TrimPrefix(filepath.ToSlash(rel), "/"))
	return localDocBacking{
		d:        d,
		root:     filepath.Clean(root),
		rel:      cleanRel,
		abs:      filepath.Join(root, filepath.FromSlash(cleanRel)),
		notebook: true,
	}
}

func isSupportedDocPath(p string) bool {
	ext := strings.ToLower(posixpath.Ext(p))
	return ext == ".md" || ext == ".attndoc"
}

func (d *Daemon) resolveDocBacking(profileID, rawHost, rawPath, callerDir string) (docBacking, error) {
	rawPath = strings.TrimSpace(rawPath)
	if rawPath == "" {
		return nil, errors.New("a document path is required")
	}
	host := ""
	if strings.TrimSpace(rawHost) != "" {
		host = d.machineFor(strings.TrimSpace(rawHost)).Outpost()
	}
	if host != "" {
		if !strings.HasPrefix(rawPath, "/") {
			if callerDir == "" || !strings.HasPrefix(callerDir, "/") {
				return nil, fmt.Errorf("the path must be absolute: %s", rawPath)
			}
			rawPath = posixpath.Join(callerDir, rawPath)
		}
		clean := posixpath.Clean(rawPath)
		if !isSupportedDocPath(clean) {
			return nil, fmt.Errorf("%s is not a markdown or attn doc file", clean)
		}
		return remoteDocBacking{d: d, profileID: profileID, host: host, path: clean}, nil
	}
	nbRoot, nbErr := d.notebookRoot(profileID)
	if !filepath.IsAbs(rawPath) {
		if callerDir != "" {
			rawPath = filepath.Join(callerDir, rawPath)
		} else {
			if nbErr != nil {
				return nil, nbErr
			}
			rel, err := fsdoc.CleanPath(rawPath)
			if err != nil {
				return nil, err
			}
			if !isSupportedDocPath(rel) {
				return nil, fmt.Errorf("%s is not a markdown or attn doc file", rel)
			}
			return d.notebookDocBacking(nbRoot, rel), nil
		}
	}
	clean := filepath.Clean(rawPath)
	if !isSupportedDocPath(filepath.ToSlash(clean)) {
		return nil, fmt.Errorf("%s is not a markdown or attn doc file", clean)
	}
	if nbErr == nil {
		if rel, err := filepath.Rel(nbRoot, clean); err == nil && rel != "." && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
			if cleanRel, cleanErr := fsdoc.CleanPath(filepath.ToSlash(rel)); cleanErr == nil {
				return d.notebookDocBacking(nbRoot, cleanRel), nil
			}
		}
	}
	dir := filepath.Dir(clean)
	if err := d.allowedDocumentWrite(profileID, clean); err != nil {
		return nil, err
	}
	return localDocBacking{
		d:    d,
		root: dir,
		rel:  filepath.Base(clean),
		abs:  clean,
	}, nil
}

func (b localDocBacking) Key() string       { return b.abs }
func (b localDocBacking) Host() string      { return "" }
func (b localDocBacking) Path() string      { return b.abs }
func (b localDocBacking) LocalRoot() string { return b.root }
func (b localDocBacking) IsNotebook() bool  { return b.notebook }

func (b localDocBacking) Display() string {
	if b.notebook {
		return b.rel
	}
	return b.abs
}

func (b localDocBacking) fs() *fsdoc.Store {
	if b.notebook {
		return b.d.fsStore(b.root)
	}
	return b.d.fsStore(b.root).WithDotPaths()
}

func (b localDocBacking) Read(_ context.Context) (string, bool, error) {
	store := b.fs()
	exists, err := store.Exists(b.rel)
	if err != nil || !exists {
		return "", false, err
	}
	content, _, err := store.Read(b.rel)
	return string(content), true, err
}

func (b localDocBacking) Write(_ context.Context, text, baseHash string) (docWriteResult, error) {
	hash, conflict, err := b.fs().Write(b.rel, []byte(text), baseHash)
	if err != nil {
		return docWriteResult{}, err
	}
	if conflict != nil {
		return docWriteResult{conflict: true}, nil
	}
	return docWriteResult{hash: hash}, nil
}

func (b localDocBacking) WithWriteLock(fn func() (hash string, wrote bool)) {
	b.d.mutateRoot(b.root, func() []notebook.SelfWrite {
		hash, wrote := fn()
		if !wrote {
			return nil
		}
		return []notebook.SelfWrite{{Rel: b.rel, Hash: hash}}
	})
}

func (b localDocBacking) AfterWrite(text string, res docWriteResult) {
	b.d.syncLocalWrittenTileDocument(b.abs, text, res.hash)
}

func (b localDocBacking) NotifyChanged() {
	b.d.broadcastFsChanged(b.root, originUI, b.rel)
}

func (b localDocBacking) Move(newRel string) docBacking {
	cleanRel := posixpath.Clean(strings.TrimPrefix(filepath.ToSlash(newRel), "/"))
	b.rel = cleanRel
	b.abs = filepath.Join(b.root, filepath.FromSlash(cleanRel))
	return b
}

func (b remoteDocBacking) Key() string       { return docBackingKey(b.host, b.path) }
func (b remoteDocBacking) Display() string   { return b.path }
func (b remoteDocBacking) Host() string      { return b.host }
func (b remoteDocBacking) Path() string      { return b.path }
func (b remoteDocBacking) LocalRoot() string { return "" }
func (b remoteDocBacking) IsNotebook() bool  { return false }

func (b remoteDocBacking) Read(ctx context.Context) (string, bool, error) {
	callCtx, cancel := context.WithTimeout(ctx, sharedHostProbeTimeout)
	defer cancel()
	msg := protocol.TileDocumentReadMessage{
		Cmd:       protocol.CmdTileDocumentRead,
		Host:      protocol.Ptr(b.host),
		Path:      b.path,
		ProfileID: b.profileID,
	}
	document, err := Call[protocol.TileDocument](callCtx, b.d.router(), msg)
	if err != nil {
		wrapped := b.d.tileDocumentError(b.host, err)
		if isTileDocNotFound(wrapped.Error()) {
			return "", false, nil
		}
		return "", false, wrapped
	}
	if document.Error != nil {
		if isTileDocNotFound(*document.Error) {
			return "", false, nil
		}
		return "", false, errors.New(*document.Error)
	}
	return document.Content, true, nil
}

func (b remoteDocBacking) Write(ctx context.Context, text, baseHash string) (docWriteResult, error) {
	callCtx, cancel := context.WithTimeout(ctx, sharedHostProbeTimeout)
	defer cancel()
	msg := protocol.TileDocumentWriteMessage{
		Cmd:       protocol.CmdTileDocumentWrite,
		Host:      protocol.Ptr(b.host),
		Path:      b.path,
		ProfileID: b.profileID,
		Content:   text,
	}
	if baseHash != "" {
		msg.BaseHash = protocol.Ptr(baseHash)
	}
	result, err := Call[protocol.TileDocumentWriteResultMessage](callCtx, b.d.router(), msg)
	if err != nil {
		return docWriteResult{}, b.d.tileDocumentError(b.host, err)
	}
	if !result.Success {
		return docWriteResult{}, errors.New(protocol.Deref(result.Error))
	}
	if protocol.Deref(result.Conflict) {
		return docWriteResult{conflict: true}, nil
	}
	return docWriteResult{
		hash:    protocol.Deref(result.Hash),
		version: protocol.Deref(result.Version),
	}, nil
}

func (b remoteDocBacking) WithWriteLock(fn func() (hash string, wrote bool)) {
	fn()
}

func (b remoteDocBacking) AfterWrite(text string, res docWriteResult) {
	if res.version > 0 {
		b.d.recordWrittenTileDocument(tileDocument{host: b.host, path: b.path, profileID: b.profileID}, text, res.hash, res.version)
	}
}

func (b remoteDocBacking) NotifyChanged() {}

func (b remoteDocBacking) Move(_ string) docBacking { return b }

func isTileDocNotFound(message string) bool {
	return strings.Contains(message, "file not found:") || strings.Contains(message, "no such file or directory")
}

type seedDocBacking struct {
	d         *Daemon
	profileID string
	seedID    string
	actor     who.Actor
}

func (b seedDocBacking) Key() string       { return "attn://seed/" + b.seedID }
func (b seedDocBacking) Display() string   { return "seed:" + b.seedID }
func (b seedDocBacking) Host() string      { return "" }
func (b seedDocBacking) Path() string      { return "seed:" + b.seedID }
func (b seedDocBacking) LocalRoot() string { return "" }
func (b seedDocBacking) IsNotebook() bool  { return false }

func seedBackingDoc(sb garden.SeedBody) attndoc.Doc {
	if sb.HasDoc() && len(sb.Doc.Blocks) > 0 {
		return attndoc.CloneDoc(*sb.Doc)
	}
	doc := sb.ResolveDoc()
	if len(doc.Blocks) == 0 {
		doc.Blocks = []attndoc.Block{{ID: "b_01", T: attndoc.BlockParagraph}}
	}
	return doc
}

func seedBackingCanonical(sb garden.SeedBody) ([]byte, error) {
	if sb.HasDoc() && len(sb.Doc.Blocks) > 0 {
		return sb.DocJSON, nil
	}
	return attndoc.MarshalCanonical(seedBackingDoc(sb))
}

func seedBackingHash(sb garden.SeedBody) string {
	raw, err := seedBackingCanonical(sb)
	if err != nil {
		return ""
	}
	return notebook.Hash(raw)
}

func (b seedDocBacking) Read(_ context.Context) (string, bool, error) {
	seed, _, err := b.d.readSeed(b.seedID)
	if err != nil {
		return "", false, nil
	}
	if b.profileID != "" && seed.ProfileID != b.profileID {
		return "", false, nil
	}
	sb, err := b.d.readSeedBodyDoc(b.seedID)
	if err != nil {
		return "", false, err
	}
	raw, err := seedBackingCanonical(sb)
	if err != nil {
		return "", false, err
	}
	return string(raw), true, nil
}

func (b seedDocBacking) Write(_ context.Context, text, baseHash string) (docWriteResult, error) {
	seed, _, err := b.d.readSeed(b.seedID)
	if err != nil || (b.profileID != "" && seed.ProfileID != b.profileID) {
		return docWriteResult{}, fmt.Errorf("seed %s not found", b.seedID)
	}
	raw := []byte(text)
	nextDoc, err := attndoc.ParseStrict(raw)
	if err != nil {
		return docWriteResult{}, err
	}
	actor := b.actor
	if actor.IsZero() {
		actor = who.User()
	}
	if err := b.d.commitSeedInlineDocEdit(b.seedID, nextDoc, raw, baseHash, actor); err != nil {
		var conflict seedBodyConflictError
		if errors.As(err, &conflict) {
			return docWriteResult{conflict: true}, nil
		}
		return docWriteResult{}, err
	}
	return docWriteResult{hash: notebook.Hash(raw)}, nil
}

func (b seedDocBacking) WithWriteLock(fn func() (hash string, wrote bool)) {
	fn()
}

func (b seedDocBacking) AfterWrite(_ string, _ docWriteResult) {}
func (b seedDocBacking) NotifyChanged()                        {}
func (b seedDocBacking) Move(_ string) docBacking              { return b }
