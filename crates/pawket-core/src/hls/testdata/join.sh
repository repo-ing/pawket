#!/bin/sh
# Stands in for FFmpeg in the engine's tests: the "joined" file is every
# input's bytes, one input after another.
cat
cat <&2 2>/dev/null
exit 0
