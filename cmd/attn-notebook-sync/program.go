package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"maps"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"sync"
	"time"

	"github.com/victorarias/attnsync/lib/attnsync"
	"github.com/victorarias/attnsync/lib/config"
	"github.com/victorarias/attnsync/lib/events"
	"github.com/victorarias/attnsync/lib/protocol"
)

const markerName = ".attn/notebook-sync"

const watched = events.StateChanged | events.LocalIndexUpdated | events.RemoteIndexUpdated | events.FolderErrors |
	events.RemoteDownloadProgress | events.ClusterConfigReceived | events.DeviceConnected | events.DeviceDisconnected

type program struct {
	control *net.UnixConn
	log     io.Writer
	pidFile *os.File
	open    openRequest
	engine  *attnsync.Engine
	outbox  outbox

	mu      sync.Mutex
	applied shared
}

func (p *program) run() {
	incoming := requests{control: p.control}
	if err := p.start(&incoming); err != nil {
		p.leave(answer{Failed: &failedAnswer{Error: err.Error()}}, 1)
	}
	ctx, stop := context.WithCancel(context.Background())
	served := make(chan error, 1)
	go func() { served <- p.engine.Serve(ctx) }()
	p.outbox.start(p.control)
	p.outbox.send(answer{Opened: &struct{}{}})
	reports := make(chan struct{}, 1)
	go p.report(ctx, reports)
	changes := make(chan setFoldersRequest, 16)
	go p.applyChanges(ctx, changes, reports)

	stopping := make(chan struct{})
	go func() {
		for {
			next, err := incoming.next()
			switch {
			case err != nil:
				os.Exit(0)
			case next.Stop != nil:
				close(stopping)
			case next.SetFolders != nil:
				changes <- *next.SetFolders
			case next.Serve != nil:
				stream, err := incoming.takeFile()
				if err != nil {
					p.outbox.send(answer{Ended: &endedAnswer{Stream: next.Serve.Stream, Error: err.Error()}})
					continue
				}
				go p.serve(ctx, *next.Serve, stream)
			}
		}
	}()
	select {
	case <-stopping:
		stop()
		<-served
		os.Exit(0)
	case err := <-served:
		p.outbox.stop()
		p.leave(answer{Failed: &failedAnswer{Error: fmt.Sprint(err)}}, 1)
	}
}

func (p *program) leave(last answer, code int) {
	_ = json.NewEncoder(p.control).Encode(last)
	os.Exit(code)
}

func (p *program) start(incoming *requests) error {
	first, err := incoming.next()
	if err != nil {
		return err
	}
	if first.Open == nil {
		return errors.New("the first message is not open")
	}
	if first.Open.Protocol != protocolVersion {
		return fmt.Errorf("this Notebook sync program speaks protocol %d, and the daemon %d; restart attn", protocolVersion, first.Open.Protocol)
	}
	if p.pidFile, err = incoming.takeFile(); err != nil {
		return err
	}
	p.open, p.applied = *first.Open, first.Open.shared
	logger := slog.New(slog.NewTextHandler(p.log, &slog.HandlerOptions{Level: slog.LevelWarn}))
	p.engine, err = attnsync.New(p.open.Index, p.configuration(p.applied), deviceOf(p.open.Device), logger)
	return err
}

func deviceOf(daemon string) protocol.DeviceID {
	return protocol.NewDeviceID([]byte("attn-daemon:" + daemon))
}

func (p *program) configuration(asked shared) config.Configuration {
	self := deviceOf(p.open.Device)
	cfg := attnsync.Configuration(self)
	devices := []config.FolderDeviceConfiguration{{DeviceID: self}}
	for _, peer := range asked.Peers {
		device := cfg.Defaults.Device.Copy()
		device.DeviceID = deviceOf(peer)
		cfg.Devices = append(cfg.Devices, device)
		devices = append(devices, config.FolderDeviceConfiguration{DeviceID: device.DeviceID})
	}
	for _, wanted := range asked.Folders {
		folder := cfg.Defaults.Folder.Copy()
		folder.ID, folder.Path, folder.Type, folder.Paused = wanted.ID, wanted.Root, config.FolderTypeSendReceive, wanted.Paused
		folder.MarkerName = markerName
		folder.RescanIntervalS = p.open.RescanEveryS
		folder.FSWatcherEnabled = true
		if p.open.WatchDelayS > 0 {
			folder.FSWatcherDelayS = p.open.WatchDelayS
		}
		folder.Versioning.Type = "trashcan"
		folder.Versioning.FSPath = p.open.Trash
		folder.Versioning.Params = map[string]string{"cleanoutDays": strconv.Itoa(p.open.TrashDays)}
		folder.Devices = slices.Clone(devices)
		cfg.Folders = append(cfg.Folders, folder)
	}
	return cfg
}

func (p *program) applyChanges(ctx context.Context, changes <-chan setFoldersRequest, reports chan<- struct{}) {
	select {
	case <-p.engine.Ready():
	case <-ctx.Done():
		return
	}
	for {
		select {
		case change := <-changes:
			done := doneAnswer{Request: change.Request}
			if err := p.engine.Configure(p.configuration(change.shared)); err != nil {
				done.Error = err.Error()
			} else {
				p.mu.Lock()
				p.applied = change.shared
				p.mu.Unlock()
			}
			p.outbox.send(answer{Done: &done})
			p.outbox.repeatStatus()
			wake(reports)
		case <-ctx.Done():
			return
		}
	}
}

func wake(reports chan<- struct{}) {
	select {
	case reports <- struct{}{}:
	default:
	}
}

