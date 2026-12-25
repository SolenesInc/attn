package git

import (
	"bytes"
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"flag"
	"maps"
	"net/url"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"
)

var updateCorpus = flag.Bool("update", false, "write testdata/corpus.jsonl from this package's answers")

const corpusPath = "testdata/corpus.jsonl"

type scenario struct {
	Name    string     `json:"name"`
	Steps   [][]string `json:"steps"`
	Answers []any      `json:"answers"`
}

type corpusRun struct {
	t       *testing.T
	root    string
	base    []string
	ctx     context.Context
	stop    context.CancelFunc
	client  *Client
	saved   SavedCheckout
	index   *CloneIndex
	names   map[string]string
	unnamed [][2]string
}

const corpusChild = "ATTN_CORPUS_SCENARIO"

// TestCorpus runs the scenarios that rust/attn-git runs too, against the answers in testdata/corpus.jsonl. Each runs in
// a process of its own, because a scenario changes the environment.
func TestCorpus(t *testing.T) {
	scenarios := corpusScenarios()
	if named := os.Getenv(corpusChild); named != "" {
		at := slices.IndexFunc(scenarios, func(s *scenario) bool { return s.Name == named })
		answers, err := json.Marshal(newCorpusRun(t).answers(scenarios[at].Steps))
		mustRun(t, err)
		mustRun(t, os.WriteFile(os.Getenv("ANSWERS"), answers, 0o600))
		return
	}
	var recorded []scenario
	if !*updateCorpus {
		content, err := os.ReadFile(corpusPath)
		mustRun(t, err)
		for _, line := range bytes.Split(bytes.TrimSpace(content), []byte("\n")) {
			var want scenario
			mustRun(t, json.Unmarshal(line, &want))
			recorded = append(recorded, want)
		}
		if len(recorded) != len(scenarios) {
			t.Fatalf("the corpus holds %d scenarios, not %d: run go test ./internal/git -run TestCorpus -update", len(recorded), len(scenarios))
		}
	}
	t.Run("scenario", func(t *testing.T) {
		for i, scenario := range scenarios {
			t.Run(scenario.Name, func(t *testing.T) {
				t.Parallel()
				scenario.Answers = answersOfChild(t, scenario.Name)
				if *updateCorpus {
					return
				}
				want := recorded[i]
				if want.Name != scenario.Name || !reflect.DeepEqual(want.Steps, scenario.Steps) || len(want.Answers) != len(want.Steps) {
					t.Fatal("the corpus holds other steps: run go test ./internal/git -run TestCorpus -update")
				}
				for i, step := range scenario.Steps {
					if !reflect.DeepEqual(scenario.Answers[i], want.Answers[i]) {
						t.Errorf("%q\n answers %v\n    want %v", step, scenario.Answers[i], want.Answers[i])
					}
				}
			})
		}
	})
	if *updateCorpus && !t.Failed() {
		var out bytes.Buffer
		encoder := json.NewEncoder(&out)
		encoder.SetEscapeHTML(false)
		for _, scenario := range scenarios {
			mustRun(t, encoder.Encode(scenario))
		}
		mustRun(t, os.MkdirAll(filepath.Dir(corpusPath), 0o755))
		mustRun(t, os.WriteFile(corpusPath, out.Bytes(), 0o644))
	}
}

func answersOfChild(t *testing.T, name string) []any {
	root := canonicalFixturePath(t, t.TempDir())
	mustRun(t, os.WriteFile(filepath.Join(root, ".gitconfig"), []byte(corpusGitConfig), 0o600))
	recorded := filepath.Join(t.TempDir(), "answers.json")
	child := exec.Command(os.Args[0], "-test.run=^TestCorpus$")
	child.Dir = root
	child.Env = []string{
		corpusChild + "=" + name, "ANSWERS=" + recorded,
		"PATH=" + os.Getenv("PATH"), "TMPDIR=" + t.TempDir(), "HOME=" + root, "ROOT=" + root, "LC_ALL=C", "TZ=UTC", "GORACE=atexit_sleep_ms=0",
		"GIT_CONFIG_NOSYSTEM=1", "GIT_CONFIG_GLOBAL=" + filepath.Join(root, ".gitconfig"),
		"GIT_AUTHOR_DATE=2026-01-02T03:04:05Z", "GIT_COMMITTER_DATE=2026-01-02T03:04:05Z",
	}
	if out, err := child.CombinedOutput(); err != nil {
		t.Fatalf("%v\n%s", err, out)
	}
	content, err := os.ReadFile(recorded)
	mustRun(t, err)
	var answers []any
	mustRun(t, json.Unmarshal(content, &answers))
	return answers
}

