package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"net"
	"os"
	"syscall"
)

// requests reads the daemon's lines and the files that came with them, in order.
type requests struct {
	control *net.UnixConn
	unread  []byte
	files   []*os.File
}

func (r *requests) next() (request, error) {
	for {
		if line, rest, whole := bytes.Cut(r.unread, []byte("\n")); whole {
			var req request
			err := json.Unmarshal(line, &req)
			r.unread = rest
			return req, err
		}
		if err := r.read(); err != nil {
			return request{}, err
		}
	}
}

func (r *requests) read() error {
	data := make([]byte, 64<<10)
	rights := make([]byte, 1<<10)
	n, rightsLen, _, _, err := r.control.ReadMsgUnix(data, rights)
	if err != nil {
		return err
	}
	if n == 0 {
		return errors.New("the daemon is gone")
	}
	r.unread = append(r.unread, data[:n]...)
	messages, err := syscall.ParseSocketControlMessage(rights[:rightsLen])
	if err != nil {
		return err
	}
	for _, message := range messages {
		fds, err := syscall.ParseUnixRights(&message)
		if err != nil {
			return err
		}
		for _, fd := range fds {
			syscall.CloseOnExec(fd)
			r.files = append(r.files, os.NewFile(uintptr(fd), "handed over"))
		}
	}
	return nil
}

func (r *requests) takeFile() (*os.File, error) {
	if len(r.files) == 0 {
		return nil, errors.New("the message came without its file")
	}
	file := r.files[0]
	r.files = r.files[1:]
	return file, nil
}
