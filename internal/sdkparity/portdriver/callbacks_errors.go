package portdriver

import (
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
)

// errorsCallbacks gives Options a stderr callback that records each chunk, as the reference's driver does.
func errorsCallbacks(o *claudesdk.Options, cb sdkparity.Callbacks, d *driver) {
	if !cb.Stderr {
		return
	}
	o.Stderr = func(data string) {
		d.record(&d.out.Callbacks, claudesdk.Record[any]{{Key: "callback", Value: "stderr"}, {Key: "input", Value: data}})
	}
}
