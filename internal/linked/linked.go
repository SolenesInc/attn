//go:build (darwin && arm64) || (linux && amd64) || (linux && arm64)

package linked

/*
#cgo linux LDFLAGS: -lgcc_s -lutil -lrt -lpthread -lm -ldl
#include <stddef.h>
#include <stdint.h>
typedef struct { uint8_t *ptr; size_t len; } attn_linked_buf;
#include <stdbool.h>
typedef attn_linked_buf (*attn_linked_fn)(const uint8_t *in, size_t len);
void attn_linked_free(attn_linked_buf buf);
static attn_linked_buf attn_linked_call(attn_linked_fn fn, const uint8_t *in, size_t len) { return fn(in, len); }
typedef struct { size_t len; bool panicked; } attn_linked_filled;
typedef attn_linked_filled (*attn_linked_fill_fn)(uintptr_t state, const uint8_t *in, size_t len, uint8_t *out, size_t cap);
static attn_linked_filled attn_linked_fill(attn_linked_fill_fn fn, uintptr_t state, const uint8_t *in, size_t len, uint8_t *out, size_t cap) { return fn(state, in, len, out, cap); }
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

func Fill(fn unsafe.Pointer, state uintptr, in, out []byte) (int, error) {
	filled := C.attn_linked_fill(C.attn_linked_fill_fn(fn), C.uintptr_t(state), (*C.uint8_t)(unsafe.SliceData(in)), C.size_t(len(in)), (*C.uint8_t)(unsafe.SliceData(out)), C.size_t(len(out)))
	n := int(filled.len)
	if filled.panicked {
		return 0, errors.New("Rust panicked in a linked call: " + string(out[:n]))
	}
	return n, nil
}

func AppendUint64(b []byte, v uint64) []byte {
	return binary.LittleEndian.AppendUint64(b, v)
}

func AppendBytes(b []byte, v []byte) []byte {
	return append(AppendUint32(b, len(v)), v...)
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

func (r *Reader) Len() int { return len(r.rest) }

func (r *Reader) Uint8() byte {
	v := r.rest[0]
	r.rest = r.rest[1:]
	return v
}

func (r *Reader) Uint64() uint64 {
	v := binary.LittleEndian.Uint64(r.rest)
	r.rest = r.rest[8:]
	return v
}

func (r *Reader) Bytes() []byte {
	n := r.Uint32()
	b := r.rest[:n:n]
	r.rest = r.rest[n:]
	return b
}

func (r *Reader) String() string {
	n := r.Uint32()
	s := string(r.rest[:n])
	r.rest = r.rest[n:]
	return s
}
