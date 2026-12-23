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
	Name      string `json:"name"`
	MediaType string `json:"media_type"`
	Bytes     int64  `json:"bytes"`
	Version   string `json:"version"`
	Linked    bool   `json:"linked,omitempty"`
}

type File interface {
	Info() Info
	Read(ctx context.Context, from, length int64) (io.ReadCloser, error)
}

type Viewer struct{ ProfileID string }

type Held struct{ Path, Name string }

type Files struct {
	DataFolder string
	Find       func(by Viewer, at Address) (Held, error)
	Outpost    func(host string) string
	OpenOn     func(ctx context.Context, outpost, path string) (File, error)
}

func (f *Files) Open(ctx context.Context, by Viewer, at Address) (File, error) {
	path, named := at.(Path)
	if !named {
		held, err := f.Find(by, at)
		if err != nil {
			return nil, err
		}
		return openHere(held.Path, held.Name, false)
	}
	if outpost := f.Outpost(path.Host); outpost != "" {
		return f.OpenOn(ctx, outpost, path.Path)
	}
	return OpenPath(path.Path, f.DataFolder)
}

func (f *Files) Place(at Address, file File) (outpost, path string) {
	if named, ok := at.(Path); ok {
		return f.Outpost(named.Host), named.Path
	}
	return "", file.(*local).path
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
