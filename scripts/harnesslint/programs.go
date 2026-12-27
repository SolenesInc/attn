package main

import (
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
)

var (
	rustWrites     = regexp.MustCompile(`\bfs::write\(|\bFile::create(_new)?\(`)
	rustModes      = regexp.MustCompile(`\bfs::set_permissions\(`)
	rustMode       = regexp.MustCompile(`from_mode\((.*)\)$`)
	rustRunsChmod  = regexp.MustCompile(`Command::new\("chmod"\)`)
	lineWithIndent = regexp.MustCompile(`(?m)^( *)\S`)
)

func programsWrittenInRust() ([]string, error) {
	var found []string
	for _, root := range appRoots {
		err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if entry.IsDir() {
				if appSkippedDirs[entry.Name()] {
					return filepath.SkipDir
				}
				return nil
			}
			if filepath.Ext(path) != ".rs" {
				return nil
			}
			text, err := os.ReadFile(path)
			found = append(found, programsWritten(path, string(text))...)
			return err
		})
		if err != nil {
			return nil, err
		}
	}
	return found, nil
}

func programsWritten(path, text string) []string {
	var found []string
	refuse := func(at int, what string) {
		found = append(found, fmt.Sprintf("%s:%d: %s", path, strings.Count(text[:at], "\n")+1, what))
	}
	for _, at := range rustRunsChmod.FindAllStringIndex(text, -1) {
		refuse(at[0], "runs chmod")
	}
	for _, mode := range rustModes.FindAllStringIndex(text, -1) {
		changed := rustArguments(text[mode[1]:])
		if len(changed) < 2 || !mayRun(changed[1]) {
			continue
		}
		for _, write := range rustWrites.FindAllStringIndex(text[:mode[0]], -1) {
			written := rustArguments(text[write[1]:])
			if len(written) > 0 && written[0] == changed[0] && inOneBlock(text, write[0], mode[0]) {
				refuse(mode[0], "makes "+changed[0]+", which it wrote, a program")
				break
			}
		}
	}
	return found
}

func mayRun(permissions string) bool {
	mode := rustMode.FindStringSubmatch(permissions)
	if mode == nil {
		return true
	}
	bits, err := strconv.ParseUint(mode[1], 0, 32)
	return err != nil || bits&0o111 != 0
}

// rustArguments is the arguments of the call whose text begins after its opening parenthesis, without the references.
func rustArguments(text string) []string {
	var arguments []string
	depth, start, inString := 0, 0, false
	add := func(end int) {
		argument := strings.TrimLeft(strings.Join(strings.Fields(text[start:end]), " "), "&")
		if argument != "" {
			arguments = append(arguments, argument)
		}
	}
	for at := 0; at < len(text); at++ {
		switch char := text[at]; {
		case inString && char == '\\':
			at++
		case char == '"':
			inString = !inString
		case inString:
		case strings.IndexByte("([{", char) >= 0:
			depth++
		case strings.IndexByte(")]}", char) >= 0:
			if depth == 0 {
				add(at)
				return arguments
			}
			depth--
		case char == ',' && depth == 0:
			add(at)
			start = at + 1
		}
	}
	return arguments
}

// inOneBlock reads the indentation that rustfmt gives: the block of a write is over at the first line indented less.
func inOneBlock(text string, write, change int) bool {
	line := strings.LastIndexByte(text[:write], '\n') + 1
	lines := lineWithIndent.FindAllStringSubmatch(text[line:change], -1)
	for _, later := range lines {
		if len(later[1]) < len(lines[0][1]) {
			return false
		}
	}
	return true
}
