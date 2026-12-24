#!/bin/sh
# What each script of corpus.jsonl starts with, in both languages.
set -e
umask 022
w() { mkdir -p "$(dirname "$1")"; printf "$2" > "$1"; }
repo() { mkdir -p "$1"; git init -q "$1"; git -C "$1" commit -q --allow-empty -m init; }
old() { find "$@" -exec touch -h -t 202401010000 {} +; }
fixture() {
  git init -q main
  w main/a/text.txt 'one\ntwo\n'
  w main/a/bin.dat '\000\001\377 binary\000'
  w main/a/tool.sh '#!/bin/sh\n'
  chmod 755 main/a/tool.sh
  ln -s text.txt main/a/link
  w main/b/keep.txt 'keep\n'
  w main/web/page.html '<p>\n'
  git -C main add -A
  git -C main commit -q -m init
  git -C main worktree add -q -b feature ../wt
  w wt/a/text.txt 'stashed\n'
  git -C wt stash push -q -m 'kept stash'
}
observe() (
  cd "$1"
  git rev-parse HEAD
  git symbolic-ref -q HEAD || echo detached
  git ls-files --stage -v --sparse
  git status --porcelain=v1 --untracked-files=all
  cat "$(git rev-parse --absolute-git-dir)/info/sparse-checkout" "$(git rev-parse --absolute-git-dir)/config.worktree" 2>/dev/null || true
  find . -name .git -prune -o -print | sort | while IFS= read -r f; do
    printf '%s %s ' "$(ls -ld "$f" 2>/dev/null | cut -c1-10 | sed 's/^l.*/lrwxrwxrwx/')" "$f"
    if [ -L "$f" ]; then readlink "$f"; elif [ -f "$f" ]; then git hash-object --no-filters "./$f"; else echo; fi
  done
)
