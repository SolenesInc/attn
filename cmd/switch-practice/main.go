// Command switch-practice copies a data folder without its keys and practises on the copy the switch between the Go daemon
// and the Rust one, where a daemon reaches no network, no file outside the copy and no program but attn's own. It prints
// counts and the names of tables, columns and commands, never what they hold.
package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/switchpractice"
)

const usage = `usage:
  switch-practice secrets
      List the tables, columns and files that a copy leaves out
  switch-practice copy [--from <data folder>] [--to <folder>]
      Copy the databases without keys and tokens to a new folder that only you can read
  switch-practice run --go <folder> --rust <folder> [--in <folder>]
      Practise on the copy, with one build's attn and attnd in each folder
  switch-practice delete [--in <folder>]
      Delete the copy and everything that a run left`

func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, "switch-practice:", err)
		os.Exit(1)
	}
}

func run(args []string) error {
	if len(args) == 0 {
		return errors.New(usage)
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return err
	}
	cache, err := os.UserCacheDir()
	if err != nil {
		return err
	}
	private := filepath.Join(cache, "attn-switch-practice")
	flags := flag.NewFlagSet(args[0], flag.ContinueOnError)
	from := flags.String("from", filepath.Join(home, ".attn"), "")
	to := flags.String("to", private, "")
	in := flags.String("in", private, "")
	goes := flags.String("go", "", "")
	rust := flags.String("rust", "", "")
	if err := flags.Parse(args[1:]); err != nil {
		return err
	}
	switch args[0] {
	case "secrets":
		listSecrets()
		return nil
	case "copy":
		return copyFolder(*from, *to)
	case "run":
		if *goes == "" || *rust == "" {
			return errors.New(usage)
		}
		return switchpractice.Run(*in, *goes, *rust)
	case "inside":
		return switchpractice.Inside(os.Stdout)
	case "delete":
		return switchpractice.Delete(*in)
	}
	return errors.New(usage)
}

func listSecrets() {
	for _, s := range switchpractice.Secrets {
		switch {
		case s.Columns != nil:
			fmt.Printf("emptied   %s.%s\n", s.Table, strings.Join(s.Columns, ", "+s.Table+"."))
		case s.Rows != "":
			fmt.Printf("left out  %s, rows where %s\n", s.Table, s.Rows)
		default:
			fmt.Printf("left out  %s, every row\n", s.Table)
		}
	}
	fmt.Println("overwritten in every text and blob: what has the form of a known key")
	fmt.Printf("files copied: %s, and of modules %s. Other files of modules are empty in the copy. Every other file and folder stays out\n",
		strings.Join(append(switchpractice.Databases, switchpractice.Files...), ", "), strings.Join(switchpractice.ModuleFiles, ", "))
}

func copyFolder(from, to string) error {
	copied, err := switchpractice.New(context.Background(), from, to)
	if err != nil {
		return err
	}
	var config struct {
		DBPath string `json:"db_path"`
	}
	raw, err := os.ReadFile(filepath.Join(from, "config.json"))
	if err == nil {
		_ = json.Unmarshal(raw, &config)
	}
	fmt.Printf("copied %d tables, %d rows, %d files of modules\nleft out %d rows and %d values that hold a key, and overwrote %d pasted keys\n",
		copied.Tables, copied.Rows, copied.ModuleFiles, copied.SecretRows, copied.SecretValues, copied.PastedKeys)
	fmt.Printf("config.json sets db_path: %t\n", config.DBPath != "")
	return nil
}
