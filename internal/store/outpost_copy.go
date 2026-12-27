package store

import (
	"context"
	"database/sql"
)

func (s *Store) AdoptCopySource(from, to string) (bool, error) {
	return s.mirror.AdoptCopySource(from, to)
}

func transactWritingCopies(ctx context.Context, db *sql.DB, apply func(*sql.Tx) error) error {
	conn, err := db.Conn(ctx)
	if err != nil {
		return err
	}
	defer conn.Close()
	if err := conn.Raw(func(raw any) error { raw.(*sqliteConnection).writesCopies = true; return nil }); err != nil {
		return err
	}
	defer conn.Raw(func(raw any) error { raw.(*sqliteConnection).writesCopies = false; return nil })
	tx, err := conn.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := apply(tx); err != nil {
		return err
	}
	return tx.Commit()
}
