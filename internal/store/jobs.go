package store

import (
	"database/sql"

	"github.com/victorarias/attn/internal/docstore"
)

const sortableTimeFormat = docstore.TimeFormat

type rowScanner interface {
	Scan(dest ...any) error
}

type execer interface {
	Exec(query string, args ...any) (sql.Result, error)
}
