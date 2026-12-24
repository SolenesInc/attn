The Rust daemon no longer waits for ever on a language server that has ended. A program that such a server started could stay alive and hold its output open, and a question about the code then got no answer. On a Mac this happened when attn killed a server at the moment it was starting another program. It also made attn's Rust tests stand for half an hour on Mac runners.

attn now ends what a server started when the server ends. When such a program has made itself independent, attn stops waiting for it after 5 seconds. The Rust code that runs one-off agent tasks and Claude now shares the same way to end a program with all it started.

This is in the Rust daemon, which no app or release has yet.
