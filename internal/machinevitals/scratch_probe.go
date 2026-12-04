package machinevitals

import (
	"context"
	"time"
)

func (s *Sampler) ReadWindow(ctx context.Context, w time.Duration) (Vitals, error) {
	start, err := readCPU()
	if err != nil {
		return Vitals{}, err
	}
	at := time.Now()
	time.Sleep(w)
	end, err := readCPU()
	if err != nil {
		return Vitals{}, err
	}
	v, err := readSystem()
	if err != nil {
		return v, err
	}
	v.Window = time.Since(at)
	if end.total > start.total {
		v.BusyCores = float64(v.Capacity.Cores) * float64(end.busy-start.busy) / float64(end.total-start.total)
	}
	println("ticks", end.total-start.total)
	return v, nil
}
