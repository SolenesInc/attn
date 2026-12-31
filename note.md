# Boards open on the phone without a connection, also after the app closed

A board you had open could not be opened again offline: the app dropped it whenever it left the foreground, as when you open Control Center, and showed "Loading…". The phone now remembers the Board and each page that you opened on it, and shows them until the computer sends what is there now.

- What you draw on such a page is kept and sent later, as before. It is checked against the computer's own data first.
- Removing a page now needs the connection, as deleting a board does. Otherwise it could later take strokes that someone made on the computer.
- A page that you never opened on the phone still needs the connection.
- The copies go after seven days without being opened, and when you unpair.
- For the code: module cards take a `ModuleMemory`, which any module whose changes the phone keeps can use.

![The board, offline, after the app was closed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/05c4c05ca17a36e1c8bf403d07f03198a624775445314f2181cbf4a11828e9c6.png)
![The list of boards, offline](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dcdf53688b2c0d297e5cd98bd354605f7adfabbaaa6ea4b205d442ae5c11a679.png)
![On an iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/67c85899bbd89d8ff097b5c4e80c61dc0c581e8034244709c5ccf9adf394dd36.png)

**Tried** on iPad and iPhone simulators with a test attn: reopened after leaving the app and after closing it, drawn on offline, and a page of 2,500 strokes. **Not checked:** Android was not compiled or run. The two fixes from the review are proven by tests only.
