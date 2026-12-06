#!/bin/sh
while true; do
  echo "depth $(cat "$(dirname "$0")/depth.txt")"
  sleep 5
done
