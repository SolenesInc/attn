//go:build darwin && cgo

package machinevitals

/*
#include <mach/mach.h>
#include <mach/mach_host.h>
#include <stdlib.h>

static int attn_cpu_ticks(unsigned long long *busy, unsigned long long *total) {
	natural_t cpus = 0;
	processor_info_array_t info = NULL;
	mach_msg_type_number_t count = 0;
	mach_port_t host = mach_host_self();
	kern_return_t kr = host_processor_info(host, PROCESSOR_CPU_LOAD_INFO, &cpus, &info, &count);
	mach_port_deallocate(mach_task_self(), host);
	if (kr != KERN_SUCCESS) {
		return -1;
	}
	unsigned long long b = 0, idle = 0;
	processor_cpu_load_info_t load = (processor_cpu_load_info_t)info;
	for (natural_t i = 0; i < cpus; i++) {
		b += load[i].cpu_ticks[CPU_STATE_USER] + load[i].cpu_ticks[CPU_STATE_SYSTEM] + load[i].cpu_ticks[CPU_STATE_NICE];
		idle += load[i].cpu_ticks[CPU_STATE_IDLE];
	}
	vm_deallocate(mach_task_self(), (vm_address_t)info, (vm_size_t)count * sizeof(integer_t));
	*busy = b;
	*total = b + idle;
	return 0;
}

static int attn_memory_available(unsigned long long *available) {
	vm_statistics64_data_t vm;
	mach_msg_type_number_t count = HOST_VM_INFO64_COUNT;
	mach_port_t host = mach_host_self();
	kern_return_t kr = host_statistics64(host, HOST_VM_INFO64, (host_info64_t)&vm, &count);
	vm_size_t page = 0;
	host_page_size(host, &page);
	mach_port_deallocate(mach_task_self(), host);
	if (kr != KERN_SUCCESS || page == 0) {
		return -1;
	}
	*available = ((unsigned long long)vm.free_count + vm.inactive_count) * page;
	return 0;
}

static int attn_load1(double *load) {
	return getloadavg(load, 1) == 1 ? 0 : -1;
}
*/
import "C"

import (
	"fmt"

	"golang.org/x/sys/unix"
)

func (thisMachine) cpu() (cpuTicks, error) {
	var busy, total C.ulonglong
	if C.attn_cpu_ticks(&busy, &total) != 0 {
		return cpuTicks{}, fmt.Errorf("host_statistics HOST_CPU_LOAD_INFO failed")
	}
	return cpuTicks{busy: uint64(busy), total: uint64(total)}, nil
}

func (thisMachine) system() (Vitals, error) {
	var v Vitals
	cores, err := unix.SysctlUint32("hw.logicalcpu")
	if err != nil {
		return v, fmt.Errorf("sysctl hw.logicalcpu: %w", err)
	}
	v.Capacity.Cores = int(cores)
	if v.Capacity.Memory, err = unix.SysctlUint64("hw.memsize"); err != nil {
		return v, fmt.Errorf("sysctl hw.memsize: %w", err)
	}
	var available C.ulonglong
	if C.attn_memory_available(&available) != 0 {
		return v, fmt.Errorf("host_statistics64 HOST_VM_INFO64 failed")
	}
	v.MemoryAvailable = uint64(available)
	var load C.double
	if C.attn_load1(&load) != 0 {
		return v, fmt.Errorf("getloadavg failed")
	}
	v.Load1 = float64(load)
	level, err := unix.SysctlUint32("kern.memorystatus_vm_pressure_level")
	if err != nil {
		return v, fmt.Errorf("sysctl kern.memorystatus_vm_pressure_level: %w", err)
	}
	v.Pressure.MemoryLevel = memoryLevel(level)
	return v, nil
}

// memoryLevel names the kernel's levels: 1 normal, 2 warn, 4 critical (sys/kern_memorystatus.h).
func memoryLevel(level uint32) MemoryLevel {
	switch {
	case level >= 4:
		return MemoryCritical
	case level >= 2:
		return MemoryWarn
	default:
		return MemoryNormal
	}
}
