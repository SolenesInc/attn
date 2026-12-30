module github.com/victorarias/attn

go 1.27.1

ignore (
	./native/target
	./rust/target
)

require (
	github.com/BurntSushi/toml v1.6.0
	github.com/SolenesInc/go-keyring v0.0.0-20261129194855-8b20b48b74e9
	github.com/buke/quickjs-go v0.7.8
	github.com/creack/pty v1.1.24
	github.com/flynn/noise v1.1.0
	github.com/fsnotify/fsevents v0.2.0
	github.com/fsnotify/fsnotify v1.10.1
	github.com/godbus/dbus/v5 v5.2.2
	github.com/google/uuid v1.6.0
	github.com/klauspost/compress v1.20.1
	github.com/mattn/go-sqlite3 v1.14.50
	github.com/modelcontextprotocol/go-sdk v1.8.0
	github.com/victorarias/brout v0.1.1-0.20261201214115-649044c61301
	github.com/yuin/goldmark v1.8.6
	golang.org/x/crypto v0.58.0
	golang.org/x/mod v0.42.0
	golang.org/x/net v0.61.0
	golang.org/x/sys v0.49.0
	golang.org/x/text v0.44.0
	golang.org/x/tools v0.52.0
	gopkg.in/yaml.v3 v3.0.1
	nhooyr.io/websocket v1.8.17
	pgregory.net/rapid v1.3.0
)

require (
	github.com/google/jsonschema-go v0.4.3 // indirect
	github.com/kr/pretty v0.3.1 // indirect
	github.com/rogpeppe/go-internal v1.14.1 // indirect
	github.com/segmentio/asm v1.1.3 // indirect
	github.com/segmentio/encoding v0.5.4 // indirect
	github.com/yosida95/uritemplate/v3 v3.0.2 // indirect
	golang.org/x/exp/typeparams v0.0.0-20231108232855-2478ac86f678 // indirect
	golang.org/x/oauth2 v0.35.0 // indirect
	golang.org/x/sync v0.25.0 // indirect
	golang.org/x/time v0.15.0 // indirect
	honnef.co/go/tools v0.8.1 // indirect
)

tool (
	github.com/victorarias/attn/scripts/test-history
	honnef.co/go/tools/cmd/staticcheck
)