func (p *program) serve(ctx context.Context, asked serveRequest, stream *os.File) {
	ended := endedAnswer{Stream: asked.Stream}
	conn, err := net.FileConn(stream)
	stream.Close()
	if err == nil {
		err = p.engine.ServeConn(ctx, conn, deviceOf(asked.Peer))
	}
	if err != nil {
		ended.Error = err.Error()
	}
	p.outbox.send(answer{Ended: &ended})
}

func (p *program) report(ctx context.Context, asked <-chan struct{}) {
	select {
	case <-p.engine.Ready():
	case <-ctx.Done():
		return
	}
	sub, err := p.engine.SubscribeContext(ctx, watched)
	if err != nil {
		return
	}
	defer sub.Unsubscribe()
	p.outbox.setStatus(p.status())
	every := time.Duration(p.open.ReportEveryMS) * time.Millisecond
	var due <-chan time.Time
	for {
		select {
		case event, open := <-sub.C():
			if !open {
				return
			}
			if event.Type == events.LocalIndexUpdated {
				data, _ := event.Data.(map[string]any)
				folder, _ := data["folder"].(string)
				paths, _ := data["filenames"].([]string)
				conflicts := slices.DeleteFunc(slices.Clone(paths), func(path string) bool { return !attnsync.IsConflict(path) })
				if len(conflicts) > 0 {
					p.outbox.addConflicts(folder, conflicts, p.status())
				}
			}
			if due == nil {
				due = time.After(every)
			}
		case <-sub.Overflow():
			p.outbox.missed()
			if due == nil {
				due = time.After(every)
			}
		case <-due:
			due = nil
			p.outbox.setStatus(p.status())
		case <-asked:
			p.outbox.setStatus(p.status())
		case <-ctx.Done():
			return
		}
	}
}

func (p *program) status() []folderStatus {
	p.mu.Lock()
	applied := p.applied
	p.mu.Unlock()
	all := []folderStatus{}
	for _, folder := range applied.Folders {
		if folder.Paused {
			continue
		}
		for _, peer := range applied.Peers {
			current, err := p.engine.Snapshot(folder.ID, deviceOf(peer))
			one := folderStatus{Folder: folder.ID, Peer: peer, ScanComplete: current.ScanComplete, LocalSequence: current.LocalSequence, PeerSequence: current.PeerSequence,
				NeedItems: current.NeedItems, NeedDeletes: current.NeedDeletes, NeedBytes: current.NeedBytes}
			if err != nil {
				one.Error = err.Error()
			} else if current.Error != nil {
				one.Error = current.Error.Error()
			}
			for _, failure := range current.Errors {
				if one.Error != "" {
					one.Error += "; "
				}
				one.Error += failure.Path + ": " + failure.Err
			}
			all = append(all, one)
		}
	}
	return all
}

// outbox never makes the engine wait for a slow daemon: of a status only the
// newest is kept, and of conflict copies each name once.
type outbox struct {
	mu         sync.Mutex
	answers    []answer
	status     []folderStatus
	sentStatus []folderStatus
	conflicts  map[string]map[string]bool
	overflowed bool
	more       chan struct{}
	halt, done chan struct{}
}

func (o *outbox) start(control io.Writer) {
	o.more, o.halt, o.done = make(chan struct{}, 1), make(chan struct{}), make(chan struct{})
	go func() {
		defer close(o.done)
		to := json.NewEncoder(control)
		for {
			for _, next := range o.take() {
				if to.Encode(next) != nil {
					os.Exit(0)
				}
			}
			select {
			case <-o.more:
			case <-o.halt:
				return
			}
		}
	}()
}

func (o *outbox) stop() {
	close(o.halt)
	<-o.done
}

func (o *outbox) change(change func()) {
	o.mu.Lock()
	change()
	o.mu.Unlock()
	wake(o.more)
}

func (o *outbox) send(next answer) { o.change(func() { o.answers = append(o.answers, next) }) }

func (o *outbox) setStatus(status []folderStatus) { o.change(func() { o.status = status }) }

// repeatStatus has the next status go out also when it is the one sent last: the daemon forgets how a folder stood when
// the folder leaves.
func (o *outbox) repeatStatus() { o.change(func() { o.sentStatus = nil }) }

func (o *outbox) missed() { o.change(func() { o.overflowed = true }) }

// addConflicts comes with the status of that moment, so that the daemon never counts a copy and takes its folder for
// being in sync already.
func (o *outbox) addConflicts(folder string, paths []string, status []folderStatus) {
	o.change(func() {
		o.status = status
		if o.conflicts == nil {
			o.conflicts = map[string]map[string]bool{}
		}
		if o.conflicts[folder] == nil {
			o.conflicts[folder] = map[string]bool{}
		}
		for _, path := range paths {
			o.conflicts[folder][filepath.ToSlash(path)] = true
		}
	})
}

func (o *outbox) take() []answer {
	o.mu.Lock()
	defer o.mu.Unlock()
	taken := o.answers
	o.answers = nil
	news := reportAnswer{Missed: o.overflowed}
	o.overflowed = false
	if o.status != nil && (o.sentStatus == nil || !slices.Equal(o.status, o.sentStatus)) {
		status := o.status
		news.Status, o.sentStatus = &status, status
	}
	o.status = nil
	if len(o.conflicts) > 0 {
		news.Conflicts = map[string][]string{}
	}
	for folder, paths := range o.conflicts {
		news.Conflicts[folder] = slices.Sorted(maps.Keys(paths))
	}
	o.conflicts = nil
	if news.Status != nil || news.Conflicts != nil || news.Missed {
		taken = append(taken, answer{Report: &news})
	}
	return taken
}
