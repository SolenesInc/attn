A module screen no longer stays half loaded on a busy machine.

A screen that has used up its share of the drawing time keeps its last drawing for that frame, while its lists go on placing items. When the last items landed in such a frame, nothing asked for another draw, so switching to the Sessions module could leave "No more agents", no role chips or a missing row until something else moved. The screen now draws again at its next turn. An idle screen still draws nothing.

With 9b3d7ddf18, which draws a head again when a list it counted moves, the Sessions module showed the same as attn's own sidebar on every switch we compared. The second commit adds tests for that change.
