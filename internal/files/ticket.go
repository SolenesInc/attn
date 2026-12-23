package files

import (
	"context"
	"crypto/rand"
	"sync"
)

type Tickets struct {
	mu     sync.Mutex
	issued map[string]Issued
	scopes map[context.Context]map[Address]string
}

type Issued struct {
	File  File
	Scope context.Context
}

func (t *Tickets) Issue(scope context.Context, at Address, file File) string {
	t.mu.Lock()
	defer t.mu.Unlock()
	held := t.scopes[scope]
	if held == nil {
		if t.scopes == nil {
			t.issued, t.scopes = map[string]Issued{}, map[context.Context]map[Address]string{}
		}
		held = map[Address]string{}
		t.scopes[scope] = held
		context.AfterFunc(scope, func() { t.end(scope) })
	}
	if earlier, again := held[at]; again {
		if t.issued[earlier].File.Info() == file.Info() {
			return earlier
		}
		delete(t.issued, earlier)
	}
	ticket := rand.Text()
	held[at] = ticket
	t.issued[ticket] = Issued{File: file, Scope: scope}
	return ticket
}

func (t *Tickets) Get(ticket string) (Issued, bool) {
	t.mu.Lock()
	defer t.mu.Unlock()
	issued, ok := t.issued[ticket]
	return issued, ok && issued.Scope.Err() == nil
}

func (t *Tickets) end(scope context.Context) {
	t.mu.Lock()
	defer t.mu.Unlock()
	for _, ticket := range t.scopes[scope] {
		delete(t.issued, ticket)
	}
	delete(t.scopes, scope)
}
