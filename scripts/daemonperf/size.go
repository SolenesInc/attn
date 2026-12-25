package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
)

const mebibyte = 1 << 20

func measureSize(opts options, log *resultLog) error {
	for _, e := range opts.engines {
		s := newSeries(log, "size", "-", e.name)
		info, err := os.Stat(e.attnd)
		if err != nil {
			return err
		}
		s.add("binary as built", "MiB", float64(info.Size())/mebibyte)
		stripped := filepath.Join(opts.work, "stripped-"+e.name)
		if out, err := exec.Command("strip", "-o", stripped, e.attnd).CombinedOutput(); err != nil {
			return fmt.Errorf("strip: %w: %s", err, out)
		}
		if info, err = os.Stat(stripped); err != nil {
			return err
		}
		s.add("binary stripped", "MiB", float64(info.Size())/mebibyte)
		if err := s.save(); err != nil {
			return err
		}
	}
	return nil
}
