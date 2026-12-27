# New chats start again after an update

After an update attn checks the new build of its host program and then removes the old one. The daemon kept the old path for the agents of chats, so from then on no new one started: "start harness host: ... no such file or directory". It happened on ai-sandbox and oma on 26 December.

Each start now asks for the current build and keeps its file until the host is ready. Removing old builds waits for that.

Tests run: a stack test that plays the update, 10 times, and that fails with the old behaviour; a crate test that the old build stays while a host starts on it; all of attn-ptyhost, attn-chats and attn-terminals on Linux. One separate reader found no fault. No full Mac list, as the user decided.
