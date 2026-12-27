package attndoc

func BlockCanonicalValues(doc Doc) (map[string]string, error) {
	out := map[string]string{}
	var walk func([]Block) error
	walk = func(list []Block) error {
		for _, blk := range list {
			raw, err := blk.MarshalJSON()
			if err != nil {
				return err
			}
			out[blk.ID] = string(raw)
			if len(blk.Kids) > 0 {
				if err := walk(blk.Kids); err != nil {
					return err
				}
			}
		}
		return nil
	}
	if err := walk(doc.Blocks); err != nil {
		return nil, err
	}
	return out, nil
}
