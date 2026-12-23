package textdiff

import (
	"slices"
	"strings"
)

// Version is a text as one of several writers left it.
type Version struct {
	Text string
	// Own marks a version that the reader of Standing's lists wrote.
	Own bool
}

// Standing tells the reader of the first version, who also wrote the Own ones, what others did to the text since: the
// lines they took out that are still out of the newest version, and the lines of the newest version that the reader has
// not seen. A line is in a text or it is not, so one that only moved is in neither list. Blank lines do not count.
func Standing(versions []Version) (takenOut, putIn []string) {
	if len(versions) == 0 {
		return nil, nil
	}
	known := saidLines(versions[0].Text)
	previous := known
	for _, version := range versions[1:] {
		text := saidLines(version.Text)
		if version.Own {
			takenOut = append(takenOut, without(known, previous)...)
			known = text
		}
		previous = text
	}
	takenOut = append(takenOut, without(known, previous)...)
	return without(takenOut, previous), without(previous, known)
}

func saidLines(text string) []string {
	return slices.DeleteFunc(strings.Split(text, "\n"), func(line string) bool { return strings.TrimSpace(line) == "" })
}

func without(lines, others []string) []string {
	var left []string
	for _, line := range lines {
		if !slices.Contains(others, line) && !slices.Contains(left, line) {
			left = append(left, line)
		}
	}
	return left
}
