//go:build darwin && cgo

package machinevitals

/*
#include <errno.h>
#include <libproc.h>
#include <mach/mach_time.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc_info.h>
#include <sys/sysctl.h>

static int attn_pids(int *pids, int bytes) {
	return proc_listallpids(pids, bytes);
}

static int attn_task_all(int pid, struct proc_taskallinfo *info) {
	return proc_pidinfo(pid, PROC_PIDTASKALLINFO, 0, info, sizeof(*info)) == sizeof(*info) ? 0 : -1;
}

static int attn_bsd(int pid, struct proc_bsdinfo *info) {
	return proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, info, sizeof(*info)) == sizeof(*info) ? 0 : -1;
}

static int attn_args_max(void) {
	int mib[2] = {CTL_KERN, KERN_ARGMAX};
	int max = 0;
	size_t size = sizeof(max);
	return sysctl(mib, 2, &max, &size, NULL, 0) == 0 ? max : -1;
}

static long attn_args(int pid, char *buf, size_t size) {
	int mib[3] = {CTL_KERN, KERN_PROCARGS2, pid};
	return sysctl(mib, 3, buf, &size, NULL, 0) == 0 ? (long)size : -1;
}

static void attn_timebase(unsigned int *numer, unsigned int *denom) {
	mach_timebase_info_data_t info;
	mach_timebase_info(&info);
	*numer = info.numer;
	*denom = info.denom;
}
*/
import "C"

import (
	"bytes"
	"fmt"
	"strings"
	"time"
	"unsafe"
)

func readProcesses() ([]sample, error) {
	count := C.attn_pids(nil, 0)
	if count <= 0 {
		return nil, fmt.Errorf("proc_listallpids failed")
	}
	pids := make([]C.int, int(count)+64)
	count = C.attn_pids(&pids[0], C.int(len(pids)*int(unsafe.Sizeof(pids[0]))))
	if count <= 0 {
		return nil, fmt.Errorf("proc_listallpids failed")
	}
	pids = pids[:min(int(count), len(pids))]
	var numer, denom C.uint
	C.attn_timebase(&numer, &denom)
	argsMax := C.attn_args_max()
	if argsMax <= 0 {
		return nil, fmt.Errorf("sysctl kern.argmax failed")
	}
	args := (*C.char)(C.malloc(C.size_t(argsMax)))
	defer C.free(unsafe.Pointer(args))
	users := userNames{}
	out := make([]sample, 0, len(pids))
	for _, pid := range pids {
		if pid <= 0 {
			continue
		}
		var s sample
		var all C.struct_proc_taskallinfo
		bsd := &all.pbsd
		if C.attn_task_all(pid, &all) == 0 {
			ticks := uint64(all.ptinfo.pti_total_user) + uint64(all.ptinfo.pti_total_system)
			s.cpu = time.Duration(ticks * uint64(numer) / uint64(denom))
			s.Memory = uint64(all.ptinfo.pti_resident_size)
		} else if C.attn_bsd(pid, bsd) != 0 {
			continue
		}
		s.PID, s.Parent = int(pid), int(bsd.pbi_ppid)
		s.Started = bsdStarted(bsd)
		s.Name = C.GoString(&bsd.pbi_name[0])
		if s.Name == "" {
			s.Name = C.GoString(&bsd.pbi_comm[0])
		}
		s.User = users.of(uint32(bsd.pbi_uid))
		s.Command = s.Name
		if n := C.attn_args(pid, args, C.size_t(argsMax)); n > 0 {
			if command := commandLine(C.GoBytes(unsafe.Pointer(args), C.int(n))); command != "" {
				s.Command = command
			}
		}
		out = append(out, s)
	}
	return out, nil
}

func startedAt(pid int) (time.Time, error) {
	var bsd C.struct_proc_bsdinfo
	if C.attn_bsd(C.int(pid), &bsd) != 0 {
		return time.Time{}, fmt.Errorf("proc_pidinfo PROC_PIDTBSDINFO failed")
	}
	return bsdStarted(&bsd), nil
}

func bsdStarted(bsd *C.struct_proc_bsdinfo) time.Time {
	return time.Unix(int64(bsd.pbi_start_tvsec), int64(bsd.pbi_start_tvusec)*int64(time.Microsecond)).UTC()
}

// commandLine reads KERN_PROCARGS2: argc as an int, the executable's path, padding NULs, then argc arguments.
func commandLine(raw []byte) string {
	if len(raw) < 4 {
		return ""
	}
	argc := int(*(*C.int)(unsafe.Pointer(&raw[0])))
	rest := raw[4:]
	end := bytes.IndexByte(rest, 0)
	if end < 0 {
		return ""
	}
	rest = bytes.TrimLeft(rest[end:], "\x00")
	argv := make([]string, 0, argc)
	for len(argv) < argc && len(rest) > 0 {
		arg, after, _ := bytes.Cut(rest, []byte{0})
		argv = append(argv, string(arg))
		rest = after
	}
	return strings.Join(argv, " ")
}
