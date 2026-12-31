#!/bin/bash
set -euo pipefail
script_dirpath="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root_dirpath="$(cd "${script_dirpath}/.." && pwd)"

export WM_IMAGE="ghcr.io/windmill-labs/windmill-ee"

# The newest release before this commit whose image is published. version.txt cannot tell: merging a
# release PR bumps it well before that release's image is built.
previous_published_version() {
  local tag
  for tag in $(git -C "${root_dirpath}" tag --merged HEAD --no-contains HEAD --sort=-v:refname --list 'v[0-9]*' | sed 5q); do
    if docker manifest inspect "${WM_IMAGE}:${tag#v}" > /dev/null; then
      echo "${tag#v}"
      return
    fi
  done
  echo "No published image of ${WM_IMAGE} among the last releases" >&2
  return 1
}

WM_VERSION="${WM_VERSION:-$(previous_published_version)}"
export WM_VERSION
# WM_VERSION="1.228.1"
export WM_VERSION_DEV="dev"
# WM_VERSION_DEV="1.229.0"
