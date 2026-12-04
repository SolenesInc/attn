package main

import (
	"context"
	"flag"
	"fmt"
	"os"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/stepclock"
)

func main() {
	mode := flag.String("mode", "watch", "watch | window")
	load := flag.Int("load", 0, "goroutines spinning")
	every := flag.Duration("every", time.Second, "watch interval")
	runs := flag.Int("runs", 20, "cold reads per window")
	folders := flag.String("folders", "", "comma-separated folders for disks")
	floorGB := flag.Float64("floor", 0.5, "starve: stop allocating when available memory is below this many GB")
	capGB := flag.Float64("cap", 64, "starve: never hold more than this many GB")
	hold := flag.Duration("hold", 20*time.Second, "starve: how long to hold once starved")
	flag.Parse()
	for range *load {
		go func() {
			x := 0
			for {
				x++
			}
		}()
	}
	runtime.Gosched()
	time.Sleep(time.Second)
	ctx := context.Background()
	fs := strings.Split(*folders, ",")
	switch *mode {
	case "window":
		for _, w := range []time.Duration{50, 100, 250, 500, 1000} {
			w *= time.Millisecond
			var got []float64
			for range *runs {
				s := machinevitals.New(stepclock.Process())
				v, err := s.ReadWindow(ctx, w)
				if err != nil {
					panic(err)
				}
				got = append(got, v.BusyCores)
			}
			slices.Sort(got)
			mean := 0.0
			for _, g := range got {
				mean += g
			}
			mean /= float64(len(got))
			fmt.Printf("window=%v runs=%d mean=%.2f min=%.2f p10=%.2f p90=%.2f max=%.2f\n", w, len(got), mean, got[0], got[len(got)/10], got[len(got)*9/10], got[len(got)-1])
		}
	case "starve":
		starve(ctx, fs, *floorGB, *capGB, *hold)
	case "watch":
		s := machinevitals.New(stepclock.Process())
		fmt.Println("time\tbusy\tcores\tload1\tavailGB\tmemGB\tpsi_cpu\tpsi_mem\tpsi_io\tlevel\tdisks")
		for {
			v, err := s.Read(ctx, fs)
			if err != nil {
				fmt.Fprintln(os.Stderr, err)
				os.Exit(1)
			}
			var d []string
			for _, disk := range v.Disks {
				d = append(d, disk.Path+"="+strconv.FormatFloat(float64(disk.Free)/1e9, 'f', 1, 64)+"GB")
			}
			fmt.Printf("%s\t%.2f\t%d\t%.2f\t%.2f\t%.1f\t%s\t%s\t%s\t%s\t%s\n", time.Now().Format("15:04:05"), v.BusyCores, v.Capacity.Cores, v.Load1, float64(v.MemoryAvailable)/1e9, float64(v.Capacity.Memory)/1e9, f(v.Pressure.CPU), f(v.Pressure.Memory), f(v.Pressure.IO), v.Pressure.MemoryLevel, strings.Join(d, ","))
			time.Sleep(*every)
		}
	}
}

func f(p *float64) string {
	if p == nil {
		return "-"
	}
	return strconv.FormatFloat(*p, 'f', 2, 64)
}
