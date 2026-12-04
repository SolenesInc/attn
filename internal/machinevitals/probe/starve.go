package main

import (
	"context"
	"fmt"
	"os"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/stepclock"
)

const chunk = 256 << 20

func starve(ctx context.Context, folders []string, floorGB, capGB float64, hold time.Duration) {
	s := machinevitals.New(stepclock.Process())
	var held [][]byte
	x := uint64(0x9e3779b97f4a7c15)
	line := func(phase string) machinevitals.Vitals {
		v, err := s.Read(ctx, folders)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		fmt.Printf("%s\t%s\theldGB=%.1f\tbusy=%.2f\tload1=%.2f\tavailGB=%.2f\tpsi_cpu=%s\tpsi_mem=%s\tpsi_io=%s\tlevel=%s\n", time.Now().Format("15:04:05"), phase, float64(len(held)*chunk)/1e9, v.BusyCores, v.Load1, float64(v.MemoryAvailable)/1e9, f(v.Pressure.CPU), f(v.Pressure.Memory), f(v.Pressure.IO), v.Pressure.MemoryLevel)
		return v
	}
	for {
		v := line("alloc")
		starved := float64(v.MemoryAvailable)/1e9 < floorGB || v.Pressure.MemoryLevel == machinevitals.MemoryWarn || v.Pressure.MemoryLevel == machinevitals.MemoryCritical
		if starved || float64((len(held)+1)*chunk)/1e9 > capGB {
			break
		}
		b := make([]byte, chunk)
		for i := 0; i+8 <= len(b); i += 8 {
			x ^= x << 13
			x ^= x >> 7
			x ^= x << 17
			b[i], b[i+1], b[i+2], b[i+3], b[i+4], b[i+5], b[i+6], b[i+7] = byte(x), byte(x>>8), byte(x>>16), byte(x>>24), byte(x>>32), byte(x>>40), byte(x>>48), byte(x>>56)
		}
		held = append(held, b)
	}
	end := time.Now().Add(hold)
	for time.Now().Before(end) {
		for _, b := range held {
			for i := 0; i < len(b); i += 4096 {
				b[i]++
			}
		}
		line("hold")
		time.Sleep(time.Second)
	}
	held = nil
	_ = strings.TrimSpace
}
