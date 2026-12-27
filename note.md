# Going back in a chat can take the files back too

When you go back to an earlier message in a desktop chat, you can now return the folder's files to how they were before that message. Before, only the conversation went back, and what the agent had written stayed on disk.

Going back is still off by default, behind the setting `chat_go_back_enabled`.

If files changed since the message, the card says how many, and that they stay. That is the default, so attn never touches your files unless you say so:

![Files stay](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6a5fbc3e33be0ac9483b7cc63ca79e5adec14334ee3501dad3bbbea536787ed9.png)

Press it, and they go back when you send. Press it again to leave them:

![Files go back](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9c65391e68dfdf1700b3c04c7381f40cd3690d86e8efbae9578a9c07422c44e5.png)

Here the agent had written `parser.py` and changed the README. Sending the new message undid both before the agent started, and the agent wrote `rows.py` instead. **Bring back** returns the messages and the files together. A Codex chat cannot bring turns back, so there the files go back for good, and the tooltip says so:

![Set aside](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ccee30f199890066676639e54676185cca9b04377f06b4ba0740187499aec44f.png)

attn returns files only when no other agent works in the folder. Otherwise the control is off, and its tooltip gives the reason:

![Another agent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6b441f9aa3109f60aa9046e3b4a478ea3304d65425e6ee4ee8f70fb72caa8f10.png)

While the agent still works, the control shows no count, because the files can change until you send. Sending stops the agent first, then returns the files.

The daemon does the work and takes the copies, which landed in 778550ab71. This change is the control in the desktop app. If the connection drops just as attn counts the files, the control says "Files stay" until you choose the message again.
