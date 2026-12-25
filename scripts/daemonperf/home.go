package main

import (
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

type homeSize struct {
	Seeds, Documents, NotebookFiles, ClosedSessions int
}

const (
	seedsAPlot         = 50
	sessionsAStandIn   = 4
	documentNamespace  = "perf/home"
	documentCollection = "notes"
)

var builtHome sync.Mutex

func prose(n, words int) string {
	vocabulary := strings.Fields("attn keeps agents terminals seeds documents and desktops in one place so that the person can see what runs what waits and what is done without opening each one")
	var out strings.Builder
	for i := range words {
		out.WriteString(vocabulary[(n+i*7)%len(vocabulary)])
		if i%12 == 11 {
			out.WriteString(".\n\n")
		} else {
			out.WriteByte(' ')
		}
	}
	return out.String()
}

func templateDir(opts options, home string) string {
	return filepath.Join(opts.work, "template-"+home)
}

func template(opts options, home string) (string, error) {
	builtHome.Lock()
	defer builtHome.Unlock()
	dir := templateDir(opts, home)
	if _, err := os.Stat(filepath.Join(dir, "built")); err == nil {
		return dir, nil
	}
	if err := os.RemoveAll(dir); err != nil {
		return "", err
	}
	w, err := newWorld(opts, opts.engines[0], dir)
	if err != nil {
		return "", err
	}
	began := time.Now()
	if err := build(opts, home, w); err != nil {
		reportCleanup(w.close())
		return "", fmt.Errorf("make the %s home: %w: %s", home, err, w.tail())
	}
	if err := w.close(); err != nil {
		return "", err
	}
	fmt.Printf("%s the %s home took %s\n", time.Now().Format(time.TimeOnly), home, time.Since(began).Round(time.Second))
	return dir, os.WriteFile(filepath.Join(dir, "built"), nil, 0o600)
}

func build(opts options, home string, w *world) error {
	if _, err := w.start(); err != nil {
		return err
	}
	a, err := w.connect()
	if err != nil {
		return err
	}
	defer a.close()
	if home == emptyHome {
		return nil
	}
	var plot string
	for i := range opts.size.Seeds {
		args := map[string]any{"title": fmt.Sprintf("Made-up seed %d", i), "body": prose(i, 220)}
		if i%seedsAPlot != 0 {
			args["part_of"] = plot
		}
		var planted protocol.SeedPlantResult
		if err := w.command(a.profile, "seed plant", args, &planted); err != nil {
			return err
		}
		if i%seedsAPlot == 0 {
			plot = planted.ID
		}
		if i%2 == 0 {
			if err := w.command(a.profile, "seed note", map[string]any{"seed": planted.ID, "text": prose(i+1, 60)}, nil); err != nil {
				return err
			}
		}
	}
	if opts.size.Documents > 0 {
		if _, _, _, err := w.ask(map[string]any{"cmd": protocol.CmdDocDefine, "schema": protocol.DocumentCollectionSchema{
			Namespace: documentNamespace, Collection: documentCollection,
			Fields: []protocol.DocumentFieldSpec{{Name: "title", Type: "string"}},
		}}); err != nil {
			return err
		}
	}
	for i := range opts.size.Documents {
		body := fmt.Sprintf(`{"title":"Made-up document %d","text":%q}`, i, prose(i, 300))
		if _, _, _, err := w.ask(map[string]any{"cmd": protocol.CmdDocPut, "namespace": documentNamespace, "collection": documentCollection, "id": fmt.Sprintf("doc-%d", i), "body": body}); err != nil {
			return err
		}
	}
	if err := writeNotebook(w, opts.size.NotebookFiles); err != nil {
		return err
	}
	for i := range opts.size.ClosedSessions {
		agent := protocol.AgentShellValue
		if i%sessionsAStandIn == 0 {
			agent = "claude"
		}
		session, err := a.spawn(agent, w.work)
		if err != nil {
			return err
		}
		if agent == "claude" {
			if err := w.awaitLaunch(); err != nil {
				return err
			}
		}
		if err := a.closeSession(session); err != nil {
			return err
		}
		a.forget()
	}
	return nil
}

func writeNotebook(w *world, files int) error {
	if _, err := os.Stat(w.notebook()); err != nil {
		return fmt.Errorf("the daemon made no Notebook: %w", err)
	}
	for i := range files {
		dir := filepath.Join(w.notebook(), "knowledge", fmt.Sprintf("topic-%d", i%40))
		if err := os.MkdirAll(dir, 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(filepath.Join(dir, fmt.Sprintf("note-%d.md", i)), fmt.Appendf(nil, "# Made-up note %d\n\n%s", i, prose(i, 500)), 0o644); err != nil {
			return err
		}
	}
	return nil
}

func freshWorld(opts options, home string, e engine, label string) (*world, error) {
	from, err := template(opts, home)
	if err != nil {
		return nil, err
	}
	root := filepath.Join(opts.work, label+"-"+home+"-"+e.name)
	if err := os.RemoveAll(root); err != nil {
		return nil, err
	}
	for _, part := range []string{"data", "home", "toolhome"} {
		if err := copyTree(filepath.Join(from, part), filepath.Join(root, part)); err != nil {
			return nil, err
		}
	}
	if err := os.RemoveAll(filepath.Join(root, "data", "pty-hosts")); err != nil {
		return nil, err
	}
	return newWorld(opts, e, root)
}

func copyTree(from, to string) error {
	return filepath.WalkDir(from, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		relative, err := filepath.Rel(from, path)
		if err != nil {
			return err
		}
		target := filepath.Join(to, relative)
		switch {
		case entry.IsDir():
			return os.MkdirAll(target, 0o700)
		case entry.Type()&fs.ModeSymlink != 0:
			link, err := os.Readlink(path)
			if err != nil {
				return err
			}
			return os.Symlink(link, target)
		case entry.Type().IsRegular():
			info, err := entry.Info()
			if err != nil {
				return err
			}
			if err := copyFile(path, target); err != nil {
				return err
			}
			return os.Chmod(target, info.Mode().Perm())
		}
		return nil
	})
}

type running struct {
	*world
	app       *app
	terminals []string
}

func startRunning(opts options, home string, e engine, label string) (*running, error) {
	w, err := freshWorld(opts, home, e, label)
	if err != nil {
		return nil, err
	}
	r := &running{world: w}
	if _, err = w.start(); err == nil {
		r.app, err = w.connect()
	}
	if err != nil {
		reportCleanup(w.close())
		return nil, err
	}
	return r, nil
}

func (r *running) openTerminals(count int) error {
	for i := range count {
		agent := protocol.AgentShellValue
		if i%2 == 1 {
			agent = "claude"
		}
		session, err := r.app.spawn(agent, r.work)
		if err != nil {
			return err
		}
		if agent == "claude" {
			if err := r.awaitLaunch(); err != nil {
				return err
			}
		}
		terminal, err := r.app.terminal(session)
		if err != nil {
			return err
		}
		r.terminals = append(r.terminals, terminal)
	}
	return nil
}

func (r *running) end() error {
	if r.app != nil {
		r.app.close()
	}
	return r.close()
}
