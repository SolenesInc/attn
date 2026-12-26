// Package switchpractice compares what two daemons keep of one home, for the practice of the switch between them.
package switchpractice

import (
	"crypto/sha256"
	"database/sql"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"path/filepath"
	"slices"
	"strings"

	_ "github.com/mattn/go-sqlite3"
)

// Table holds the values of each row by its primary key, or by all its values where the table has none.
type Table[V comparable] struct {
	Columns []string
	Rows    map[string][]V
}

type Tables[V comparable] map[string]Table[V]

// Read shows each value by `show`, which is Printed, or Hashed where no content may be held or printed.
func Read[V comparable](dataDir string, show func(any) (V, error)) (Tables[V], error) {
	paths, err := filepath.Glob(filepath.Join(dataDir, "*.db"))
	if err != nil {
		return nil, err
	}
	out := Tables[V]{}
	for _, path := range paths {
		if err := out.add(path, show); err != nil {
			return nil, fmt.Errorf("read %s: %w", filepath.Base(path), err)
		}
	}
	return out, nil
}

func (t Tables[V]) add(path string, show func(any) (V, error)) error {
	db, err := sql.Open("sqlite3", "file:"+path+"?mode=ro")
	if err != nil {
		return err
	}
	defer db.Close()
	found, err := columnOf(db, "PRAGMA integrity_check")
	if err != nil {
		return err
	}
	if !slices.Equal(found, []string{"ok"}) {
		return fmt.Errorf("the integrity check found %d faults, the first: %s", len(found), found[0])
	}
	names, err := columnOf(db, "SELECT name FROM sqlite_master WHERE type = 'table'")
	if err != nil {
		return err
	}
	for _, name := range names {
		if t[filepath.Base(path)+" "+name], err = rowsOf(db, name, show); err != nil {
			return fmt.Errorf("table %s: %w", name, err)
		}
	}
	return nil
}

func columnOf(db *sql.DB, query string, args ...any) ([]string, error) {
	rows, err := db.Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var value string
		if err := rows.Scan(&value); err != nil {
			return nil, err
		}
		out = append(out, value)
	}
	return out, rows.Err()
}

func rowsOf[V comparable](db *sql.DB, table string, show func(any) (V, error)) (Table[V], error) {
	out := Table[V]{Rows: map[string][]V{}}
	keys, err := columnOf(db, "SELECT name FROM pragma_table_info(?) WHERE pk > 0 ORDER BY pk", table)
	if err != nil {
		return out, err
	}
	rows, err := db.Query(fmt.Sprintf("SELECT * FROM %q", table))
	if err != nil {
		return out, err
	}
	defer rows.Close()
	if out.Columns, err = rows.Columns(); err != nil {
		return out, err
	}
	if len(keys) == 0 {
		keys = out.Columns
	}
	values, into := make([]any, len(out.Columns)), make([]any, len(out.Columns))
	for i := range values {
		into[i] = &values[i]
	}
	for rows.Next() {
		if err := rows.Scan(into...); err != nil {
			return out, err
		}
		row := make([]V, len(out.Columns))
		for i, name := range out.Columns {
			if row[i], err = show(values[i]); err != nil {
				return out, fmt.Errorf("column %s: %w", name, err)
			}
		}
		named := ""
		for _, column := range keys {
			named += fmt.Sprint(row[slices.Index(out.Columns, column)], " ")
		}
		key := named
		for n := 2; out.Rows[key] != nil; n++ {
			key = fmt.Sprintf("%s(%d)", named, n)
		}
		out.Rows[key] = row
	}
	return out, rows.Err()
}

func Printed(value any) (string, error) {
	raw, err := json.Marshal(value)
	return fmt.Sprintf("%T:%s", value, raw), err
}

func Hashed(value any) (uint64, error) {
	text, err := Printed(value)
	sum := sha256.Sum256([]byte(text))
	return binary.LittleEndian.Uint64(sum[:]), err
}

// Changes names what differs between two states of the databases: a table that gained or lost rows, and each column
// whose value changed in a row that stayed, each with the rows that show it. The changes of a restart between two builds
// of one daemon belong to every restart.
func (t Tables[V]) Changes(after Tables[V]) map[string][]string {
	found := map[string][]string{}
	add := func(what, example string) { found[what] = append(found[what], example) }
	for name, now := range after {
		before := t[name]
		for key, row := range now.Rows {
			old, stayed := before.Rows[key]
			if !stayed {
				add(name+" +", now.show(row))
				continue
			}
			for i, column := range now.Columns {
				at := slices.Index(before.Columns, column)
				if at < 0 {
					add(name+"."+column, "a new column")
				} else if old[at] != row[i] {
					add(name+"."+column, fmt.Sprintf("%v -> %v in %s", old[at], row[i], before.show(old)))
				}
			}
		}
	}
	for name, before := range t {
		for key, old := range before.Rows {
			if _, stays := after[name].Rows[key]; !stays {
				add(name+" -", before.show(old))
			}
		}
	}
	return found
}

func (t Table[V]) show(row []V) string {
	var out strings.Builder
	for i, column := range t.Columns {
		fmt.Fprintf(&out, "%s:%v ", column, row[i])
	}
	return out.String()
}
