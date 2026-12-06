package store

import (
	"testing"

	"github.com/victorarias/attn/internal/docstore"
)

func requestsDeclaration() docstore.CollectionSchema {
	return docstore.CollectionSchema{
		Namespace:  "test/approval-gate",
		Collection: "requests",
		Fields: []docstore.FieldSpec{
			{Name: "status", Type: docstore.FieldString},
			{Name: "attempts", Type: docstore.FieldNumber},
			{Name: "urgent", Type: docstore.FieldBool},
		},
	}
}

func declOf(t *testing.T, s *Store, namespace, collection string) docstore.CollectionSchema {
	t.Helper()
	schema, ok, err := s.DocumentCollection(namespace, collection)
	if err != nil || !ok {
		t.Fatalf("declaration for %s/%s: ok=%v err=%v", namespace, collection, ok, err)
	}
	return *schema
}
