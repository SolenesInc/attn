# A chat keeps the prompt you have not sent

Type in a chat, close attn, open it again: your prompt is still there, with its formatting, pictures and files. It also survives a crash. In this clip the app is killed right after the last words, before the daemon has them, and then started again:

![The app is killed while a prompt with bold text, a picture and a file is in the composer, and the prompt is back after the relaunch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c880f078f45e3452e7e60e348a7a6a714069d96a8992bca8da96219954223f5f.gif)

Until now a chat's composer lived only in the app's memory.

## How it works

Every change goes to a file in the app's data folder first. What is in that file is what goes to the daemon, 0.4 seconds after you stop typing, and pasted pictures upload from the copy beside it. When the daemon has everything, the file goes away.

```mermaid
flowchart LR
  M[Composer] -->|every change| F[(File in the app's data folder)]
  F -->|after a pause, a reconnect or a launch| D[(Daemon)]
  D -.->|has all of it: remove the file| F
  D -->|shows in| O[Other apps on the profile]
```

There is one path for typing, a lost connection, a crash and a relaunch, so nothing special has to happen when the app quits.

- An upload that a lost connection or a quit cut starts again. Before, losing the connection dropped the picture from your message.
- A message you sent that still waited for its upload or for the daemon when attn closed comes back to the composer. attn does not send it by itself after a launch.
- If the draft changed on another device while this app was away, you see both texts.
- A chat popped out to its own window takes its composer along, and brings it back.
- Closing a chat removes its draft.

The writes do not wait for the physical disk, so a power cut can still lose the last moments. Waiting took up to 22 ms on each change, against 0.03 ms without.

Drafts of asks, terminal annotations, quick captures and the phone's chat prompt move to this same mechanism next (seed `s-thzk6e`).
