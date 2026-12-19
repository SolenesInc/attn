package portdriver

import (
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
)

func errorsCallbacks(o *claudesdk.Options, cb sdkparity.Callbacks, d *driver) {
	if !cb.Stderr {
		return
	}
	o.Stderr = func(data string) {
		d.record(&d.out.Callbacks, claudesdk.Record[any]{{Key: "callback", Value: "stderr"}, {Key: "input", Value: data}})
	}
}
