//go:build darwin && cgo

package machinevitals

/*
#include <errno.h>
#include <libproc.h>
#include <mach/mach_time.h>
#include <stdlib.h>
#include <sys/proc_info.h>
#include <sys/sysctl.h>

// attn_kinfo_all lists every process the way ps does. The list can grow between the size query and the read, so it
// asks again when the buffer comes back too small.
static struct kinfo_proc *attn_kinfo_all(int *count) {
	int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_ALL, 0};
	for (int attempt = 0; attempt < 8; attempt++) {
		size_t size = 0;
		if (sysctl(mib, 4, NULL, &size, NULL, 0) != 0) {
			return NULL;
		}
		size += size / 8;
		struct kinfo_proc *procs = malloc(size);
		if (procs == NULL) {
			return NULL;
		}
		if (sysctl(mib, 4, procs, &size, NULL, 0) == 0) {
			*count = (int)(size / sizeof(struct kinfo_proc));
			return procs;
		}
		free(procs);
		if (errno != ENOMEM) {
			return NULL;
		}
	}
	return NULL;
}

static int attn_kinfo(int pid, struct kinfo_proc *proc) {
	int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, pid};
	size_t size = sizeof(*proc);
	if (sysctl(mib, 4, proc, &size, NULL, 0) != 0 || size != sizeof(*proc)) {
		return -1;
	}
	return 0;
}

static int attn_task_all(int pid, struct proc_taskallinfo *info) {
	return proc_pidinfo(pid, PROC_PIDTASKALLINFO, 0, info, sizeof(*info)) == sizeof(*info) ? 0 : -1;
}

static int attn_ticks(int pid, uint64_t *own, uint64_t *ended) {
	struct rusage_info_v1 usage;
	if (proc_pid_rusage(pid, RUSAGE_INFO_V1, (rusage_info_t *)&usage) != 0) {
		return errno;
	}
	*own = usage.ri_user_time + usage.ri_system_time;
	*ended = usage.ri_child_user_time + usage.ri_child_system_time;
	return 0;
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
	"syscall"
	"time"
	"unsafe"
)

// readProcesses lists every process from the kernel's process list. CPU time, resident memory, the long name and the
// command line come from calls macOS answers only for the daemon's own user's processes; another user's process
// shows its short name with no CPU or memory. A process that ended and waits for its parent to collect it still has
// its CPU time, and one that is gone since the list was read is left out.
func readProcesses(users userNames) ([]sample, error) {
	var count C.int
	list := C.attn_kinfo_all(&count)
	if list == nil {
		return nil, fmt.Errorf("sysctl kern.proc.all failed")
	}
	defer C.free(unsafe.Pointer(list))
	procs := unsafe.Slice(list, int(count))
	var numer, denom C.uint
	C.attn_timebase(&numer, &denom)
	argsMax := C.attn_args_max()
	if argsMax <= 0 {
		return nil, fmt.Errorf("sysctl kern.argmax failed")
	}
	args := (*C.char)(C.malloc(C.size_t(argsMax)))
	defer C.free(unsafe.Pointer(args))
	out := make([]sample, 0, len(procs))
	for i := range procs {
		proc := &procs[i]
		pid := proc.kp_proc.p_pid
		if pid <= 0 {
			continue
		}
		s := sample{Process: Process{
			PID:     int(pid),
			Parent:  int(proc.kp_eproc.e_ppid),
			Started: kinfoStarted(proc),
			Name:    C.GoString(&proc.kp_proc.p_comm[0]),
			User:    users.of(uint32(proc.kp_eproc.e_ucred.cr_uid)),
		}}
		s.Command = s.Name
		var own, ended C.uint64_t
		switch syscall.Errno(C.attn_ticks(pid, &own, &ended)) {
		case 0:
		case syscall.ESRCH:
			continue
		default:
			s.Unreadable = true
			out = append(out, s)
			continue
		}
		s.cpu = time.Duration(uint64(own) * uint64(numer) / uint64(denom))
		s.ended = time.Duration(uint64(ended) * uint64(numer) / uint64(denom))
		var all C.struct_proc_taskallinfo
		if C.attn_task_all(pid, &all) != 0 {
			out = append(out, s)
			continue
		}
		s.Memory = uint64(all.ptinfo.pti_resident_size)
		if name := C.GoString(&all.pbsd.pbi_name[0]); name != "" {
			s.Name, s.Command = name, name
		}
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
	var proc C.struct_kinfo_proc
	if C.attn_kinfo(C.int(pid), &proc) != 0 || proc.kp_proc.p_pid != C.pid_t(pid) {
		return time.Time{}, fmt.Errorf("sysctl kern.proc.pid found no process")
	}
	return kinfoStarted(&proc), nil
}

func kinfoStarted(proc *C.struct_kinfo_proc) time.Time {
	start := proc.kp_proc.p_un[:]
	tv := (*C.struct_timeval)(unsafe.Pointer(&start[0]))
	return time.Unix(int64(tv.tv_sec), int64(tv.tv_usec)*int64(time.Microsecond)).UTC()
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
