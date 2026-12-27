# A phone no longer crashes on a go-back from an older home

A phone at Home Gateway api 42 that opened a chat on a home at api 41 showed Read on each go-back.
The older home does not know `aside` and answered with the chat's live rows, which hold the go-back's
own row. The app then opened the row inside itself without end and crashed.

Read now shows only where the home is at api 42 or later, as choosing a message and Bring back do.

`offers no going back on a home that would send the words as an ordinary message` failed before the fix
and passes with it.
