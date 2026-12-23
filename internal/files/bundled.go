package files

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"io"

	"github.com/victorarias/attn/internal/filetypes"
)

type bundled struct {
	info Info
	load func() ([]byte, error)
}

func OpenBundled(name string, load func() ([]byte, error)) (File, error) {
	content, err := load()
	if err != nil {
		return nil, err
	}
	return &bundled{load: load, info: Info{Name: name, MediaType: filetypes.MediaType(name), Bytes: int64(len(content)), Version: bundledVersion(name, content), Text: beginsAsText(content, int64(len(content)))}}, nil
}

func bundledVersion(name string, content []byte) string {
	sum := sha256.New()
	_, _ = io.WriteString(sum, name+"\x00")
	_, _ = sum.Write(content)
	return hex.EncodeToString(sum.Sum(nil))
}

func (b *bundled) Info() Info { return b.info }

func (b *bundled) Read(_ context.Context, from, length int64) (io.ReadCloser, error) {
	if err := checkRange(b.info, from, length); err != nil {
		return nil, err
	}
	content, err := b.load()
	if err != nil {
		return nil, err
	}
	if bundledVersion(b.info.Name, content) != b.info.Version {
		return nil, ErrChanged
	}
	return io.NopCloser(bytes.NewReader(content[from : from+length])), nil
}
