package crew

// MaxIconSVGBytes caps a member's SVG: an agent's drawn icon measures a few kilobytes, and the
// roster carries the SVG to every app on each crew change.
const MaxIconSVGBytes = 32 << 10

// IconPNGSide is the side in pixels of the PNG a phone draws: its 15 point mark at 3x.
const IconPNGSide = 48
