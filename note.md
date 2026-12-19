Converting an edited Markdown file back to an attn doc (experimental, `attn_docs_enabled`) no longer drops the saved layout without saying so. It refuses, leaves the .md alone and says what to change, when a plain import would lose page width, table widths or toggles, or when the edit would flatten a toggle or columns nested inside another block. Folded toggles now stay folded.

The trade-off: some edits that used to "succeed" are now refused. Renaming the file converts it as a plain note.
