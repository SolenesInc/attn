# Copy a seed's or agent's id on the phone

On the phone, you can now hold a link to a seed or an agent and choose **Copy ID**. A tap still opens it. An id that is not a link, such as the one under a seed's title, copies on a tap. A small label says **Seed id copied** or **Session id copied**, and **Couldn’t copy** when the clipboard refuses.

```mermaid
flowchart LR
  link[Link to a seed or agent] -->|tap| open[Opens it]
  link -->|hold| menu[Copy ID, Open seed or Open agent]
  plain[Plain id] -->|tap| copied[Id copied]
  menu -->|Copy ID| copied
```

It works the same in chats, asks and their choices, seeds, notes and comments on them. The prototype is on the left, Android in the middle, iOS on the right:

![Linked text beside the prototype](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ed5aec2870cd622609e05c19b7c0c7a6348e8377f2636aba88f062f9ded94f75.png)

Terminals do it too. A hold on a link offers the menu, and a tap on a bare id copies it, even when the id wraps over two rows. A hold on plain text still selects it, and a tap on the row above or below a link no longer opens that link:

![Terminal on Android](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e3f262bebb7377b0300ba86c6da64331e3574653036922253843f18b02ef05d3.mp4)

An agent's id is copied in its short form, such as `ag-7yd2rk`. Short ids and seed slugs in text are now links as well. The phone asks the home what each one names, and when two seeds or agents share a name, it stays plain text. An older home cannot answer that question, so there only full ids are links.

Terminals write links to seeds and agents as `http://attn.localhost/#seed/…`. The phone now treats those as the same seed or agent and never sends them to the browser.

VoiceOver has not been tried, because the iOS Simulator does not have it. TalkBack was tried on Android.