func newCorpusRun(t *testing.T) *corpusRun {
	root := os.Getenv("ROOT")
	ctx, stop := context.WithCancel(context.Background())
	t.Cleanup(stop)
	program, _ := exec.LookPath("git")
	return &corpusRun{t: t, unnamed: [][2]string{{program, "{GIT}"}}, root: root, base: os.Environ(), ctx: ctx, stop: stop, client: NewClient(), index: &CloneIndex{}, names: map[string]string{"ROOT": root}}
}

const corpusGitConfig = "[user]\n name = test\n email = test@test.com\n[init]\n defaultBranch = main\n[gc]\n auto = 0\n[maintenance]\n auto = false\n[advice]\n detachedHead = false\n[protocol \"file\"]\n allow = always\n"

//go:embed testdata/prelude.sh
var corpusPrelude string

func (r *corpusRun) shell(script string) string {
	cmd := exec.Command("/bin/sh", "-c", corpusPrelude+"\n"+script)
	cmd.Dir, cmd.Env = r.root, r.base
	out, err := cmd.CombinedOutput()
	if err != nil {
		r.t.Fatalf("%s: %v\n%s", script, err, out)
	}
	return strings.TrimRight(string(out), "\n")
}

func (r *corpusRun) answers(steps [][]string) []any {
	var answers []any
	for _, step := range steps {
		answers = append(answers, r.plain(r.answer(step)))
	}
	return answers
}

func (r *corpusRun) answer(step []string) any {
	name := step[0]
	args := make([]string, len(step)-1)
	for i, arg := range step[1:] {
		args[i] = r.filled(arg)
	}
	switch name {
	case "$":
		return r.shell(args[0])
	case "=":
		r.names[args[0]] = r.shell(args[1])
		return nil
	case "env":
		mustRun(r.t, os.Setenv(args[0], args[1]))
		return nil
	case "cancel":
		r.stop()
		return nil
	}
	short := strings.HasPrefix(name, "!")
	call, ok := corpusCalls[strings.TrimPrefix(name, "!")]
	if !ok {
		r.t.Fatalf("no call named %q", name)
	}
	answer, err := call(r, args)
	if err == nil {
		return answer
	}
	message := err.Error()
	if short {
		cut, _, _ := strings.Cut(message, "failed")
		message = cut + "failed"
	}
	return map[string]any{"error": message, "kind": errorKind(err)}
}

func errorKind(err error) string {
	var refusal *Refusal
	var exit *exec.ExitError
	var bare *BareNameError
	switch {
	case errors.As(err, &refusal):
		return "refused"
	case errors.As(err, &bare):
		return "bare name"
	case errors.Is(err, ErrAuthorizationMissing):
		return "authorization"
	case errors.Is(err, context.Canceled):
		return "canceled"
	case errors.Is(err, context.DeadlineExceeded):
		return "deadline"
	case errors.As(err, &exit):
		return "exit " + strconv.Itoa(exit.ExitCode())
	}
	return ""
}

func (r *corpusRun) filled(text string) string {
	for name, value := range r.names {
		text = strings.ReplaceAll(text, "{"+name+"}", value)
	}
	return text
}

// plain is the answer as JSON holds it, without the fields that say nothing and without the names of this run.
func (r *corpusRun) plain(answer any) any {
	content, err := json.Marshal(answer)
	if err != nil {
		r.t.Fatal(err)
	}
	var plain any
	if err := json.Unmarshal(content, &plain); err != nil {
		r.t.Fatal(err)
	}
	return r.pruned(plain)
}

// mountPoint matches what git says instead where the folder for temporary files is a file system of its own.
var mountPoint = regexp.MustCompile(`(?s)\(or any parent up to mount point .*?not set\)\.`)

