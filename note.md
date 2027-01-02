At the largest text on a small iPhone, a person can now close an agent, move or stop a running program, and read how many agents wait. Screen readers now say what each row is on iPhone, and TalkBack on Android stays inside an open sheet.

These faults showed up when the phone app ran against real Attnx agents on iOS simulators and an Android emulator.

**Closing an agent.** The question "Close this agent?" was taller than the screen, so both of its answers stood below the edge. Its words now scroll, and the answers stay in place. Left is before, right is after, on an iPhone SE at the largest text:

![Close question before and after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/59acfd81575ed9d2bcb4125352dc059076c2df736d45aeea5a3a51d4d90ffcc7.png)

**Moving or stopping a program.** The card that says what a chat is doing sits above the message box. It used to take all the room, so the buttons of the running program could not be reached. The messages now always keep 178 points, the measured height of those two buttons at the largest text, and the card scrolls in what is left. At normal sizes nothing moves:

![A chat with running programs before and after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f3cfb890174a0aa59c2a07e9338f9803b9e959ee2295785e78eb6388434fb986.png)

**The Queue heading.** The number of waiting agents moves to its own line when it does not fit beside the title:

![Queue heading before and after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8a7d81feea104a5c88406e74e0616ff0da0b24e3b6135eae76738d7be33977aa.png)

**Rows on iPhone.** A list row was a button with no name, and its texts were separate items. Each row is now one button. This is what the accessibility tree says about the same row:

```diff
- button ''
+ button 'Needs approval, Shop copy, needs approval'
```

The header of the list of programs in the background had the same fault. Its Stop buttons remain separate.

**Sheets on Android.** TalkBack read the covered screen before it found the sheet. The app now hides that screen from TalkBack while the agent sheet or the attach sheet is open. The green box is TalkBack's focus. Before, it moved over the queue behind the sheet:

![TalkBack before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ac55795b54100da960ea4546e9de56a950bff4c29e218eec086a589f84305ee7.png)

After, it starts at the sheet's heading and goes through its rows:

![TalkBack after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2d47669de7e31beb3d5405507043986eaaad8e34942ac103076de64b2ced6d77.png)

VoiceOver was not run: a simulator shows the names and roles, not the speech.
