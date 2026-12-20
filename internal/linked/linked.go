//go:build (darwin && arm64) || (linux && amd64) || (linux && arm64)

package linked

/*
#cgo linux LDFLAGS: -lgcc_s -lutil -lrt -lpthread -lm -ldl
#include <stddef.h>
#include <stdint.h>
typedef struct { uint8_t *ptr; size_t len; } attn_linked_buf;
typedef attn_linked_buf (*attn_linked_fn)(const uint8_t *in, size_t len);
void attn_linked_free(attn_linked_buf buf);
static attn_linked_buf attn_linked_call(attn_linked_fn fn, const uint8_t *in, size_t len) { return fn(in, len); }
*/
import "C"

import (
	"encoding/binary"
	"errors"
	"unsafe"
)

const (
	answered = 0
	panicked = 1
)

func Call(fn unsafe.Pointer, in []byte) ([]byte, error) {
	buf := C.attn_linked_call(C.attn_linked_fn(fn), (*C.uint8_t)(unsafe.SliceData(in)), C.size_t(len(in)))
	out := C.GoBytes(unsafe.Pointer(buf.ptr), C.int(buf.len))
	C.attn_linked_free(buf)
	if out[0] == panicked {
		return nil, errors.New("Rust panicked in a linked call: " + NewReader(out[1:]).String())
	}
	return out[1:], nil
}

func AppendUint32(b []byte, v int) []byte {
	return binary.LittleEndian.AppendUint32(b, uint32(v))
}

func AppendString(b []byte, s string) []byte {
	return append(AppendUint32(b, len(s)), s...)
}

type Reader struct{ rest []byte }

func NewReader(b []byte) *Reader { return &Reader{rest: b} }

func (r *Reader) Uint32() int {
	v := binary.LittleEndian.Uint32(r.rest)
	r.rest = r.rest[4:]
	return int(v)
}

func (r *Reader) String() string {
	n := r.Uint32()
	s := string(r.rest[:n])
	r.rest = r.rest[n:]
	return s
}
