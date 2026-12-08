Landing 3 of commands-run-block-machine-tell-agent (s-yxpejs): a block's file= carry.

- A shell block in an ask may name `file=<path>`. After its line exits 0, the home reads the file on the block's machine in 1 MiB chunks (new routed `ask_command_file_read`), keeps it as a committed attachment with the new owner kind `ask_run`, and the agent's notice carries its `attn agent attachment` line. A failed line, a missing path, a non-regular file and a file over 64 MiB tell the agent why nothing came.
- Limit receipt: daemon RSS stays flat during a carry (home about +10 MiB, outpost about +2 MiB, for 37 MiB and 60 MiB files, oma to ai-sandbox, 17.5 MiB/s); sha256 matched for every carry.
- A failed carry discards its attachment; restart recovery discards a staged ask_run attachment; no notice is sent while the daemon stops; a FIFO path is refused, not opened.
- Desktop and phone terms name the file. Home gateway adds the optional `HomeGatewayAskCommandBlock.file`.
- Also: C12 test (gh, npm, docker sign-in screens through each report mode, receipts on the tail constants) and the C10 test of an amendment's fixed block.
- Pre-land review: two Sonnet reviewers (daemon; tests/docs/clients); three P1 fixed (staged leak, FIFO hang, false notice on stop), the "run shows once the carry is done" ordering kept on purpose.
