package daemon

import (
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/surface"
	"github.com/victorarias/attn/internal/surface/catalog"
)

// programHello answers a program's hello with the kinds this attn draws, none while surfaces are
// off, so the program falls back for each kind it lacks.
type programHelloReply struct {
	Hello   int      `json:"hello"`
	Version int      `json:"version"`
	Kinds   []string `json:"kinds"`
}

func (d *Daemon) programHello(p *programProcess) {
	reply := programHelloReply{Hello: 1, Version: catalog.Version, Kinds: []string{}}
	if d.on(setting.ModulesEnabled) && d.on(setting.SurfacesEnabled) {
		reply.Kinds = surface.Kinds
	}
	if err := p.say(reply); err != nil {
		p.complain("answering hello: %v", err)
	}
}

type surfaceRefused struct {
	Refused surfaceRefusal `json:"refused"`
}

type surfaceRefusal struct {
	Surface string `json:"surface"`
	surface.Refusal
}

// programSurface applies a program's frame to the surface its module keeps under data: its ops in
// order, or its whole surface. The frame applies at the home as one change, and the program
// hears each op or node it refused.
func (d *Daemon) programSurface(p *programProcess, data string, ops []json.RawMessage, nodes json.RawMessage) {
	var refused []surface.Refusal
	refuse := func(format string, args ...any) {
		refused = append(refused, surface.Refusal{Reason: fmt.Sprintf(format, args...)})
	}
	switch {
	case !d.on(setting.ModulesEnabled) || !d.on(setting.SurfacesEnabled):
		refuse("surfaces are off: the person turns on %s", setting.SurfacesEnabled.Key)
	case (ops == nil) == (nodes == nil):
		refuse("a surface line gives ops or nodes, not both or neither")
	default:
		d.programWrites(p, func(manifest modules.Manifest) {
			if !manifest.Surface(data) {
				refuse("%s has no screen whose surface is %q", manifest.Name, data)
				return
			}
			_, err := d.changeModuleDataWith(p.key.profile, manifest, func(tree modules.Tree) ([]modules.Change, error) {
				held, _ := tree.Get([]string{data, "nodes"})
				s := surface.Load(held)
				if nodes != nil {
					refused = s.Replace(nodes)
				} else {
					refused = s.Apply(ops)
				}
				return s.Changes(data), nil
			})
			if err != nil {
				refuse("%v", err)
			}
		})
	}
	for _, one := range refused {
		p.complain("surface %s: %s", data, one.Reason)
		if err := p.say(surfaceRefused{Refused: surfaceRefusal{Surface: data, Refusal: one}}); err != nil {
			p.complain("telling it of a refused op: %v", err)
			return
		}
	}
}
