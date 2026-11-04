#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
xcrun swiftc -O -framework AppKit -framework ApplicationServices \
  "$root/ObserveQQ.swift" -o "$root/observe-qq"
