C48: the user said "i paste but nothing appears in the input box", and agy's sign-in through the card failed again with invalid_grant "Bad Request", while the same agy with the same Copy to Clipboard code signed in on its own.

Cause: the chat tiles are memoized on chat::reads, which counts the accounts' revision but not the card's paste field. Rune's memo rule: a memoized field's TextEdit must be in the memo's version. Once the keyboard left the field and came back, a paste or typed text reached state but the field kept drawing the old, empty value. People pasted again, and Continue sent the code twice: on the old code, two pastes send "code-1code-1" (receipt from a scratch wire test), which Google refuses.

- The paste field bumps the accounts' revision on every change, as the composer bumps the chats' revision.
- New wire test: after the keyboard leaves the field and comes back, a paste shows in the field and Return sends it once. It fails on the old code with the field showing "".
