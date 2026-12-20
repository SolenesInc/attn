//go:build (darwin && arm64) || (linux && amd64) || (linux && arm64)

package linked

/*
#cgo linux LDFLAGS: -lgcc_s -lutil -lrt -lpthread -lm -ldl
#include <stddef.h>
#include <stdint.h>
typedef struct { uint8_t *ptr; size_t len; } attn_linked_buf;
typedef attn_linked_buf (*attn_linked_fn)(const uint8_t *in, size_t len);
void attn_linked_free(attn_linked_buf buf);
attn_linked_buf attn_linked_echo(const uint8_t *in, size_t len);
static attn_linked_buf attn_linked_call(attn_linked_fn fn, const uint8_t *in, size_t len) { return fn(in, len); }
*/
import "C"

import (
	"encoding/binary"
	"unsafe"
)

const (
	answered = 0
	panicked = 1
)

func Call(fn unsafe.Pointer, in []byte) []byte {
	buf := C.attn_linked_call(C.attn_linked_fn(fn), (*C.uint8_t)(unsafe.SliceData(in)), C.size_t(len(in)))
	out := C.GoBytes(unsafe.Pointer(buf.ptr), C.int(buf.len))
	C.attn_linked_free(buf)
	if out[0] == panicked {
		panic("Rust panicked in a linked call: " + readString(out[1:]))
	}
	return out[1:]
}

func Echo(text string) string {
	return readString(echoFrame(appendString(nil, text)))
}

func echoFrame(in []byte) []byte {
	return Call(C.attn_linked_echo, in)
}

func appendString(b []byte, s string) []byte {
	return append(binary.LittleEndian.AppendUint32(b, uint32(len(s))), s...)
}

func readString(b []byte) string {
	return string(b[4 : 4+binary.LittleEndian.Uint32(b)])
}
