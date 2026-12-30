#!/usr/bin/env bash
# Publishes the draft release $TAG once all its assets are attached. See publish-release.yml.
# GH_TOKEN: contents write. RUNS_TOKEN: reads workflow runs. DRY_RUN=true only prints the decision.
set -euo pipefail

REPO="${GITHUB_REPOSITORY:-windmill-labs/windmill}"
ASSET_WORKFLOWS=(docker-image.yml publish_extra.yml publish_windows_worker.yml)
REQUIRED=(windmill-amd64 windmill-ee-amd64 windmill_duckdb_runner windmill-ee.exe windmill_duckdb_runner.exe)
for image in windmill windmill-ee windmill-slim windmill-ee-slim windmill-ee-full windmill-extra; do
  REQUIRED+=("$image.trivy.json" "$image.openvex.json" "$image.cves.txt")
done

if ! [[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "$TAG is not a release tag"
  exit 0
fi

release=$(gh release view "$TAG" -R "$REPO" --json isDraft,assets)
if [ "$(jq -r .isDraft <<<"$release")" != true ]; then
  echo "$TAG is already published"
  exit 0
fi

if [ "${ALLOW_MISSING:-false}" != true ]; then
  for wf in "${ASSET_WORKFLOWS[@]}"; do
    status=$(GH_TOKEN="${RUNS_TOKEN:-$GH_TOKEN}" gh api -X GET "repos/$REPO/actions/workflows/$wf/runs" \
      -f branch="$TAG" -f event=push -f per_page=1 --jq '.workflow_runs[0].status // "not started"')
    if [ "$status" = "not started" ]; then
      echo "::error::$TAG stays a draft: $wf has no run for this tag"
      exit 1
    fi
    if [ "$status" != completed ]; then
      echo "$wf is $status: its completion triggers this again"
      exit 0
    fi
  done
fi

missing=()
for asset in "${REQUIRED[@]}"; do
  jq -e --arg a "$asset" 'any(.assets[]; .name == $a and .state == "uploaded")' <<<"$release" >/dev/null \
    || missing+=("$asset")
done
if [ ${#missing[@]} -gt 0 ]; then
  echo "missing assets: ${missing[*]}"
  if [ "${ALLOW_MISSING:-false}" != true ]; then
    echo "::error::$TAG stays a draft, missing: ${missing[*]}. Re-run the failed jobs, or dispatch publish-release.yml with allow_missing."
    exit 1
  fi
fi

# A release held back for a missing asset must not take "latest" from a newer one.
current=$(gh api "repos/$REPO/releases/latest" --jq .tag_name)
newest=$(printf '%s\n' "$current" "$TAG" | sort -V | tail -1)
latest=$([ "$newest" = "$TAG" ] && echo true || echo false)

echo "publishing $TAG (latest=$latest)"
[ "${DRY_RUN:-false}" = true ] || gh release edit "$TAG" -R "$REPO" --draft=false --latest="$latest"
