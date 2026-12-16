package git

import (
	"bufio"
	"bytes"
	"context"
	"errors"
	"io"
	"os/exec"
	"strconv"
	"strings"
	"unicode/utf8"
)

type GrepHit struct {
	Path string
	Line int
	Text string
}

func (c *Client) ListFiles(ctx context.Context, root string) ([]string, error) {
	out, err := c.outputWithEnv(ctx, OpMetadata, root, nil, nil, "ls-files", "-z", "--cached", "--others", "--exclude-standard")
	if err != nil {
		return nil, err
	}
	return splitNUL(out), nil
}

func (c *Client) ListFilesMatching(ctx context.Context, root string, globs []string) ([]string, error) {
	args := []string{"ls-files", "-z", "--cached", "--others", "--exclude-standard", "--"}
	for _, glob := range globs {
		args = append(args, ":(glob)"+glob)
	}
	out, err := c.outputWithEnv(ctx, OpMetadata, root, nil, nil, args...)
	if err != nil {
		return nil, err
	}
	return splitNUL(out), nil
}

type GrepResult struct {
	Hits    []GrepHit
	Crowded []string
	More    bool
}

func (c *Client) Grep(ctx context.Context, root, query string, perFile, limit, lineBytes int) (GrepResult, error) {
	var result GrepResult
	inFile := map[string]int{}
	read := func(stdout io.Reader) bool {
		lines := bufio.NewReader(stdout)
		for {
			record, err := lines.ReadBytes('\n')
			if hit, ok := grepHit(record); ok {
				inFile[hit.Path]++
				switch {
				case inFile[hit.Path] <= perFile && len(result.Hits) == limit:
					result.More = true
					return true
				case inFile[hit.Path] <= perFile:
					hit.Text = aroundMatch(hit.Text, query, lineBytes)
					result.Hits = append(result.Hits, hit)
				case inFile[hit.Path] == perFile+1:
					result.Crowded = append(result.Crowded, hit.Path)
				}
			}
			if err != nil {
				return false
			}
		}
	}
	args := []string{"grep", "-z", "-n", "-I", "-F", "-i", "--untracked", "--no-color", "-e", query, "--"}
	_, err := launchGit(ctx, OpMetadata, defaultTimeout(OpMetadata), gitProcess{dir: root, env: mergedCommandEnv(nil), read: read}, args...)
	err = withStderr(args, err)
	var exitErr *exec.ExitError
	if errors.As(err, &exitErr) && exitErr.ExitCode() == 1 {
		return GrepResult{}, nil
	}
	if err != nil {
		return GrepResult{}, err
	}
	return result, nil
}

func grepHit(record []byte) (GrepHit, bool) {
	parts := bytes.SplitN(bytes.TrimSuffix(record, []byte("\n")), []byte{0}, 3)
	if len(parts) != 3 {
		return GrepHit{}, false
	}
	line, err := strconv.Atoi(string(parts[1]))
	if err != nil {
		return GrepHit{}, false
	}
	return GrepHit{Path: string(parts[0]), Line: line, Text: strings.TrimRight(string(parts[2]), "\r")}, true
}

func aroundMatch(line, query string, width int) string {
	if len(line) <= width {
		return line
	}
	at := 0
	if lower := strings.ToLower(line); len(lower) == len(line) {
		at = max(strings.Index(lower, strings.ToLower(query)), 0)
	}
	start := runeStart(line, max(0, at-width/8))
	end := runeStart(line, min(len(line), start+width))
	part := line[start:end]
	if start > 0 {
		part = "…" + part
	}
	if end < len(line) {
		part += "…"
	}
	return part
}

func runeStart(s string, i int) int {
	for i > 0 && i < len(s) && !utf8.RuneStart(s[i]) {
		i--
	}
	return i
}
