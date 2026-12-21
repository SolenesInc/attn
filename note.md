attn no longer crashes at random while browser tiles run on Chromium. Chromium asked for, and dropped, a tab's request handler on its own IO thread, and each handler held a page reference whose count only one thread may change. The count went wrong, the page's memory was freed early, and the crash showed up wherever that memory was next used, such as in a script tile.

Handlers now name their page by number and only the main thread looks it up. A new `handler!` macro refuses, at compile time, a CEF handler with a field that threads cannot share.
