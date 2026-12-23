package files

import (
	"context"
	"errors"
	"fmt"
	"io"
)

var ErrChanged = errors.New("the file changed since it was opened; open it again")

type Info struct {
	Name      string `json:"name"`
	MediaType string `json:"media_type"`
	Bytes     int64  `json:"bytes"`
	Version   string `json:"version"`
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
		return openHere(held.Path, held.Name)
	}
	if outpost := f.Outpost(path.Host); outpost != "" {
		return f.OpenOn(ctx, outpost, path.Path)
	}
	return OpenPath(path.Path, f.DataFolder)
}

func (f *Files) HereOn(machine string, at Address, file File) string {
	path, named := at.(Path)
	if named && f.Outpost(path.Host) == machine {
		return path.Path
	}
	if local, ok := file.(*local); ok && machine == "" {
		return local.path
	}
	return ""
}

func checkRange(info Info, from, length int64) error {
	if from < 0 || length < 0 || from > info.Bytes || length > info.Bytes-from {
		return fmt.Errorf("%s holds %d bytes, not %d from %d", info.Name, info.Bytes, length, from)
	}
	return nil
}
