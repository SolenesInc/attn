package files

import (
	"context"
	"errors"
	"fmt"
	"io"
)

var ErrChanged = errors.New("the file changed since it was opened; open it again")

var ErrCutShort = errors.New("the file changed or its machine stopped answering while attn read it; open it again")

type Info struct {
	Path      string `json:"path,omitempty"`
	Name      string `json:"name"`
	MediaType string `json:"media_type"`
	Bytes     int64  `json:"bytes"`
	Version   string `json:"version"`
	Text      bool   `json:"text,omitempty"`
	LeadsTo   string `json:"leads_to,omitempty"`
}

// NoFile refuses a path that names no file attn can read. The machine whose files it looked at fills
// in Machine.
type NoFile struct {
	Path      string `json:"path"`
	Irregular bool   `json:"irregular,omitempty"`
	Machine   string `json:"-"`
}

func (n *NoFile) Error() string {
	if n.Irregular {
		return fmt.Sprintf("%s on %s is not a regular file", n.Path, n.Machine)
	}
	return fmt.Sprintf("there is no file at %s on %s", n.Path, n.Machine)
}

type File interface {
	Info() Info
	Read(ctx context.Context, from, length int64) (io.ReadCloser, error)
}

type Viewer struct{ ProfileID string }

type Files struct {
	Here     func() string
	Find     func(by Viewer, at Address) (File, error)
	OpenHere func(by Viewer, path string) (File, error)
	Outpost  func(host string) string
	OpenOn   func(ctx context.Context, by Viewer, outpost, path string) (File, error)
}

func (f *Files) Open(ctx context.Context, by Viewer, at Address) (File, error) {
	file, err := f.open(ctx, by, at)
	var none *NoFile
	if errors.As(err, &none) && none.Machine == "" {
		none.Machine = f.Here()
	}
	return file, err
}

func (f *Files) open(ctx context.Context, by Viewer, at Address) (File, error) {
	path, named := at.(Path)
	if !named {
		return f.Find(by, at)
	}
	if outpost := f.Outpost(path.Host); outpost != "" {
		return f.OpenOn(ctx, by, outpost, path.Path)
	}
	return f.OpenHere(by, path.Path)
}

func (f *Files) Place(at Address, file File) (outpost, path string) {
	if named, ok := at.(Path); ok {
		outpost = f.Outpost(named.Host)
	}
	return outpost, file.Info().Path
}

func (f *Files) HereOn(machine string, at Address, file File) string {
	if outpost, path := f.Place(at, file); outpost == machine {
		return path
	}
	return ""
}

type watched struct {
	File
	report func(done int64)
}

func Watched(file File, report func(done int64)) File { return watched{File: file, report: report} }

func (w watched) Read(ctx context.Context, from, length int64) (io.ReadCloser, error) {
	content, err := w.File.Read(ctx, from, length)
	if err != nil {
		return nil, err
	}
	w.report(0)
	return &watchedStream{ReadCloser: content, report: w.report}, nil
}

type watchedStream struct {
	io.ReadCloser
	report func(done int64)
	done   int64
}

func (s *watchedStream) Read(p []byte) (int, error) {
	n, err := s.ReadCloser.Read(p)
	if n > 0 {
		s.done += int64(n)
		s.report(s.done)
	}
	return n, err
}

func checkRange(info Info, from, length int64) error {
	if from < 0 || length < 0 || from > info.Bytes || length > info.Bytes-from {
		return fmt.Errorf("%s holds %d bytes, not %d from %d", info.Name, info.Bytes, length, from)
	}
	return nil
}
