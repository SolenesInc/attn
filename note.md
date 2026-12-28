The "last backup" time that attn shows now appears only once the whole backup is finished, including the removal of old copies.

Every six hours the daemon copies its database and chats, then keeps the newest twelve copies. It used to announce the new backup time before it removed the older ones, so anything that looked in the backups folder right after the announcement could still find copies about to go. A test that does this turned main red. The removal now comes first and the announcement last. When the removal fails, the daemon logs it and still announces the backup, as before.
