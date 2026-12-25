# A note whose typing is not in its file is not converted

A Markdown note can be converted to an attndoc, attn's block document. attn first writes what the user typed to the note's file, then converts that file.

**Problem.** When that write failed, for example because the note was over the size limit, the conversion still went on. It read the old file, reported success, and the last typing was gone.

**Change.** The conversion now checks that the file holds everything in the document (`syncFile` in `internal/daemon/livedoc.go`). If it does not, the conversion is refused with the reason, and the note stays open with its text. The same check now serves the conversions that an agent asks for and the ones from the app.

**Test.** `TestConvertingANoteWhoseTypingCouldNotBeWrittenKeepsTheTyping` converts a note whose write is refused, expects an error, and reads the typing back after reopening. Without the change the conversion succeeds and the test fails.
