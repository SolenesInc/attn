//go:build darwin && cgo

package machinevitals

/*
#include <errno.h>
#include <libproc.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc_info.h>
#include <unistd.h>

static pid_t *attn_own_pids(int *count) {
	for (int attempt = 0; attempt < 8; attempt++) {
		int size = proc_listpids(PROC_UID_ONLY, getuid(), NULL, 0);
		if (size <= 0) {
			return NULL;
		}
		size += size / 8;
		pid_t *pids = malloc(size);
		if (pids == NULL) {
			return NULL;
		}
		int got = proc_listpids(PROC_UID_ONLY, getuid(), pids, size);
		if (got > 0 && got < size) {
			*count = got / (int)sizeof(pid_t);
			return pids;
		}
		free(pids);
		if (got <= 0) {
			return NULL;
		}
	}
	return NULL;
}

static int attn_cwd(int pid, char *buf, size_t size) {
	struct proc_vnodepathinfo info;
	if (proc_pidinfo(pid, PROC_PIDVNODEPATHINFO, 0, &info, sizeof(info)) != sizeof(info)) {
		return -1;
	}
	strlcpy(buf, info.pvi_cdir.vip_path, size);
	return 0;
}

static struct proc_fdinfo *attn_fds(int pid, int *count) {
	int size = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, NULL, 0);
	if (size <= 0) {
		return NULL;
	}
	size += 16 * (int)sizeof(struct proc_fdinfo);
	struct proc_fdinfo *fds = malloc(size);
	if (fds == NULL) {
		return NULL;
	}
	int got = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, fds, size);
	if (got <= 0) {
		free(fds);
		return NULL;
	}
	*count = got / (int)sizeof(struct proc_fdinfo);
	return fds;
}

static int attn_fd_path(int pid, struct proc_fdinfo *fd, char *buf, size_t size) {
	if (fd->proc_fdtype != PROX_FDTYPE_VNODE) {
		return -1;
	}
	struct vnode_fdinfowithpath info;
	if (proc_pidfdinfo(pid, fd->proc_fd, PROC_PIDFDVNODEPATHINFO, &info, sizeof(info)) != sizeof(info)) {
		return -1;
	}
	strlcpy(buf, info.pvip.vip_path, size);
	return 0;
}
*/
import "C"

import (
	"fmt"
	"unsafe"
)

func readProcessPaths() ([]ProcessPaths, error) {
	var count C.int
	list := C.attn_own_pids(&count)
	if list == nil {
		return nil, fmt.Errorf("proc_listpids failed")
	}
	defer C.free(unsafe.Pointer(list))
	buf := (*C.char)(C.malloc(C.PROC_PIDPATHINFO_MAXSIZE))
	defer C.free(unsafe.Pointer(buf))
	var out []ProcessPaths
	for _, pid := range unsafe.Slice(list, int(count)) {
		if pid <= 0 {
			continue
		}
		entry := ProcessPaths{PID: int(pid)}
		if C.proc_name(C.int(pid), unsafe.Pointer(buf), C.PROC_PIDPATHINFO_MAXSIZE) > 0 {
			entry.Name = C.GoString(buf)
		}
		if C.attn_cwd(C.int(pid), buf, C.PROC_PIDPATHINFO_MAXSIZE) == 0 {
			entry.Paths = append(entry.Paths, C.GoString(buf))
		}
		var fdCount C.int
		if fds := C.attn_fds(C.int(pid), &fdCount); fds != nil {
			all := unsafe.Slice(fds, int(fdCount))
			for i := range all {
				if C.attn_fd_path(C.int(pid), &all[i], buf, C.PROC_PIDPATHINFO_MAXSIZE) == 0 {
					entry.Paths = append(entry.Paths, C.GoString(buf))
				}
			}
			C.free(unsafe.Pointer(fds))
		}
		out = append(out, entry)
	}
	return out, nil
}