func (r *corpusRun) pruned(value any) any {
	switch value := value.(type) {
	case string:
		value = mountPoint.ReplaceAllString(value, "(or any of the parent directories): .git")
		for _, name := range r.unnamed {
			value = strings.ReplaceAll(value, name[0], name[1])
		}
		return strings.ReplaceAll(value, r.root, "{ROOT}")
	case []any:
		for i := range value {
			value[i] = r.pruned(value[i])
		}
	case map[string]any:
		kept := map[string]any{}
		for key, field := range value {
			field = r.pruned(field)
			list, isList := field.([]any)
			object, isObject := field.(map[string]any)
			if field == nil || field == "" || field == false || field == 0.0 || isList && len(list) == 0 || isObject && len(object) == 0 {
				continue
			}
			kept[r.pruned(key).(string)] = field
		}
		return kept
	}
	return value
}

type corpusCall func(r *corpusRun, a []string) (any, error)

func number(text string) int {
	n, err := strconv.Atoi(text)
	if err != nil {
		panic(err)
	}
	return n
}

func listed(text string) []string {
	return strings.FieldsFunc(text, func(c rune) bool { return c == ',' })
}

func instant(at time.Time) string {
	if at.IsZero() {
		return ""
	}
	return at.UTC().Format(time.RFC3339)
}

func corpusLimits(a []string) UntrackedLimits {
	return UntrackedLimits{Files: number(a[0]), Bytes: int64(number(a[1])), FileBytes: int64(number(a[2]))}
}

func done(err error) (any, error) { return "done", err }

func printed(out []byte, err error) (any, error) { return string(out), err }

func corpusVouched(text string) []Vouched {
	var vouched []Vouched
	for _, pair := range listed(text) {
		path, from, _ := strings.Cut(pair, "=")
		vouched = append(vouched, Vouched{Path: path, From: from})
	}
	return vouched
}

func corpusRoots(a []string) []ScanRoot {
	var roots []ScanRoot
	for _, root := range a {
		path, depth, _ := strings.Cut(root, "=")
		roots = append(roots, ScanRoot{Path: path, Depth: number(depth)})
	}
	return roots
}

