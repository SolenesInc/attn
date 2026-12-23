package files

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"unicode/utf8"

	"golang.org/x/sys/unix"

	"github.com/victorarias/attn/internal/filetypes"
)

type local struct {
	path string
	info Info
}

func FromHomeFolder(path string) string {
	if rest, ok := strings.CutPrefix(path, "~/"); ok {
		if home, err := os.UserHomeDir(); err == nil {
			return filepath.Join(home, rest)
		}
	}
	return path
}

func OpenPath(path, dataFolder string) (File, error) {
	path = FromHomeFolder(path)
	if !filepath.IsAbs(path) {
		return nil, fmt.Errorf("the path must be absolute: %s", path)
	}
	resolved, err := filepath.EvalSymlinks(path)
	if err != nil {
		return nil, noFile(path, err)
	}
	inside, err := isInside(filepath.Dir(resolved), dataFolder)
	if err != nil {
		return nil, err
	}
	if inside {
		return nil, fmt.Errorf("%s is in attn's own data folder, and attn opens no path there", path)
	}
	return openResolved(path, resolved)
}

func OpenInside(folder, path string) (File, error) {
	path = filepath.FromSlash(path)
	if !filepath.IsLocal(path) {
		return nil, fmt.Errorf("%s is not a path inside %s", path, folder)
	}
	path = filepath.Join(folder, path)
	resolved, err := filepath.EvalSymlinks(path)
	if err != nil {
		return nil, noFile(path, err)
	}
	inside, err := isInside(filepath.Dir(resolved), folder)
	if err != nil {
		return nil, err
	}
	if !inside {
		return nil, fmt.Errorf("%s leads out of %s", path, folder)
	}
	return openResolved(path, resolved)
}

func OpenHeld(path, name, mediaType string) (File, error) {
	return openHere(path, Info{Path: path, Name: name, MediaType: mediaType})
}

func openResolved(path, resolved string) (File, error) {
	link, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	name := filepath.Base(path)
	info := Info{Path: path, Name: name, MediaType: filetypes.MediaType(name)}
	if link.Mode()&os.ModeSymlink != 0 {
		info.LeadsTo = resolved
	}
	return openHere(resolved, info)
}

func isInside(folder, parent string) (bool, error) {
	outer, err := os.Stat(parent)
	if err != nil {
		return false, err
	}
	for {
		inner, err := os.Stat(folder)
		if err != nil {
			return false, err
		}
		if os.SameFile(inner, outer) {
			return true, nil
		}
		up := filepath.Dir(folder)
		if up == folder {
			return false, nil
		}
		folder = up
	}
}

func openHere(path string, info Info) (File, error) {
	opened, stat, err := openRegular(path)
	if err != nil {
		return nil, noFile(info.Path, err)
	}
	defer opened.Close()
	info.Bytes, info.Version = stat.Size(), versionOf(stat)
	head := make([]byte, min(sniffedBytes, stat.Size()))
	n, err := opened.ReadAt(head, 0)
	if err != nil && err != io.EOF {
		return nil, err
	}
	info.Text = beginsAsText(head[:n], stat.Size())
	return &local{path: path, info: info}, nil
}

const sniffedBytes = 8 << 10

func beginsAsText(head []byte, size int64) bool {
	if int64(len(head)) < size {
		head = withoutCutRune(head)
	}
	return utf8.Valid(head) && !bytes.Contains(head, []byte{0})
}

func withoutCutRune(head []byte) []byte {
	for back := 1; back < utf8.UTFMax && back <= len(head); back++ {
		if last := head[len(head)-back:]; utf8.RuneStart(last[0]) {
			if !utf8.FullRune(last) {
				return head[:len(head)-back]
			}
			break
		}
	}
	return head
}

var errIrregular = errors.New("not a regular file")

// noFile is err, or the NoFile it amounts to. A file opened by the path it is at follows no
// symbolic link, which the kernel says with ELOOP.
func noFile(path string, err error) error {
	switch {
	case errors.Is(err, os.ErrNotExist), errors.Is(err, unix.ENOTDIR):
		return &NoFile{Path: path}
	case errors.Is(err, errIrregular), errors.Is(err, unix.ELOOP):
		return &NoFile{Path: path, Irregular: true}
	}
	return err
}

func openRegular(path string) (*os.File, os.FileInfo, error) {
	opened, err := os.OpenFile(path, os.O_RDONLY|unix.O_NOFOLLOW|unix.O_NONBLOCK, 0)
	if err != nil {
		return nil, nil, err
	}
	stat, err := opened.Stat()
	if err == nil && !stat.Mode().IsRegular() {
		err = errIrregular
	}
	if err != nil {
		_ = opened.Close()
		return nil, nil, err
	}
	return opened, stat, nil
}

func versionOf(stat os.FileInfo) string {
	return fmt.Sprintf("%d-%d", stat.Size(), stat.ModTime().UnixNano())
}

func (l *local) Info() Info { return l.info }

func (l *local) Read(ctx context.Context, from, length int64) (io.ReadCloser, error) {
	if err := checkRange(l.info, from, length); err != nil {
		return nil, err
	}
	opened, stat, err := openRegular(l.path)
	if errors.Is(err, os.ErrNotExist) {
		return nil, ErrChanged
	}
	if err != nil {
		return nil, err
	}
	if versionOf(stat) != l.info.Version {
		_ = opened.Close()
		return nil, ErrChanged
	}
	return &localStream{ctx: ctx, file: opened, version: l.info.Version, at: from, left: length}, nil
}

type localStream struct {
	ctx      context.Context
	file     *os.File
	version  string
	at, left int64
}

func (s *localStream) Read(p []byte) (int, error) {
	if s.left == 0 {
		return 0, io.EOF
	}
	if err := s.ctx.Err(); err != nil {
		return 0, err
	}
	n, err := s.file.ReadAt(p[:min(int64(len(p)), s.left)], s.at)
	if err != nil && err != io.EOF {
		return 0, err
	}
	stat, err := s.file.Stat()
	if err != nil {
		return 0, err
	}
	if n == 0 && len(p) > 0 || versionOf(stat) != s.version {
		return 0, ErrChanged
	}
	s.at += int64(n)
	s.left -= int64(n)
	return n, nil
}

func (s *localStream) Close() error { return s.file.Close() }
