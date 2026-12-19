package portdriver

import (
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
)

// callbackFamilies give Options the callbacks a scenario answers, each family from its own file.
var callbackFamilies = []func(*claudesdk.Options, sdkparity.Callbacks, *driver){
	permissionsCallbacks, hooksCallbacks, mcpCallbacks, errorsCallbacks,
}
