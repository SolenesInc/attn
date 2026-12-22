package harness

import "net/url"

const (
	mapPlacement = "map"
	mapAtLaunch  = "launch"
)

func (t AgentTools) MapAtLaunch() (served AgentTools, launchMap string) {
	endpoint, err := url.Parse(t.URL)
	if err != nil || t.Instructions == "" {
		return t, ""
	}
	query := endpoint.Query()
	query.Set(mapPlacement, mapAtLaunch)
	endpoint.RawQuery = query.Encode()
	served = t
	served.URL, served.Instructions = endpoint.String(), ""
	return served, t.Instructions
}

func LaunchCarriesMap(query url.Values) bool { return query.Get(mapPlacement) == mapAtLaunch }
