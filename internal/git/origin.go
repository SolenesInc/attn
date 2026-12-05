package git

import "context"

func (c *Client) RepositoryOrigin(ctx context.Context, repository string) string {
	remote, err := c.Output(ctx, OpMetadata, repository, "remote", "get-url", "origin")
	if err != nil {
		return ""
	}
	id, _ := ParseRemote(string(remote))
	return id.String()
}
