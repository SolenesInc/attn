The phone core can now follow a chat of a home on API 34. No screen uses it yet; the phone's chat screen comes next (seed `s-gvctae`).

- Opening a chat costs one watch and one read of the waiting calls. The home sends only its live window. Older pages load when the screen asks for them, so nothing downloads the whole chat.
- After a lost connection the reader resumes at the last batch it applied. After a corrupt batch it starts a new courier once, then stops and says so instead of looping.
- Rows that left the window while their run was still going are read again when the run ends, so a finished turn never keeps a stale half.
- Messages from the phone longer than one Cloud Relay frame now go out in parts, only to homes on API 34 or later.

`fflate` is a new dependency of the phone core, because Hermes has no streaming inflate. The app bundle does not include it until a screen imports the reader.
