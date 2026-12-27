package attndoc

const AttrSyncConflict = "sync_conflict"

func HasSyncConflict(doc Doc) bool {
	return blocksHaveSyncConflict(doc.Blocks)
}

func blocksHaveSyncConflict(blocks []Block) bool {
	for _, b := range blocks {
		if flagged, ok := b.AttrBool(AttrSyncConflict); ok && flagged {
			return true
		}
		if len(b.Kids) > 0 && blocksHaveSyncConflict(b.Kids) {
			return true
		}
	}
	return false
}
