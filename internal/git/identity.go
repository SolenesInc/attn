package git

import (
	"errors"
	"fmt"
	"regexp"
	"strings"
	"sync"
)

type Identity struct{ Host, Owner, Name string }

func (id Identity) String() string {
	if id == (Identity{}) {
		return ""
	}
	return id.Host + "/" + id.Owner + "/" + id.Name
}

type OwnerName struct{ Owner, Name string }

type RepoArg struct {
	Identity Identity
	Short    *OwnerName
}

var (
	identityHost      = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$`) })
	identityComponent = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[a-z0-9_.-]+$`) })
)

func validComponent(value string) bool {
	return value != "." && value != ".." && identityComponent().MatchString(value)
}

func ParseRemote(remote string) (Identity, bool) {
	remote = strings.TrimSuffix(strings.TrimRight(strings.TrimSpace(remote), "/"), ".git")
	var authority, path string
	if scheme, rest, ok := strings.Cut(remote, "://"); ok {
		if strings.EqualFold(scheme, "file") {
			return Identity{}, false
		}
		authority, path, _ = strings.Cut(rest, "/")
		if at := strings.LastIndex(authority, "@"); at >= 0 {
			authority = authority[at+1:]
		}
		if host, _, hasPort := strings.Cut(authority, ":"); hasPort {
			authority = host
		}
	} else if before, after, ok := strings.Cut(remote, ":"); ok && !strings.Contains(before, "/") {
		authority, path = before, after
		if at := strings.LastIndex(authority, "@"); at >= 0 {
			authority = authority[at+1:]
		}
	} else {
		return Identity{}, false
	}
	owner, name, ok := strings.Cut(strings.Trim(path, "/"), "/")
	if !ok {
		return Identity{}, false
	}
	id := Identity{Host: strings.ToLower(authority), Owner: strings.ToLower(owner), Name: strings.ToLower(name)}
	if !identityHost().MatchString(id.Host) || !validComponent(id.Owner) || !validComponent(id.Name) {
		return Identity{}, false
	}
	return id, true
}

type BareNameError struct{ Name string }

func (e *BareNameError) Error() string {
	return fmt.Sprintf("%q is only a name; pass owner/%s or host/owner/%s", e.Name, e.Name, e.Name)
}

var errNotIdentity = errors.New("repository identity must be host/owner/repository")

func ParseIdentity(text string) (Identity, error) {
	parts := strings.Split(strings.ToLower(strings.TrimSpace(text)), "/")
	if len(parts) != 3 || !identityHost().MatchString(parts[0]) || !validComponent(parts[1]) || !validComponent(parts[2]) {
		return Identity{}, errNotIdentity
	}
	return Identity{Host: parts[0], Owner: parts[1], Name: parts[2]}, nil
}

func ParseRepoArg(text string) (RepoArg, error) {
	text = strings.TrimSpace(text)
	if strings.Contains(text, "://") || strings.Contains(text, ":") || strings.Contains(text, "@") {
		if id, ok := ParseRemote(text); ok {
			return RepoArg{}, fmt.Errorf("%q is a clone URL; pass the repository as %s", text, id)
		}
		return RepoArg{}, fmt.Errorf("%q is not a repository; pass host/owner/name or owner/name", text)
	}
	switch parts := strings.Split(strings.ToLower(text), "/"); len(parts) {
	case 3:
		id, err := ParseIdentity(text)
		if err != nil {
			return RepoArg{}, fmt.Errorf("%q is not a repository; pass host/owner/name or owner/name", text)
		}
		return RepoArg{Identity: id}, nil
	case 2:
		if !validComponent(parts[0]) || !validComponent(parts[1]) {
			return RepoArg{}, fmt.Errorf("%q is not a repository; pass host/owner/name or owner/name", text)
		}
		return RepoArg{Short: &OwnerName{Owner: parts[0], Name: parts[1]}}, nil
	case 1:
		if validComponent(parts[0]) {
			return RepoArg{}, &BareNameError{Name: parts[0]}
		}
	}
	return RepoArg{}, fmt.Errorf("%q is not a repository; pass host/owner/name or owner/name", text)
}
