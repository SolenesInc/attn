package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/files"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

const FileCachePruneTimer stepclock.Name = "file-cache-prune"

const fileCachePruneInterval = 24 * time.Hour

func (d *Daemon) newFileCache() *files.Cache {
	return &files.Cache{Folder: filepath.Join(d.dataRoot, files.FolderName), Limit: files.CacheLimit, Now: func() time.Time { return d.clock.Wall() }, Lasts: d.askIsOpen}
}

func (d *Daemon) startFileCache() {
	if err := d.fileCache.Recover(); err != nil {
		d.logf("file cache: clearing what the last run left: %v", err)
	}
	d.life.Go("pruneFileCache", func() {
		d.every(FileCachePruneTimer, fileCachePruneInterval, func() {
			if err := d.fileCache.Prune(); err != nil {
				d.logf("file cache: removing old files: %v", err)
			}
		})
	})
}

func (d *Daemon) handleFileBring(call appCall, msg *protocol.FileBringMessage) {
	result := protocol.FileBringResultMessage{Event: protocol.EventFileBringResult, RequestID: msg.RequestID}
	path, err := d.bringFileFor(call, msg)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success, result.Path = true, &path
	}
	d.sendToClient(call.client, result)
}

func (d *Daemon) bringFileFor(call appCall, msg *protocol.FileBringMessage) (string, error) {
	if !call.trusted {
		return "", errors.New("bringing a file requires the authenticated attn app client")
	}
	at, err := d.fileAddress(call.profile, msg.Address)
	if err != nil {
		return "", err
	}
	host := call.client.relayedFrom()
	if msg.Host != nil {
		host = *msg.Host
	}
	sent := int64(-1)
	return d.bringFile(call.profileEnded, call.profile, at, host, func(done, total int64) {
		percent := int64(100)
		if total > 0 {
			percent = done * 100 / total
		}
		if percent == sent {
			return
		}
		sent = percent
		d.sendToClient(call.client, protocol.FileBringProgressMessage{Event: protocol.EventFileBringProgress, RequestID: msg.RequestID, Bytes: int(done), Total: int(total)})
	})
}

func (d *Daemon) bringFile(ctx context.Context, profileID string, at files.Address, host string, report func(done, total int64)) (string, error) {
	ctx, cancel, isHome := d.home.DeriveContext(ctx)
	defer cancel()
	if !isHome {
		return "", errors.New("only the machine that runs the home brings files")
	}
	addressed := d.addressedFiles()
	by := files.Viewer{ProfileID: profileID}
	file, err := addressed.Open(ctx, by, at)
	if err != nil {
		return "", err
	}
	info := file.Info()
	if info.LeadsTo != "" {
		return "", fmt.Errorf("%s is a symbolic link, and attn hands no symbolic link to another program", info.Name)
	}
	target := d.machineFor(host).Outpost()
	if here := d.pathOn(ctx, by, target, at, file); filepath.Base(here) == info.Name {
		return here, nil
	}
	source, path := addressed.Place(at, file)
	key := files.Key{Profile: profileID, Machine: d.machineFor(source).ID(), Path: path, Version: info.Version}
	file = files.Watched(file, func(done int64) { report(done, info.Bytes) })
	if target == "" {
		return d.fileCache.Put(ctx, key, file)
	}
	return d.putOnOutpost(ctx, target, key, file)
}

func (d *Daemon) putOnOutpost(ctx context.Context, host string, key files.Key, file files.File) (string, error) {
	info := file.Info()
	exchange, answer, err := d.exchangeFile(ctx, host, fileRequest{Put: &filePut{Key: key, Info: info}})
	if err != nil {
		return "", err
	}
	defer exchange.Close()
	if !answer.Send {
		return answer.Path, nil
	}
	content, err := file.Read(ctx, 0, info.Bytes)
	if err != nil {
		return "", err
	}
	defer content.Close()
	ended := make(chan fileAnswer, 1)
	goTransport(func() {
		defer close(ended)
		if answer, err := exchange.next(); err == nil {
			ended <- answer
		}
		_ = exchange.Close()
	})
	_, sendErr := io.Copy(exchange, content)
	if sendErr != nil {
		_ = exchange.Close()
	}
	answer, answered := <-ended
	switch {
	case answered:
		return answer.Path, exchange.refusal(answer)
	case ctx.Err() != nil:
		return "", ctx.Err()
	case errors.Is(sendErr, files.ErrChanged), errors.Is(sendErr, files.ErrCutShort):
		return "", sendErr
	default:
		return "", fmt.Errorf("%s stopped answering while attn brought %s to it", exchange.outpost, info.Name)
	}
}

func (d *Daemon) takeFile(ctx context.Context, stream io.ReadWriter, put filePut) error {
	path, err := d.fileCache.Put(ctx, put.Key, arrivingFile{info: put.Info, stream: stream})
	answer := fileAnswer{Path: path}
	if err != nil {
		answer = fileAnswer{Error: err.Error()}
	}
	return json.NewEncoder(stream).Encode(answer)
}

type arrivingFile struct {
	info   files.Info
	stream io.ReadWriter
}

func (f arrivingFile) Info() files.Info { return f.info }

func (f arrivingFile) Read(_ context.Context, _, length int64) (io.ReadCloser, error) {
	if err := json.NewEncoder(f.stream).Encode(fileAnswer{Send: true}); err != nil {
		return nil, err
	}
	return io.NopCloser(&wholeStream{Reader: f.stream, left: length}), nil
}

func (d *Daemon) forgetFilesOfDeletedProfiles() {
	deleted, err := d.deletedProfiles()
	if err == nil {
		err = d.fileCache.Forget(deleted...)
	}
	if err != nil {
		d.logf("file cache: forgetting deleted profiles: %v", err)
	}
	r := &d.home.outposts
	r.mu.Lock()
	defer r.mu.Unlock()
	for id, run := range r.dialers {
		if run.session != nil {
			d.forgetFilesOn(id, run.session)
		}
	}
}

func (d *Daemon) forgetFilesOn(host string, session *bridgeSession) {
	session.Start("forgetFiles:"+host, func(ctx context.Context) {
		deleted, err := d.deletedProfiles()
		if err == nil && len(deleted) > 0 {
			err = session.Conn().Call(ctx, forgetFilesCall, deleted, nil)
		}
		if err != nil && ctx.Err() == nil {
			d.logf("outpost %s: forgetting the files of deleted profiles: %v", host, err)
		}
	})
}

func (d *Daemon) deletedProfiles() ([]string, error) {
	all, err := d.store.ListProfiles(true)
	if err != nil {
		return nil, err
	}
	var deleted []string
	for _, profile := range all {
		if profile.DeletedAt != "" {
			deleted = append(deleted, profile.ID)
		}
	}
	return deleted, nil
}

func (d *Daemon) forgetFilesBridgeHandler(conn *bridge.Conn, incoming bridge.NewChannel) {
	d.serveOutpostChannel(conn, incoming, "forgetFiles", func(ctx context.Context, _ *bridgeSession) {
		bridge.AnswerContext(ctx, incoming, func(_ context.Context, request []byte) (any, error) {
			var profiles []string
			if err := json.Unmarshal(request, &profiles); err != nil {
				return nil, err
			}
			err := d.fileCache.Forget(profiles...)
			pausepoint.Done(pausepoint.FilesForgotten, err)
			return nil, err
		})
	})
}
