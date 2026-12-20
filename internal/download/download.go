// Package download fetches the programs attn installs on demand: an archive pinned by its digest, unpacked into a
// staging folder that replaces the program's folder only once it is whole.
package download

import (
	"archive/tar"
	"archive/zip"
	"compress/bzip2"
	"compress/gzip"
	"context"
	"crypto/sha256"
	"crypto/sha512"
	"encoding/hex"
	"errors"
	"fmt"
	"hash"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
)

// mostArchiveBytes is a tripwire on a download's size, so a server that streams without end fails here and not when
// the disk is full. Receipt (2026-12-20): the largest archive attn downloads, OpenCode 2.4.5 for linux-x64, is
// 133,365,866 bytes, by the Content-Length its release answers.
const mostArchiveBytes = 1 << 30

// versionFile, in the folder of a program attn downloaded, holds the version attn downloaded.
const versionFile = ".attn-version"

// Archive is one platform's download: where it is, and its digest as "<algorithm>:<hex>".
type Archive struct {
	URL    string `json:"url"`
	Digest string `json:"digest"`
}

// Install puts version of a program in dir. fill writes the program into, a folder beside dir, and may keep its
// working files in scratch; into replaces dir only once fill succeeds, so dir never holds a partial program.
func Install(dir, version string, fill func(scratch, into string) error) error {
	parent := filepath.Dir(dir)
	if err := os.MkdirAll(parent, 0o755); err != nil {
		return err
	}
	prefix := ".install-" + filepath.Base(dir) + "-"
	if stale, err := filepath.Glob(filepath.Join(parent, prefix+"*")); err == nil {
		for _, s := range stale {
			_ = os.RemoveAll(s)
		}
	}
	scratch, err := os.MkdirTemp(parent, prefix)
	if err != nil {
		return err
	}
	defer os.RemoveAll(scratch)
	into := filepath.Join(scratch, "program")
	if err := fill(scratch, into); err != nil {
		return err
	}
	if err := os.WriteFile(filepath.Join(into, versionFile), []byte(version+"\n"), 0o644); err != nil {
		return err
	}
	if err := os.RemoveAll(dir); err != nil {
		return err
	}
	return os.Rename(into, dir)
}

// Version is the version Install last put in dir, or "" when it put none there.
func Version(dir string) string {
	recorded, _ := os.ReadFile(filepath.Join(dir, versionFile))
	return strings.TrimSpace(string(recorded))
}

// Unpacked fetches archive into scratch, checks its digest, and unpacks it into into.
func Unpacked(ctx context.Context, archive Archive, scratch, into string) error {
	file := filepath.Join(scratch, "archive")
	if err := fetch(ctx, archive, file); err != nil {
		return err
	}
	if err := unpack(file, archive.URL, into); err != nil {
		return fmt.Errorf("unpack %s: %w", archive.URL, err)
	}
	return nil
}

func fetch(ctx context.Context, archive Archive, file string) error {
	algorithm, want, _ := strings.Cut(archive.Digest, ":")
	var sum hash.Hash
	switch algorithm {
	case "sha256":
		sum = sha256.New()
	case "sha512":
		sum = sha512.New()
	default:
		return fmt.Errorf("attn cannot check the digest %q of %s", archive.Digest, archive.URL)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, archive.URL, nil)
	if err != nil {
		return err
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return fmt.Errorf("download %s: %w", archive.URL, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("%s answered %s", archive.URL, resp.Status)
	}
	out, err := os.Create(file)
	if err != nil {
		return err
	}
	n, err := io.Copy(io.MultiWriter(out, sum), io.LimitReader(resp.Body, mostArchiveBytes+1))
	if closeErr := out.Close(); err == nil {
		err = closeErr
	}
	switch {
	case err != nil:
		return fmt.Errorf("download %s: %w", archive.URL, err)
	case n > mostArchiveBytes:
		return fmt.Errorf("%s sent more than %d bytes", archive.URL, mostArchiveBytes)
	case hex.EncodeToString(sum.Sum(nil)) != strings.ToLower(want):
		return fmt.Errorf("%s does not match its %s digest", archive.URL, algorithm)
	}
	return nil
}

func unpack(file, url, into string) error {
	if strings.HasSuffix(url, ".zip") {
		return unzip(file, into)
	}
	return untar(file, strings.HasSuffix(url, ".tar.bz2"), into)
}

func untar(file string, bz2 bool, into string) error {
	f, err := os.Open(file)
	if err != nil {
		return err
	}
	defer f.Close()
	var stream io.Reader
	if bz2 {
		stream = bzip2.NewReader(f)
	} else if stream, err = gzip.NewReader(f); err != nil {
		return err
	}
	r := tar.NewReader(stream)
	for {
		hdr, err := r.Next()
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return err
		}
		switch hdr.Typeflag {
		case tar.TypeDir:
			err = mkdir(into, hdr.Name)
		case tar.TypeReg:
			err = place(into, hdr.Name, hdr.FileInfo().Mode().Perm(), r)
		default:
			err = fmt.Errorf("%s is neither a file nor a folder", hdr.Name)
		}
		if err != nil {
			return err
		}
	}
}

func unzip(file, into string) error {
	z, err := zip.OpenReader(file)
	if err != nil {
		return err
	}
	defer z.Close()
	for _, entry := range z.File {
		mode := entry.Mode()
		switch {
		case mode.IsDir():
			err = mkdir(into, entry.Name)
		case mode.IsRegular():
			var r io.ReadCloser
			if r, err = entry.Open(); err == nil {
				err = place(into, entry.Name, mode.Perm(), r)
				r.Close()
			}
		default:
			err = fmt.Errorf("%s is neither a file nor a folder", entry.Name)
		}
		if err != nil {
			return err
		}
	}
	return nil
}

func inside(into, name string) (string, error) {
	if !filepath.IsLocal(name) {
		return "", fmt.Errorf("%s is outside the archive", name)
	}
	return filepath.Join(into, name), nil
}

func mkdir(into, name string) error {
	path, err := inside(into, name)
	if err != nil {
		return err
	}
	return os.MkdirAll(path, 0o755)
}

func place(into, name string, perm os.FileMode, r io.Reader) error {
	path, err := inside(into, name)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	out, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, perm|0o200)
	if err != nil {
		return err
	}
	_, err = io.Copy(out, r)
	if closeErr := out.Close(); err == nil {
		err = closeErr
	}
	return err
}
