The Agent SDK parity runs against Anthropic's real API now need no stored key. The GitHub job proves which workflow it is, and Claude Platform gives it a token that lasts at most 10 minutes. A rule in the Claude Console accepts only this workflow on `main`, started by hand. The four IDs in the workflow name that rule and are not secrets.

A run also fails now when a turn ends in an error. Before, a refused sign-in made the reference and the port fail alike, and that could count as a match.

The first real run has not happened yet; it follows this landing.
