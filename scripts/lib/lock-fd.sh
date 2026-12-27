# Locks an open file descriptor, with flock's options: lock_fd 9, or lock_fd 9 -n to fail at once when it is taken.
lock_fd() {
  local fd="$1"
  shift
  if command -v flock >/dev/null; then
    flock "$@" "$fd"
  else
    perl -MFcntl=:flock -e 'open(my $lock, ">&=", shift) or die $!; exit !flock($lock, @ARGV ? LOCK_EX | LOCK_NB : LOCK_EX)' -- "$fd" "$@"
  fi
}
