Bug 092b3d8, from review-main: with two chats asking one provider, a sign-in finished in the second chat could hand the keyboard to the first chat's composer. The next Return then sent that chat's draft.

- A sign-in now remembers the chat whose dock started it. It hands the keyboard to that chat's composer as the card's control goes (a paste sent, the shell's exit, the end), and only while the keyboard is in that card or the sign-in shell. A keyboard the person moved elsewhere, such as to another chat, stays there.
- Wire tests with two chats cover the paste and shell paths, and the person moving on. The paste and shell tests fail on the old code, and each guard is mutation-checked.
- The plugin guide now says how a run ends when its provider signs out, which the app relies on for any server that declares `accounts` (a verify-harness finding for s-k33f3z's C14).
