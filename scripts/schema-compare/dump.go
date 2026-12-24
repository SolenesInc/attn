package main

import (
	"database/sql"
	"encoding/hex"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strconv"
	"strings"
	"time"
)

var (
	idPattern      = regexp.MustCompile(`[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|\b[ns]-[0-9a-hjkmnp-tv-z]{6}\b`)
	stampPattern   = regexp.MustCompile(`\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)?`)
	namePattern    = regexp.MustCompile(`\b\d{8}-\d{6}\b`)
	attemptPattern = regexp.MustCompile(`(attn-premigration-\d+)\.\d+-(\d{8}-\d{6})`)
)

type normalizer struct {
	since   time.Time
	known   map[string]bool
	keepIDs bool
}

var secondsPattern = regexp.MustCompile(`int64:1[6-9]\d{8}\b`)

func (n normalizer) seconds(text string) string {
	return secondsPattern.ReplaceAllStringFunc(text, func(found string) string {
		seconds, err := strconv.ParseInt(strings.TrimPrefix(found, "int64:"), 10, 64)
		if err == nil && seconds > n.since.Add(-time.Minute).Unix() && seconds < time.Now().Add(time.Minute).Unix() {
			return "int64:<now>"
		}
		return found
	})
}

func (n normalizer) stamps(text string) string {
	return stampPattern.ReplaceAllStringFunc(text, func(found string) string {
		for _, layout := range []string{time.RFC3339Nano, "2006-01-02 15:04:05.999999999", "2006-01-02T15:04:05.999999999"} {
			at, err := time.Parse(layout, found)
			if err == nil && at.After(n.since.Add(-time.Minute)) && at.Before(time.Now().Add(time.Minute)) {
				return "<now:" + shape(found) + ">"
			}
		}
		return found
	})
}

// fileName masks the time that a run puts in a backup's name, and no time that a fixture chose.
func (n normalizer) fileName(name string) string {
	// A second backup within a second is numbered, so which of two runs numbers one depends on when they ran.
	name = attemptPattern.ReplaceAllString(name, "${1}-${2}")
	return namePattern.ReplaceAllStringFunc(name, func(found string) string {
		at, err := time.Parse("20060102-150405", found)
		if err == nil && at.After(n.since.Add(-time.Minute)) && at.Before(time.Now().Add(time.Minute)) {
			return "<stamp>"
		}
		return found
	})
}

func isDatabase(path string) bool {
	file, err := os.Open(path)
	if err != nil {
		return false
	}
	defer file.Close()
	header := make([]byte, 15)
	_, err = io.ReadFull(file, header)
	return err == nil && string(header) == "SQLite format 3"
}

func shape(stamp string) string {
	return regexp.MustCompile(`[0-9]`).ReplaceAllString(stamp, "9")
}

func (n normalizer) masked(line string) string {
	return idPattern.ReplaceAllStringFunc(line, func(id string) string {
		if n.known[id] {
			return id
		}
		return "<id>"
	})
}

// dump writes every file of a folder as lines that two folders made alike share.
func (n normalizer) dump(dir string) ([]string, error) {
	var lines []string
	err := filepath.WalkDir(dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || path == dir {
			return err
		}
		relative, err := filepath.Rel(dir, path)
		if err != nil {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		name := n.fileName(relative)
		if strings.HasSuffix(name, "-wal") || strings.HasSuffix(name, "-shm") {
			return nil
		}
		lines = append(lines, fmt.Sprintf("file %s %s", name, info.Mode()))
		switch {
		case entry.IsDir():
		case isDatabase(path):
			rows, err := n.database(path)
			if err != nil {
				lines = append(lines, fmt.Sprintf("%s unreadable: %v", name, err))
				return nil
			}
			for _, row := range rows {
				lines = append(lines, name+" "+row)
			}
		default:
			content, err := os.ReadFile(path)
			if err != nil {
				return err
			}
			lines = append(lines, name+" "+n.stamps(string(content)))
		}
		return nil
	})
	if n.keepIDs {
		return lines, err
	}
	return n.numbered(namedTiles(dir, lines)), err
}

func (n normalizer) numbered(lines []string) []string {
	numbers := map[string]string{}
	for i, line := range lines {
		lines[i] = idPattern.ReplaceAllStringFunc(line, func(id string) string {
			if n.known[id] {
				return id
			}
			if numbers[id] == "" {
				numbers[id] = fmt.Sprintf("<id-%d>", len(numbers)+1)
			}
			return numbers[id]
		})
	}
	return lines
}

func (n normalizer) database(path string) ([]string, error) {
	db, err := sql.Open("sqlite3", "file:"+path+"?mode=ro")
	if err != nil {
		return nil, err
	}
	defer db.Close()
	objects, err := query(db, `SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name`)
	if err != nil {
		return nil, err
	}
	var lines []string
	for _, object := range objects {
		lines = append(lines, "schema "+strings.Join(object, " | "))
	}
	for _, pragma := range []string{"user_version", "journal_mode", "encoding", "page_size", "auto_vacuum", "application_id"} {
		value, err := query(db, "PRAGMA "+pragma)
		if err != nil {
			return nil, err
		}
		lines = append(lines, fmt.Sprintf("pragma %s %v", pragma, value))
	}
	tables, err := query(db, `SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name`)
	if err != nil {
		return nil, err
	}
	for _, table := range tables {
		name := strings.TrimPrefix(table[0], "string:")
		columns, err := query(db, fmt.Sprintf("SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('%s')", name))
		if err != nil {
			return nil, err
		}
		lines = append(lines, fmt.Sprintf("columns %s %v", name, columns))
		rows, err := query(db, fmt.Sprintf("SELECT * FROM \"%s\"", name))
		if err != nil {
			return nil, err
		}
		written := make([]string, len(rows))
		for i, row := range rows {
			written[i] = n.seconds(n.stamps(strings.Join(row, " | ")))
		}
		sort.SliceStable(written, func(i, j int) bool {
			if a, b := n.masked(written[i]), n.masked(written[j]); a != b {
				return a < b
			}
			return written[i] < written[j]
		})
		for _, row := range written {
			lines = append(lines, "row "+name+" "+row)
		}
	}
	return lines, nil
}

func query(db *sql.DB, statement string) ([][]string, error) {
	rows, err := db.Query(statement)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	columns, err := rows.Columns()
	if err != nil {
		return nil, err
	}
	var all [][]string
	for rows.Next() {
		values := make([]any, len(columns))
		targets := make([]any, len(columns))
		for i := range values {
			targets[i] = &values[i]
		}
		if err := rows.Scan(targets...); err != nil {
			return nil, err
		}
		written := make([]string, len(columns))
		for i, value := range values {
			switch v := value.(type) {
			case nil:
				written[i] = "null"
			case []byte:
				if idPattern.Match(v) {
					written[i] = "blob of " + string(v)
				} else {
					written[i] = "blob:" + hex.EncodeToString(v)
				}
			default:
				written[i] = fmt.Sprintf("%T:%v", v, v)
			}
		}
		all = append(all, written)
	}
	return all, rows.Err()
}

func difference(left, right []string) (onlyLeft, onlyRight []string) {
	count := map[string]int{}
	for _, line := range left {
		count[line]++
	}
	for _, line := range right {
		if count[line] > 0 {
			count[line]--
			continue
		}
		onlyRight = append(onlyRight, line)
	}
	for _, line := range left {
		if count[line] > 0 {
			count[line]--
			onlyLeft = append(onlyLeft, line)
		}
	}
	slices.Sort(onlyLeft)
	slices.Sort(onlyRight)
	return onlyLeft, onlyRight
}
