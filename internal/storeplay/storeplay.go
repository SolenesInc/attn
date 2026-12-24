// Package storeplay plays calls on Go's store and tells what it answered, for the store under rust/attn-store to be
// compared with. internal/rustvalues prints scenes that the crate's tests replay, and internal/enginecompare sends both
// stores the same made-up calls. Only tests import it.
package storeplay

import (
	"bytes"
	"compress/gzip"
	"context"
	"database/sql"
	"encoding"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
	"unicode"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

// Call is a method of the store by its name, with what it is given. "Home.", "Mirror." and "Machine." before the name
// ask that part of the store, and the name of one of `functions` calls that. "ForProfile." before the name takes its own arguments first. "Rows" answers with those of a table, in any
// database of the folder, and "Reopen" and "Lift" do what they say. A context is not given. In place of a hook stands what
// it answers, or anything when it answers nothing: what such a hook hears is told. "{folder}" in what is given and answered
// is the world's folder. A struct with unexported fields, which JSON cannot carry, is given as a
// number: 0 for the last one that a call answered, 1 for the one before it. Its name before a method asks the first of
// the arguments. "Given." before a name also answers what its pointers hold after the call.
type Call struct {
	Op   string `json:"op"`
	Args []any  `json:"args"`
}

type Played struct {
	Call
	Answer any `json:"answer"`
	Heard  any `json:"heard,omitempty"`
}

func Do(op string, args ...any) Call { return Call{op, append([]any{}, args...)} }

// Seed is a statement that writes one of the files, "home", "machine" or "mirror", before the store opens. It writes no
// settings: the triggers on those ask a function that only the store's own connections have.
type Seed struct {
	File string `json:"file"`
	SQL  string `json:"sql"`
}

// Rows are the rows of each table, "home.sessions" for one.
type Rows map[string][]any

// functions are those of the package that need no store.
var functions = map[string]any{
	"DefaultSessionLabel":       store.DefaultSessionLabel,
	"SessionLabelIsPlaceholder": store.SessionLabelIsPlaceholder,
	"BuildMovedHome":            store.BuildMovedHome,
	"BuildMovedOutpost":         store.BuildMovedOutpost,
	"ExpandFromHome":            store.ExpandFromHome,
	"FollowNotebook":            store.FollowNotebook,
}

const folder = "{folder}"

// zone is the machine's while a world is open, so that what the store writes in the machine's zone is the same
// everywhere. The Rust side is started with TZ set to ZoneOfRust.
var zone = time.FixedZone("", 5*3600+30*60)

const ZoneOfRust = "XST-5:30"

type World struct {
	zone   *time.Location
	Dir    string
	store  *store.Store
	heard  []any
	lifts  []func()
	opaque map[reflect.Type][]reflect.Value
	before Rows
}

const nobody = "00000000-0000-0000-0000-000000000000"

var files = []string{"home", "machine", "mirror"}

func path(dir, file string) string { return filepath.Join(dir, file+".db") }

// NewFolder makes a folder's databases from the schema image, whose ids are zeros and so the same in every run.
func NewFolder(dir, image string, seeds []Seed) error {
	packed, err := os.Open(image)
	if err != nil {
		return err
	}
	defer packed.Close()
	reader, err := gzip.NewReader(packed)
	if err != nil {
		return err
	}
	home, err := io.ReadAll(reader)
	if err != nil {
		return err
	}
	if err := os.WriteFile(path(dir, "home"), home, 0o600); err != nil {
		return err
	}
	s, err := store.NewWithDB(path(dir, "home"))
	if err != nil {
		return err
	}
	if err := s.Close(); err != nil {
		return err
	}
	for _, seed := range seeds {
		if err := execute(path(dir, seed.File), seed.SQL); err != nil {
			return fmt.Errorf("%s: %w", seed.SQL, err)
		}
	}
	return nil
}

func execute(path, statement string) error {
	db, err := sql.Open("sqlite3", path)
	if err != nil {
		return err
	}
	defer db.Close()
	_, err = db.Exec(statement)
	return err
}

func Open(dir string) (*World, error) {
	before, err := ReadRows(dir)
	if err != nil {
		return nil, err
	}
	s, err := store.NewWithDB(path(dir, "home"))
	w := &World{Dir: dir, store: s, before: before, zone: time.Local}
	time.Local = zone
	return w, err
}

func (w *World) Close() error {
	time.Local = w.zone
	return w.store.Close()
}

func (w *World) Reopen() error {
	if err := w.store.Close(); err != nil {
		return err
	}
	s, err := store.NewWithDB(path(w.Dir, "home"))
	w.store, w.opaque = s, nil
	return err
}

func (w *World) Play(call Call) Played {
	w.heard = nil
	answer := w.answer(Call{call.Op, replaced(call.Args, folder, w.Dir)})
	played := Played{Call: call, Answer: Same(replaced(answer, w.Dir, folder))}
	if len(w.heard) > 0 {
		played.Heard = Same(w.heard)
	}
	return played
}

// replaced is the value with another text in the place of one in all its texts.
func replaced[T any](value T, old, next string) T {
	raw := text(value)
	if !strings.Contains(raw, old) {
		return value
	}
	decoder := json.NewDecoder(strings.NewReader(strings.ReplaceAll(raw, old, next)))
	decoder.UseNumber()
	var out T
	if err := decoder.Decode(&out); err != nil {
		panic(err)
	}
	return out
}

func (w *World) answer(call Call) any {
	switch call.Op {
	case "Lift":
		for _, lift := range w.lifts {
			lift()
		}
		w.lifts = nil
		return nil
	case "Rows":
		return w.rows(call.Args[0].(string))
	case "Reopen":
		if err := w.Reopen(); err != nil {
			return failed(err)
		}
		return nil
	}
	op, tellGiven := strings.CutPrefix(call.Op, "Given.")
	on, name, given := reflect.ValueOf(w.store), op, call.Args
	if part, method, ok := strings.Cut(op, "."); ok && on.MethodByName(part).IsValid() {
		of := on.MethodByName(part)
		var with []reflect.Value
		for n := range of.Type().NumIn() {
			with = append(with, value(of.Type().In(n), given[0]))
			given = given[1:]
		}
		on, name = of.Call(with)[0], method
	} else if ok {
		var err error
		if on, err = w.answered(part, given[0]); err != nil {
			return failed(err)
		}
		name, given = method, given[1:]
	}
	method := on.MethodByName(name)
	if function, ok := functions[name]; ok {
		method = reflect.ValueOf(function)
	}
	if !method.IsValid() {
		panic("the store has no method " + call.Op)
	}
	var missing error
	take := func(kind reflect.Type) reflect.Value {
		if len(given) == 0 {
			panic(call.Op + " is given too little")
		}
		var next any
		next, given = given[0], given[1:]
		if kind.Kind() == reflect.Func {
			return w.hook(kind, next)
		}
		if isOpaque(kind) {
			kept, err := w.answered(kind.Name(), next)
			if err != nil {
				missing = err
				return reflect.Zero(kind)
			}
			return kept
		}
		return value(kind, next)
	}
	var in []reflect.Value
	kind := method.Type()
	for n := range kind.NumIn() {
		at := kind.In(n)
		switch {
		case at == reflect.TypeFor[context.Context]():
			in = append(in, reflect.ValueOf(context.Background()))
		case kind.IsVariadic() && n == kind.NumIn()-1:
			for len(given) > 0 {
				in = append(in, take(at.Elem()))
			}
		default:
			in = append(in, take(at))
		}
	}
	for _, value := range in {
		if commits, ok := value.Interface().([]store.DocumentCommit); ok {
			w.declared(commits)
		}
	}
	if len(given) > 0 {
		panic(call.Op + " is given too much")
	}
	if missing != nil {
		return failed(missing)
	}
	answers, opaque := []any{}, []reflect.Value{}
	for _, out := range method.Call(in) {
		if err, ok := out.Interface().(error); ok && err != nil {
			return failed(err)
		}
		if out.Type() == reflect.TypeFor[error]() {
			continue
		}
		if lift, ok := out.Interface().(func()); ok {
			w.lifts = append(w.lifts, lift)
			continue
		}
		if isOpaque(out.Type()) {
			opaque = append(opaque, out)
		}
		if cursor, ok := out.Interface().(store.ArrangementCursor); ok {
			answers = append(answers, w.order(cursor))
			continue
		}
		answers = append(answers, Told(out))
	}
	for _, arg := range in {
		if tellGiven && arg.Kind() == reflect.Pointer {
			answers = append(answers, Told(arg))
		}
	}
	for _, out := range opaque {
		if w.opaque == nil {
			w.opaque = map[reflect.Type][]reflect.Value{}
		}
		w.opaque[out.Type()] = append(w.opaque[out.Type()], out)
	}
	switch len(answers) {
	case 0:
		return nil
	case 1:
		return answers[0]
	}
	return answers
}

// order tells whether changes were counted since the last cursor. How many a call counts is not compared: a reset of Home is
// one change in Rust and four in Go.
func (w *World) order(cursor store.ArrangementCursor) any {
	last := store.ArrangementCursor{}
	if answers := w.opaque[reflect.TypeOf(cursor)]; len(answers) > 0 {
		last = answers[len(answers)-1].Interface().(store.ArrangementCursor)
	}
	return map[string]any{"later": cursor.Seq > last.Seq}
}

// declared gives each write the table of its collection, which the caller of the store reads before it writes.
func (w *World) declared(commits []store.DocumentCommit) {
	for n, commit := range commits {
		schema := commit.Write.Schema
		if schema.Table != "" || len(schema.Fields) > 0 {
			continue
		}
		found, ok, err := w.store.DocumentCollection(schema.Namespace, schema.Collection)
		if err != nil || !ok {
			panic(fmt.Sprintf("no collection %s/%s: %v", schema.Namespace, schema.Collection, err))
		}
		commits[n].Write.Schema = *found
	}
}

// rows are those of one table as another process reads them now.
func (w *World) rows(table string) any {
	file, _, _ := strings.Cut(table, ".")
	rows := Rows{}
	if err := readFile(w.Dir, file, rows); err != nil {
		return failed(err)
	}
	return rows[table]
}

func failed(err error) any { return map[string]any{"error": err.Error()} }

func isOpaque(kind reflect.Type) bool {
	if kind.Kind() != reflect.Struct || kind == reflect.TypeFor[who.MemberKey]() || reflect.PointerTo(kind).Implements(reflect.TypeFor[encoding.TextUnmarshaler]()) {
		return false
	}
	return slices.ContainsFunc(reflect.VisibleFields(kind), func(field reflect.StructField) bool { return !field.IsExported() })
}

// answered is what a call answered of the type with this name, that many answers back.
func (w *World) answered(name string, back any) (reflect.Value, error) {
	for kind, answers := range w.opaque {
		at := len(answers) - 1 - int(value(reflect.TypeFor[int](), back).Int())
		if kind.Name() == name && at >= 0 {
			return answers[at], nil
		}
	}
	return reflect.Value{}, fmt.Errorf("no such %s was answered", name)
}

func (w *World) hook(kind reflect.Type, answer any) reflect.Value {
	return reflect.MakeFunc(kind, func(told []reflect.Value) []reflect.Value {
		var out []reflect.Value
		for n := range kind.NumOut() {
			if answer == nil || kind.Out(n) == reflect.TypeFor[error]() {
				out = append(out, reflect.Zero(kind.Out(n)))
				continue
			}
			out = append(out, value(kind.Out(n), answer))
		}
		if len(out) > 0 && answer != nil {
			return out
		}
		for _, value := range told {
			w.heard = append(w.heard, Told(value))
		}
		return out
	})
}

// value is what a method is given. A struct is given by the names under which Told tells its fields, or by its Go names,
// a time by its text, and bytes and JSON by theirs.
func value(kind reflect.Type, given any) reflect.Value {
	if text, ok := given.(string); ok && kind == reflect.TypeFor[error]() {
		return reflect.ValueOf(errors.New(text))
	}
	raw, err := json.Marshal(given)
	if err != nil {
		panic(err)
	}
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	var plain any
	if err := decoder.Decode(&plain); err != nil {
		panic(err)
	}
	out := reflect.New(kind).Elem()
	fill(out, plain)
	if record, ok := out.Addr().Interface().(*analytics.Record); ok {
		record.At = record.At.UTC()
	}
	switch read := out.Addr().Interface().(type) {
	case *garden.WaitEnd:
		read.At = read.At.UTC()
	case *store.WaitEnding:
		read.End.At = read.End.At.UTC()
	case *store.SeedChangeEffects:
		if read.End != nil {
			read.End.End.At = read.End.End.At.UTC()
		}
	case *store.PullRequestWatchReconcile:
		read.At = read.At.UTC()
		read.Cursor.HeadObservedAt = read.Cursor.HeadObservedAt.UTC()
	}
	return out
}

func fill(out reflect.Value, given any) {
	if given == nil {
		if raw, ok := out.Addr().Interface().(*json.RawMessage); ok {
			*raw = json.RawMessage("null")
		}
		return
	}
	text, isText := given.(string)
	fields, isStruct := given.(map[string]any)
	list, isList := given.([]any)
	isBytes := out.Kind() == reflect.Slice && out.Type().Elem().Kind() == reflect.Uint8
	switch {
	case isText && out.Type() == reflect.TypeFor[time.Time]():
		if text == "" {
			return
		}
		at, err := time.Parse(time.RFC3339Nano, text)
		if err != nil {
			panic(err)
		}
		out.Set(reflect.ValueOf(at.Local()))
	case isText && isBytes:
		out.SetBytes([]byte(text))
	case isText && out.Type() == reflect.TypeFor[who.MemberKey]():
		key, err := who.ParseMemberKey(text)
		if err != nil {
			panic(err)
		}
		out.Set(reflect.ValueOf(key))
	case out.Kind() == reflect.Pointer:
		out.Set(reflect.New(out.Type().Elem()))
		fill(out.Elem(), given)
	case isStruct && out.Kind() == reflect.Struct && !readsItself(out):
		for name, given := range fields {
			field := fieldNamed(out, name)
			if !field.IsValid() {
				panic(fmt.Sprintf("%s has no field %q", out.Type(), name))
			}
			fill(field, given)
		}
	case isList && out.Kind() == reflect.Slice && !isBytes && !readsItself(out):
		out.Set(reflect.MakeSlice(out.Type(), len(list), len(list)))
		for n, given := range list {
			fill(out.Index(n), given)
		}
	default:
		raw, err := json.Marshal(given)
		if err == nil {
			err = json.Unmarshal(raw, out.Addr().Interface())
		}
		if err != nil {
			panic(err)
		}
	}
}

func readsItself(v reflect.Value) bool {
	switch v.Addr().Interface().(type) {
	case json.Unmarshaler, encoding.TextUnmarshaler:
		return true
	}
	return false
}

func fieldNamed(in reflect.Value, name string) reflect.Value {
	for n := range in.NumField() {
		field := in.Type().Field(n)
		if !field.IsExported() {
			continue
		}
		tagged, _, _ := strings.Cut(field.Tag.Get("json"), ",")
		if field.Anonymous && tagged == "" && field.Type.Kind() == reflect.Struct {
			if found := fieldNamed(in.Field(n), name); found.IsValid() {
				return found
			}
			continue
		}
		if name == tagged || name == snake(field.Name) || strings.EqualFold(name, field.Name) {
			return in.Field(n)
		}
	}
	return reflect.Value{}
}

// Told is a value as a comparison reads it: a struct by its JSON names, or by its Go names in snake case where it has
// none, a time in the store's own format or null for the zero one, and an empty list for a missing one.
func Told(v reflect.Value) any {
	switch at := v.Interface().(type) {
	case time.Time:
		if at.IsZero() {
			return nil
		}
		return at.UTC().Format("2006-01-02T15:04:05.000000000Z")
	case []byte:
		return string(at)
	case json.RawMessage:
		return string(at)
	}
	switch v.Kind() {
	case reflect.Pointer, reflect.Interface:
		if v.IsNil() {
			return nil
		}
		return Told(v.Elem())
	case reflect.Slice, reflect.Array:
		out := []any{}
		for n := range v.Len() {
			out = append(out, Told(v.Index(n)))
		}
		return out
	case reflect.Map:
		out := map[string]any{}
		for _, key := range v.MapKeys() {
			name := fmt.Sprint(key.Interface())
			if named, ok := key.Interface().(encoding.TextMarshaler); ok {
				text, err := named.MarshalText()
				if err != nil {
					panic(err)
				}
				name = string(text)
			}
			out[name] = Told(v.MapIndex(key))
		}
		return out
	case reflect.Struct:
		if named, ok := v.Interface().(encoding.TextMarshaler); ok {
			text, err := named.MarshalText()
			if err != nil {
				return nil
			}
			return string(text)
		}
		out := map[string]any{}
		for n := range v.NumField() {
			field := v.Type().Field(n)
			if !field.IsExported() {
				continue
			}
			name, options, _ := strings.Cut(field.Tag.Get("json"), ",")
			if name == "-" || strings.Contains(options, "omitempty") && empty(v.Field(n)) || strings.Contains(options, "omitzero") && v.Field(n).IsZero() {
				continue
			}
			if field.Anonymous && name == "" {
				if inner, ok := Told(v.Field(n)).(map[string]any); ok {
					for name, value := range inner {
						out[name] = value
					}
					continue
				}
			}
			if name == "" {
				name = snake(field.Name)
			}
			out[name] = Told(v.Field(n))
		}
		return out
	}
	return v.Interface()
}

// empty is what encoding/json leaves out for omitempty.
func empty(v reflect.Value) bool {
	switch v.Kind() {
	case reflect.Map, reflect.Slice, reflect.Array:
		return v.Len() == 0
	case reflect.Struct:
		return false
	}
	return v.IsZero()
}

func snake(name string) string {
	var out []rune
	letters := []rune(strings.ReplaceAll(name, "IDs", "Ids"))
	for n, letter := range letters {
		starts := n > 0 && unicode.IsUpper(letter) && (unicode.IsLower(letters[n-1]) || n+1 < len(letters) && unicode.IsLower(letters[n+1]))
		if starts {
			out = append(out, '_')
		}
		out = append(out, unicode.ToLower(letter))
	}
	return string(out)
}

var (
	thisYear = regexp.MustCompile(`20(2[6-9]|[3-9]\d)-\d\d-\d\d[T ]\d\d:\d\d:\d\d(\.\d+)?Z?`)
	aStamp   = regexp.MustCompile(`20(2[6-9]|[3-9]\d)\d{4}-\d{6}(-\d+)?`)
	anID     = regexp.MustCompile(`[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}`)
	aRuleID  = regexp.MustCompile(`rule-[0-9a-hjkmnp-tv-z]{6}`)
	aScore   = regexp.MustCompile(`"score":[0-9][0-9.eE+-]*`)
)

func rounded(field string) string {
	name, number, _ := strings.Cut(field, ":")
	score, err := strconv.ParseFloat(number, 64)
	if err != nil {
		panic(err)
	}
	return name + ":" + strconv.FormatFloat(math.Round(score*100)/100, 'f', -1, 64)
}

// Same writes "nowT.Z" for each moment from 2026 on, with the marks that its format has, "now" for one in a file's name
// with its number, and "id" for each random id, and rounds a score: they differ between two runs. A scene gives only moments
// from before that year.
func Same(value any) any {
	raw, err := json.Marshal(value)
	if err != nil {
		panic(err)
	}
	text := thisYear.ReplaceAllStringFunc(string(raw), func(moment string) string {
		shape := "now" + moment[10:11]
		if strings.Contains(moment, ".") {
			shape += "."
		}
		return shape + strings.Repeat("Z", strings.Count(moment, "Z"))
	})
	text = aStamp.ReplaceAllString(text, "now")
	text = anID.ReplaceAllStringFunc(text, func(id string) string {
		if id == nobody {
			return id
		}
		return "id"
	})
	text = aRuleID.ReplaceAllString(text, "rule-id")
	text = aScore.ReplaceAllStringFunc(text, rounded)
	decoder := json.NewDecoder(strings.NewReader(text))
	decoder.UseNumber()
	var out any
	if err := decoder.Decode(&out); err != nil {
		panic(err)
	}
	return out
}

// Changed are the rows of the tables that hold something else than when the folder was opened. The order is that of the
// rows' text.
func (w *World) Changed() (Rows, error) {
	after, err := ReadRows(w.Dir)
	if err != nil {
		return nil, err
	}
	for table, rows := range after {
		if text(rows) == text(w.before[table]) {
			delete(after, table)
		}
	}
	return after, nil
}

func text(value any) string {
	raw, err := json.Marshal(value)
	if err != nil {
		panic(err)
	}
	return string(raw)
}

func ReadRows(dir string) (Rows, error) {
	out := Rows{}
	for _, file := range files {
		if _, err := os.Stat(path(dir, file)); errors.Is(err, os.ErrNotExist) {
			continue
		}
		if err := readFile(dir, file, out); err != nil {
			return nil, err
		}
	}
	return out, nil
}

func readFile(dir, file string, out Rows) error {
	db, err := sql.Open("sqlite3", "file:"+path(dir, file)+"?mode=ro")
	if err != nil {
		return err
	}
	defer db.Close()
	tables, err := column(db, "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
	if err != nil {
		return err
	}
	for _, table := range tables {
		found, err := db.Query(fmt.Sprintf("SELECT * FROM %q", table))
		if err != nil {
			return err
		}
		columns, err := found.Columns()
		if err != nil {
			return err
		}
		rows := []any{}
		for found.Next() {
			values, into := make([]any, len(columns)), make([]any, len(columns))
			for n := range values {
				into[n] = &values[n]
			}
			if err := found.Scan(into...); err != nil {
				return err
			}
			row := map[string]any{}
			for n, value := range values {
				if raw, ok := value.([]byte); ok {
					value = "x" + hex.EncodeToString(raw)
				}
				row[columns[n]] = value
			}
			rows = append(rows, Same(row))
		}
		if err := errors.Join(found.Err(), found.Close()); err != nil {
			return err
		}
		slices.SortFunc(rows, func(a, b any) int { return strings.Compare(text(a), text(b)) })
		out[file+"."+table] = rows
	}
	return nil
}

func column(db *sql.DB, query string) ([]string, error) {
	rows, err := db.Query(query)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []string{}
	for rows.Next() {
		var value string
		if err := rows.Scan(&value); err != nil {
			return nil, err
		}
		out = append(out, value)
	}
	return out, rows.Err()
}

// Statements make an empty file of the same schema, with the rows of the tables named.
func Statements(dir, file string, tables ...string) ([]string, error) {
	db, err := sql.Open("sqlite3", "file:"+path(dir, file)+"?mode=ro")
	if err != nil {
		return nil, err
	}
	defer db.Close()
	out, err := column(db, "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid")
	if err != nil {
		return nil, err
	}
	for _, table := range tables {
		columns, err := column(db, fmt.Sprintf("SELECT 'quote(' || name || ')' FROM pragma_table_info('%s')", table))
		if err != nil {
			return nil, err
		}
		rows, err := column(db, fmt.Sprintf("SELECT 'INSERT INTO %s VALUES (' || %s || ')' FROM %s", table, strings.Join(columns, " || ', ' || "), table))
		if err != nil {
			return nil, err
		}
		out = append(out, rows...)
	}
	return out, nil
}
