package claudesdk

// Pinned is the SDK release the port mirrors and the CLI it pairs with; Floor is the oldest CLI attn drives. They
// equal internal/sdkparity/corpus/pin.json, and only the bump writes them.
var (
	Pinned = Pin{SDK: "0.3.356", CLI: "2.1.356"}
	Floor  = "2.1.349"
)

// StateSchema numbers the meaning of an encoded State. It changes only when a field changes meaning, never at a pin
// bump.
const StateSchema = 1

type Pin struct{ SDK, CLI string }
