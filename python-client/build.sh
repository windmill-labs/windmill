#!/usr/bin/env bash

set -e

(cd wmill && poetry build)

# Build documentation (similar to typescript-client/build_typedoc.sh)
./build_pdoc.sh