var corpusCalls = map[string]corpusCall{
	"output": func(r *corpusRun, a []string) (any, error) {
		return printed(r.client.Output(r.ctx, Operation(a[0]), a[1], a[2:]...))
	},
	"combined": func(r *corpusRun, a []string) (any, error) {
		return printed(r.client.Combined(r.ctx, Operation(a[0]), a[1], a[2:]...))
	},
	"noOutput": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.NoOutput(r.ctx, Operation(a[0]), a[1], a[2:]...))
	},
	"stdin": func(r *corpusRun, a []string) (any, error) {
		return printed(r.client.OutputWithStdin(r.ctx, OpMetadata, a[0], strings.NewReader(a[1]), a[2:]...))
	},
	"ask": func(r *corpusRun, a []string) (any, error) {
		return printed(r.client.outputWithEnv(r.ctx, OpMetadata, a[0], nil, nil, a[1:]...))
	},
	"timeout": func(r *corpusRun, a []string) (any, error) {
		limit, err := time.ParseDuration(a[1])
		if err != nil {
			return nil, err
		}
		return printed(r.client.OutputWithTimeout(r.ctx, Operation(a[0]), limit, a[2], a[3:]...))
	},
	"inRepository": func(r *corpusRun, a []string) (any, error) {
		repository := map[string]string{}
		for _, pair := range listed(a[1]) {
			name, value, _ := strings.Cut(pair, "=")
			repository[name] = value
		}
		return printed(r.client.OutputInRepository(r.ctx, OpMetadata, a[0], repository, a[2:]...))
	},
	"authorized": func(r *corpusRun, a []string) (any, error) {
		return printed(r.client.combinedWithHTTPAuthorization(r.ctx, OpNetwork, a[0], a[1], a[2], a[3:]...))
	},
	"canonicalize": func(_ *corpusRun, a []string) (any, error) { return CanonicalizePath(a[0]), nil },
	"branchInfo": func(r *corpusRun, a []string) (any, error) {
		return r.client.GetBranchInfo(r.ctx, a[0])
	},
	"repoRoot": func(r *corpusRun, a []string) (any, error) { return r.client.GetRepoRoot(r.ctx, a[0]) },
	"picker": func(r *corpusRun, a []string) (any, error) {
		root, ok, err := r.client.ResolvePickerRepoTarget(r.ctx, a[0])
		if !ok {
			return "none", nil
		}
		return root, err
	},
	"headCommit": func(r *corpusRun, a []string) (any, error) { return r.client.GetHeadCommit(r.ctx, a[0]) },
	"expand":     func(_ *corpusRun, a []string) (any, error) { return ExpandPath(a[0]), nil },
	"deleteBranch": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.DeleteBranch(r.ctx, a[0], a[1], a[2] == "force"))
	},
	"switchBranch":     func(r *corpusRun, a []string) (any, error) { return done(r.client.SwitchBranch(r.ctx, a[0], a[1])) },
	"createBranch":     func(r *corpusRun, a []string) (any, error) { return done(r.client.CreateBranch(r.ctx, a[0], a[1])) },
	"currentBranch":    func(r *corpusRun, a []string) (any, error) { return r.client.GetCurrentBranch(r.ctx, a[0]) },
	"checkedOutBranch": func(r *corpusRun, a []string) (any, error) { return r.client.CheckedOutBranch(r.ctx, a[0]) },
	"listRemotes":      func(r *corpusRun, a []string) (any, error) { return r.client.ListRemotes(r.ctx, a[0]) },
	"refExists":        func(r *corpusRun, a []string) (any, error) { return r.client.RefExists(r.ctx, a[0], a[1]) },
	"branchCommit":     func(r *corpusRun, a []string) (any, error) { return r.client.BranchCommit(r.ctx, a[0], a[1]) },
	"fetchBranch": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.FetchRemoteBranch(r.ctx, a[0], a[1], a[2]))
	},
	"fetchRemotes": func(r *corpusRun, a []string) (any, error) { return done(r.client.FetchRemotes(r.ctx, a[0])) },
	"pullRevision": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.EnsurePullRequestRevision(r.ctx, a[0], a[1], number(a[2]), a[3], a[4]))
	},
	"headInfo": func(r *corpusRun, a []string) (any, error) {
		hash, at := r.client.GetHeadCommitInfo(r.ctx, a[0])
		return []string{hash, at}, nil
	},
	"defaultBranch": func(r *corpusRun, a []string) (any, error) { return r.client.GetDefaultBranch(r.ctx, a[0]) },
	"changedWork":   func(r *corpusRun, a []string) (any, error) { return r.client.ChangedWork(r.ctx, a[0]) },
	"changesSince":  func(r *corpusRun, a []string) (any, error) { return r.client.WorktreeChangesSince(r.ctx, a[0], a[1]) },
	"cloneShallow": func(r *corpusRun, a []string) (any, error) {
		_, err := r.client.CloneDepthOne(r.ctx, a[0], a[1], r.base)
		return done(err)
	},
	"clone":      func(r *corpusRun, a []string) (any, error) { return done(r.client.Clone(r.ctx, a[0], a[1])) },
	"ensureRepo": func(r *corpusRun, a []string) (any, error) { return r.client.EnsureRepo(r.ctx, a[0], a[1]) },
	"parseRemote": func(_ *corpusRun, a []string) (any, error) {
		id, ok := ParseRemote(a[0])
		if !ok {
			return "none", nil
		}
		return id.String(), nil
	},
	"parseIdentity": func(_ *corpusRun, a []string) (any, error) {
		id, err := ParseIdentity(a[0])
		return id.String(), err
	},
	"parseRepoArg": func(_ *corpusRun, a []string) (any, error) {
		arg, err := ParseRepoArg(a[0])
		if arg.Short != nil {
			return []string{arg.Short.Owner, arg.Short.Name}, err
		}
		return arg.Identity.String(), err
	},
	"landed":       func(r *corpusRun, a []string) (any, error) { return r.client.LandedAsPatches(r.ctx, a[0], a[1], a[2]) },
	"onSomeBranch": func(r *corpusRun, a []string) (any, error) { return r.client.OnSomeBranch(r.ctx, a[0], a[1]) },
	"cacheKey":     func(_ *corpusRun, a []string) (any, error) { return RepositoryCacheKey(a[0]), nil },
	"validate":     func(r *corpusRun, a []string) (any, error) { return r.client.ValidateLocalClone(r.ctx, a[0], a[1]) },
	"cloneOrigin":  func(r *corpusRun, a []string) (any, error) { return r.client.LocalCloneOrigin(r.ctx, a[0], a[1]) },
	"managedClone": func(r *corpusRun, a []string) (any, error) {
		path, cloned, err := r.client.EnsureManagedClone(r.ctx, a[0], a[1], a[2], a[3])
		return []any{path, cloned}, err
	},
	"personalClone": func(r *corpusRun, a []string) (any, error) { return r.client.ClonePersonal(r.ctx, a[0], a[1], a[2]) },
	"publish": func(r *corpusRun, a []string) (any, error) {
		return r.client.publishManagedClone(r.ctx, a[0], a[1], a[2])
	},
	"origin": func(r *corpusRun, a []string) (any, error) { return r.client.RepositoryOrigin(r.ctx, a[0]), nil },
	"originIdentity": func(r *corpusRun, a []string) (any, error) {
		id, err := r.client.OriginIdentity(r.ctx, a[0])
		return id.String(), err
	},
	"parseRebuildable": func(_ *corpusRun, a []string) (any, error) {
		rebuildable, err := parseRebuildable(a[0])
		covered := []string{}
		for _, entry := range a[1:] {
			if rebuildable.Covers(entry) {
				covered = append(covered, entry)
			}
		}
		return covered, err
	},
	"rebuildableAt": func(r *corpusRun, a []string) (any, error) {
		rebuildable, err := r.client.RebuildableAt(r.ctx, a[0], a[1])
		covered := []string{}
		for _, entry := range a[2:] {
			if rebuildable.Covers(entry) {
				covered = append(covered, entry)
			}
		}
		return covered, err
	},
	"sortIgnored": func(_ *corpusRun, a []string) (any, error) {
		rebuildable, err := parseRebuildable(strings.Join(listed(a[2]), "\n"))
		return SortIgnored(a[0], a[3:], corpusVouched(a[1]), rebuildable), err
	},
	"sameBytes":   func(_ *corpusRun, a []string) (any, error) { return done(SameBytes(a[0], a[1], a[2])) },
	"fileSum":     func(_ *corpusRun, a []string) (any, error) { return FileSum(a[0]) },
	"resolveRepo": func(r *corpusRun, a []string) (any, error) { return r.client.ResolveRepoDir(r.ctx, a[0]) },
	"remoteName":  func(_ *corpusRun, a []string) (any, error) { return repoNameFromRemote(a[0]), nil },
	"sameRepo":    func(_ *corpusRun, a []string) (any, error) { return sameRepository(a[0], a[1]), nil },
	"loss": func(r *corpusRun, a []string) (any, error) {
		return withoutToken(r.client.SavedCheckoutLoss(r.ctx, a[0], r.saved))
	},
	"lossToken":    func(_ *corpusRun, a []string) (any, error) { return corpusLossToken(a), nil },
	"scan":         func(r *corpusRun, a []string) (any, error) { return r.index.Scan(corpusRoots(a)), nil },
	"freshScan":    func(_ *corpusRun, a []string) (any, error) { return (&CloneIndex{}).Scan(corpusRoots(a)), nil },
	"readOrigin":   func(_ *corpusRun, a []string) (any, error) { return ReadOriginURL(a[0]), nil },
	"listFiles":    func(r *corpusRun, a []string) (any, error) { return r.client.ListFiles(r.ctx, a[0]) },
	"listMatching": func(r *corpusRun, a []string) (any, error) { return r.client.ListFilesMatching(r.ctx, a[0], a[1:]) },
	"grep": func(r *corpusRun, a []string) (any, error) {
		return r.client.Grep(r.ctx, a[0], a[1], number(a[2]), number(a[3]), number(a[4]))
	},
	"aroundMatch":   func(_ *corpusRun, a []string) (any, error) { return aroundMatch(a[0], a[1], number(a[2])), nil },
	"resolveCommit": func(r *corpusRun, a []string) (any, error) { return r.client.ResolveCommit(r.ctx, a[0], a[1]) },
	"updateRef":     func(r *corpusRun, a []string) (any, error) { return done(r.client.UpdateRef(r.ctx, a[0], a[1], a[2])) },
	"snapshot": func(r *corpusRun, a []string) (any, error) {
		commit, left, err := r.client.SnapshotWorktree(r.ctx, a[0], a[1], a[2], corpusLimits(a[3:]))
		return map[string]any{"Commit": commit, "LeftOut": left}, err
	},
	"blobs": func(r *corpusRun, a []string) (any, error) {
		blobs, err := r.client.ReadBlobs(r.ctx, a[0], a[1:])
		contents := []any{}
		for _, blob := range blobs {
			if blob.Found {
				contents = append(contents, string(blob.Content))
			} else {
				contents = append(contents, nil)
			}
		}
		return contents, err
	},
	"treeChanges": func(r *corpusRun, a []string) (any, error) { return r.client.TreeChanges(r.ctx, a[0], a[1], a[2]) },
	"worktreeChanges": func(r *corpusRun, a []string) (any, error) {
		return r.client.WorktreeChanges(r.ctx, a[0], a[1], corpusLimits(a[2:]))
	},
	"parseChanges": func(_ *corpusRun, a []string) (any, error) { return parseChanges([]byte(a[0])), nil },
	"megabytes":    func(_ *corpusRun, a []string) (any, error) { return megabytes(int64(number(a[0]))), nil },
	"states":       func(r *corpusRun, a []string) (any, error) { return r.client.ListWorktreeStates(r.ctx, a[0]) },
	"dirtyCount":   func(r *corpusRun, a []string) (any, error) { return r.client.WorktreeDirtyCount(r.ctx, a[0]) },
	"unsaved":      func(r *corpusRun, a []string) (any, error) { return r.client.UnsavedFiles(r.ctx, a[0]) },
	"ignored":      func(r *corpusRun, a []string) (any, error) { return r.client.IgnoredEntries(r.ctx, a[0]) },
	"setup": func(r *corpusRun, a []string) (any, error) {
		setup, err := r.client.ReadWorktreeSetup(r.ctx, a[0])
		locks := map[string]string{}
		for name, at := range setup.Locks {
			locks[name] = instant(at)
		}
		return map[string]any{"AddedAt": instant(setup.AddedAt), "GitUsed": instant(setup.GitUsed), "Underway": setup.Underway, "Locks": locks}, err
	},
	"isAncestor": func(r *corpusRun, a []string) (any, error) { return r.client.IsAncestor(r.ctx, a[0], a[1], a[2]) },
	"ahead":      func(r *corpusRun, a []string) (any, error) { return r.client.CommitsAhead(r.ctx, a[0], a[1], a[2]) },
	"treeHashes": func(r *corpusRun, a []string) (any, error) {
		hashes, err := r.client.TreeHashesOnHistory(r.ctx, a[0], a[1])
		return slices.Sorted(maps.Keys(hashes)), err
	},
	"treeHash":    func(r *corpusRun, a []string) (any, error) { return r.client.TreeHash(r.ctx, a[0], a[1]) },
	"stashCounts": func(r *corpusRun, a []string) (any, error) { return r.client.StashCountsByBranch(r.ctx, a[0]) },
	"lastCommit": func(r *corpusRun, a []string) (any, error) {
		at, err := r.client.LastCommitTime(r.ctx, a[0])
		return instant(at), err
	},
	"newest": func(r *corpusRun, a []string) (any, error) {
		at, err := NewestTreeModTimeContext(r.ctx, a[0])
		return instant(at), err
	},
	"traits": func(_ *corpusRun, a []string) (any, error) {
		traits, ok := ReadRepoTraits(a[0])
		return []any{traits, ok}, nil
	},
	"worktrees":     func(r *corpusRun, a []string) (any, error) { return r.client.ObserveWorktrees(r.ctx, a[0]) },
	"liveWorktrees": func(r *corpusRun, a []string) (any, error) { return r.client.ObserveLiveWorktrees(r.ctx, a[0]) },
	"prune":         func(r *corpusRun, a []string) (any, error) { return done(r.client.PruneWorktrees(r.ctx, a[0])) },
	"forget": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.ForgetMissingWorktree(r.ctx, a[0], a[1]))
	},
	"finish": func(r *corpusRun, a []string) (any, error) { return done(r.client.FinishWorktreeCheckout(r.ctx, a[0])) },
	"fromPoint": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.CreateWorktreeFromPoint(r.ctx, a[0], a[1], a[2], a[3]))
	},
	"detached": func(r *corpusRun, a []string) (any, error) {
		return r.client.EnsureDetachedWorktreeAtRevisionWithHTTPAuthorization(r.ctx, a[0], a[1], a[2], a[3])
	},
	"session": func(r *corpusRun, a []string) (any, error) {
		return r.client.EnsureAutomationSessionWorktree(r.ctx, a[0], a[1], a[2], a[3], a[4] == "persisted")
	},
	"fromBranch": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.CreateWorktreeFromBranch(r.ctx, a[0], a[1], a[2]))
	},
	"fromRemote": func(r *corpusRun, a []string) (any, error) {
		return r.client.CreateWorktreeFromRemoteBranch(r.ctx, a[0], a[1], a[2])
	},
	"deleteWorktree": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.DeleteWorktree(r.ctx, a[0], a[1], a[2] == "force"))
	},
	"mainRepo":      func(_ *corpusRun, a []string) (any, error) { return GetMainRepoFromWorktree(a[0]), nil },
	"repoWorktrees": func(_ *corpusRun, a []string) (any, error) { return RepositoryWorktrees(a[0]), nil },
	"isClean":       func(r *corpusRun, a []string) (any, error) { return r.client.IsWorktreeClean(r.ctx, a[0]) },
	"generatePath":  func(_ *corpusRun, a []string) (any, error) { return GenerateWorktreePath(a[0], a[1]), nil },
	"resolveMain":   func(r *corpusRun, a []string) (any, error) { return r.client.ResolveMainRepoPath(r.ctx, a[0]), nil },
	"root":          func(r *corpusRun, a []string) (any, error) { return r.client.RepositoryRoot(r.ctx, a[0]) },
	"top":           func(_ *corpusRun, a []string) (any, error) { return RepositoryTop(a[0]), nil },
	"redact":        func(_ *corpusRun, a []string) (any, error) { return redactGitArg(a[0]), nil },
	"save": func(r *corpusRun, a []string) (any, error) {
		saved, err := r.client.SaveCheckout(r.ctx, a[0], a[1], a[2])
		if err != nil {
			return nil, err
		}
		r.saved = saved
		r.names["SAVED"], r.names["SAVED12"] = saved.Commit, saved.Commit[:12]
		r.unnamed = append(r.unnamed, [2]string{saved.Commit, "{SAVED}"}, [2]string{saved.Commit[:12], "{SAVED12}"})
		return saved, nil
	},
	"vouch": func(r *corpusRun, a []string) (any, error) {
		r.saved.Vouched = corpusVouched(a[0])
		return done(nil)
	},
	"declare": func(r *corpusRun, a []string) (any, error) {
		rebuildable, err := parseRebuildable(a[0])
		r.saved.Rebuildable = rebuildable
		return done(err)
	},
	"remove": func(r *corpusRun, _ []string) (any, error) { return done(r.client.RemoveSavedCheckout(r.ctx, r.saved)) },
	"restore": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.RestoreSavedCheckout(r.ctx, a[0], r.saved))
	},
	"takeBack": func(r *corpusRun, a []string) (any, error) { return done(r.client.TakeBackRestore(r.ctx, a[0], a[1])) },
	"matches": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.MatchesSavedCheckout(r.ctx, a[0], r.saved, a[1] == "ignored"))
	},
	"release": func(r *corpusRun, a []string) (any, error) {
		return done(r.client.ReleaseSavedCheckout(r.ctx, a[0], r.saved))
	},
	"refCommit": func(r *corpusRun, a []string) (any, error) { return r.client.SavedRefCommit(r.ctx, a[0], a[1]) },
	"match": func(_ *corpusRun, a []string) (any, error) {
		return path.Match(a[0], a[1])
	},
	"url": func(_ *corpusRun, a []string) (any, error) {
		parsed, err := url.Parse(a[0])
		if err != nil {
			return nil, err
		}
		return map[string]any{"Text": parsed.String(), "Scheme": parsed.Scheme, "Host": parsed.Host, "Path": parsed.Path, "Escaped": parsed.EscapedPath(), "Query": parsed.RawQuery, "Fragment": parsed.Fragment, "Abs": parsed.IsAbs()}, nil
	},
	"isLocal": func(_ *corpusRun, a []string) (any, error) { return filepath.IsLocal(a[0]), nil },
}

func withoutToken(loss SavedLoss, err error) (any, error) {
	loss.Token = strconv.Itoa(len(loss.Token))
	return loss, err
}

func corpusLossToken(a []string) string {
	var commits []LostCommit
	for _, commit := range listed(a[1]) {
		commits = append(commits, LostCommit{Commit: commit, Subject: "left out of the token"})
	}
	var files []ChangedFile
	for i, path := range a[2:] {
		files = append(files, ChangedFile{Path: path, Status: "M ", Bytes: int64(i)})
	}
	return lossToken(a[0], commits, files)
}
