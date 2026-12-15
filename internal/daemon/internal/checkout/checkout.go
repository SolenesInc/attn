package checkout

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
)

type state uint8

const (
	failed state = iota
	missing
	notDirectory
	present
)

type Verdict struct {
	state      state
	inspection protocol.CheckoutInspection
	err        error
}

func Decide(inspection protocol.CheckoutInspection, err error) Verdict {
	switch {
	case err != nil:
		return Verdict{state: failed, inspection: inspection, err: err}
	case !inspection.Exists:
		return Verdict{state: missing, inspection: inspection}
	case !inspection.IsDirectory:
		return Verdict{state: notDirectory, inspection: inspection}
	}
	return Verdict{state: present, inspection: inspection}
}

func (v Verdict) Present() bool { return v.state == present }

func (v Verdict) Missing() bool { return v.state == missing }

func (v Verdict) Err() error { return v.err }

func (v Verdict) Inspection() protocol.CheckoutInspection { return v.inspection }

func (v Verdict) Require() (protocol.CheckoutInspection, error) {
	switch v.state {
	case present:
		return v.inspection, nil
	case missing:
		return v.inspection, fmt.Errorf("delegation directory %s does not exist", v.inspection.Cwd)
	case notDirectory:
		return v.inspection, fmt.Errorf("delegation directory is not a directory: %s", v.inspection.Cwd)
	}
	if v.err == nil {
		return v.inspection, errors.New("delegation directory was not inspected")
	}
	return v.inspection, fmt.Errorf("delegation directory: %w", v.err)
}

func Local(path string) Verdict {
	inspection := protocol.CheckoutInspection{Cwd: path}
	info, err := os.Stat(path)
	switch {
	case os.IsNotExist(err):
		return Decide(inspection, nil)
	case err != nil:
		return Decide(inspection, err)
	}
	inspection.Exists, inspection.IsDirectory = true, info.IsDir()
	return Decide(inspection, nil)
}

type Target struct {
	Machine        string
	Cwd            string
	Refs           []string
	WorktreeBranch *string
	WorktreePath   *string
	Directories    []string
}

func (t Target) message() protocol.CheckoutInspectMessage {
	return protocol.CheckoutInspectMessage{
		Cmd: protocol.CmdCheckoutInspect, Host: t.Machine, Cwd: t.Cwd, Refs: t.Refs,
		WorktreeBranch: t.WorktreeBranch, WorktreePath: t.WorktreePath, Directories: t.Directories,
	}
}

type Inspector func(context.Context, protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error)

type Resolver struct {
	inspect Inspector
	present Inspector
}

func NewResolver(inspect, present Inspector) *Resolver {
	return &Resolver{inspect: inspect, present: present}
}

func (r *Resolver) Inspect(ctx context.Context, target Target) Verdict {
	return Decide(r.inspect(ctx, target.message()))
}

type Admission struct {
	subject    string
	machine    string
	directory  string
	inspection protocol.CheckoutInspection
}

func (r *Resolver) Admit(ctx context.Context, subject string, target Target) (Admission, error) {
	return admit(subject, target.Machine, func() Verdict { return r.Inspect(ctx, target) })
}

func (r *Resolver) AdmitPresent(ctx context.Context, subject, machine, cwd string) (Admission, error) {
	return admit(subject, machine, func() Verdict {
		return Decide(r.present(ctx, Target{Machine: machine, Cwd: cwd}.message()))
	})
}

func AdmitRecorded(subject, machine, directory string) (Admission, error) {
	return admit(subject, machine, func() Verdict {
		return Verdict{state: present, inspection: protocol.CheckoutInspection{Cwd: directory}}
	})
}

func admit(subject, machine string, decide func() Verdict) (Admission, error) {
	if subject == "" {
		return Admission{}, errors.New("admit a directory for no start")
	}
	inspection, err := decide().Require()
	if err != nil {
		return Admission{}, err
	}
	return Admission{subject: subject, machine: machine, directory: inspection.Cwd, inspection: inspection}, nil
}

func (a Admission) Directory(subject, machine string) (string, error) {
	switch {
	case a.subject == "":
		return "", errors.New("no directory was admitted for this start")
	case a.subject != subject:
		return "", fmt.Errorf("directory %s was admitted to start %s, not %s", a.directory, a.subject, subject)
	case a.machine != machine:
		return "", fmt.Errorf("directory %s was admitted on machine %q, not %q", a.directory, a.machine, machine)
	}
	return a.directory, nil
}

func (a Admission) Inspection() protocol.CheckoutInspection { return a.inspection }

type Ready struct {
	directory  string
	unverified bool
}

func ChatDirectory(cwd string) Ready {
	return Ready{directory: cwd, unverified: true}
}

func WithReady(cwd string, use func(Ready) error) error {
	cwd = strings.TrimSpace(cwd)
	if cwd == "" {
		return errors.New("launch names no directory to start in")
	}
	info, err := os.Stat(cwd)
	switch {
	case os.IsNotExist(err):
		return fmt.Errorf("launch directory %s is unavailable; the worktree sweep may have removed it before launch", cwd)
	case err != nil:
		return fmt.Errorf("launch directory %s: %w", cwd, err)
	case !info.IsDir():
		return fmt.Errorf("launch directory is not a directory: %s", cwd)
	}
	return use(Ready{directory: cwd})
}

func (d Ready) Path() (string, error) {
	if d.directory == "" && !d.unverified {
		return "", errors.New("no directory was verified for this start")
	}
	return d.directory, nil
}
