//go:build darwin && cgo

package main

/*
#include <libproc.h>
#include <mach/mach_time.h>
#include <sys/proc_info.h>
#include <sys/resource.h>

static int attn_usage(int pid, struct rusage_info_v4 *usage, int *threads) {
	struct proc_taskinfo task;
	if (proc_pid_rusage(pid, RUSAGE_INFO_V4, (rusage_info_t *)usage) != 0) {
		return -1;
	}
	if (proc_pidinfo(pid, PROC_PIDTASKINFO, 0, &task, sizeof(task)) != sizeof(task)) {
		return -1;
	}
	*threads = task.pti_threadnum;
	return 0;
}
*/
import "C"

import (
	"fmt"
	"time"
)

var machTick = func() float64 {
	var base C.mach_timebase_info_data_t
	C.mach_timebase_info(&base)
	return float64(base.numer) / float64(base.denom)
}()

func readUsage(pid int) (usage, map[uint64]uint64, error) {
	var info C.struct_rusage_info_v4
	var threads C.int
	if C.attn_usage(C.int(pid), &info, &threads) != 0 {
		return usage{}, nil, fmt.Errorf("no usage for pid %d", pid)
	}
	spent := func(ticks C.uint64_t) time.Duration { return time.Duration(float64(ticks) * machTick) }
	out := usage{
		CPU:       spent(info.ri_user_time + info.ri_system_time),
		ChildCPU:  spent(info.ri_child_user_time + info.ri_child_system_time),
		Resident:  uint64(info.ri_resident_size),
		Peak:      uint64(info.ri_lifetime_max_phys_footprint),
		Private:   uint64(info.ri_phys_footprint),
		Anonymous: uint64(info.ri_phys_footprint),
		Threads:   int(threads),
	}
	return out, map[uint64]uint64{0: uint64(info.ri_pkg_idle_wkups + info.ri_interrupt_wkups)}, nil
}
