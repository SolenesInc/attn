package courier

import (
	"bytes"
	"compress/flate"
	"io"
)

// A deflate stream refers back at most this far into what it inflated.
const inflateWindow = 32 << 10

var finalBlock = []byte{0x01, 0x00, 0x00, 0xff, 0xff}

type Inflater struct {
	window []byte
}

func (in *Inflater) Inflate(deflated []byte, fresh bool) ([]byte, error) {
	if fresh {
		in.window = in.window[:0]
	}
	load, err := io.ReadAll(flate.NewReaderDict(io.MultiReader(bytes.NewReader(deflated), bytes.NewReader(finalBlock)), in.window))
	if err != nil {
		return nil, err
	}
	in.window = append(in.window, load...)
	if over := len(in.window) - inflateWindow; over > 0 {
		in.window = append(in.window[:0], in.window[over:]...)
	}
	return load, nil
}

func Inflate(p []byte) ([]byte, error) {
	return io.ReadAll(flate.NewReader(bytes.NewReader(p)))
}
