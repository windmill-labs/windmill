#!/bin/sh
# bin: claude@0.3.358
#
# Installed as /usr/bin/claude in the images, which do not hold Claude Code itself. The line above
# is the version it runs, as one of the npm package @anthropic-ai/claude-agent-sdk. Workers read
# that line too, to install the binary before a script that names this command (binaries.rs).

version=$(sed -n 's/^# bin: claude@//p' "$0")
case $(uname -m) in
    aarch64 | arm64) arch=arm64 ;;
    *) arch=x64 ;;
esac
package=claude-agent-sdk-linux-$arch
# As named by Binary::cache_entry, for programs that start this without WM_CLAUDE_PATH
hash=$(printf %s "@anthropic-ai/$package@$version" | sha256sum | cut -c1-12)

for bin in "$WM_CLAUDE_PATH" \
    "/tmp/windmill/cache/binaries/claude-$version-$hash/node_modules/package/claude" \
    /usr/local/windmill-bin/claude-"$version"/claude; do
    [ -x "$bin" ] && exec "$bin" "$@"
done

# The worker did not see that this job needs it, for instance because only a script it imports does.
dir=/tmp/claude-code-$(id -u)-$version
if [ ! -x "$dir/claude" ]; then
    echo "Downloading Claude Code. Add 'bin: claude@$version' to the script's first comments to have the worker keep it." >&2
    if ! { tmp=$(mktemp -d /tmp/claude-code.XXXXXX) &&
        curl -fsSL --retry 2 -o "$tmp/package.tgz" "https://registry.npmjs.org/@anthropic-ai/$package/-/$package-$version.tgz" &&
        tar -xzf "$tmp/package.tgz" -C "$tmp" package/claude &&
        mkdir -p -m 700 "$dir" &&
        mv "$tmp/package/claude" "$dir/claude"; }; then
        rm -rf "$tmp"
        echo "Could not download Claude Code, which Windmill's images no longer include. On a worker that cannot reach registry.npmjs.org, see https://www.windmill.dev/docs/core_concepts/ai_sandbox#workers-without-internet-access" >&2
        exit 127
    fi
    rm -rf "$tmp"
fi
exec "$dir/claude" "$@"
