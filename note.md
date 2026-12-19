Converting a Notebook or repository `.md` note to an attn doc no longer loses anything. The conversion now happens only when the attn doc reproduces the note byte for byte, front matter included, and is refused while the note has comment threads, pending suggestions or an unreviewed removal. A refused note stays as it was.

Trade-off: a note whose blank lines differ from the exporter's (for example text directly under a heading) is refused too. About 28% of one real Notebook of 4,826 notes is refused, almost all for that reason.
