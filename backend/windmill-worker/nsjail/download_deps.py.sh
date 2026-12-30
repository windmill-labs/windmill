#/bin/sh

INDEX_URL_ARG=$([ -z "$INDEX_URL" ] && echo ""|| echo "--index-url $INDEX_URL" )
EXTRA_INDEX_URL_ARG=""
OLD_IFS="$IFS"
IFS=","
for u in $EXTRA_INDEX_URL; do EXTRA_INDEX_URL_ARG="$EXTRA_INDEX_URL_ARG --extra-index-url $u"; done
IFS="$OLD_IFS"
TRUSTED_HOST_ARG=""
for h in $TRUSTED_HOST; do TRUSTED_HOST_ARG="$TRUSTED_HOST_ARG --trusted-host $h"; done

if [ ! -z "$INDEX_URL" ]
then
      echo "\$INDEX_URL is set to $INDEX_URL"
fi

if [ ! -z "$EXTRA_INDEX_URL" ]
then
      echo "\$EXTRA_INDEX_URL is set to $EXTRA_INDEX_URL"
fi

if [ ! -z "$TRUSTED_HOST" ]
then
      echo "\$TRUSTED_HOST is set to $TRUSTED_HOST"
fi

# Build the argv directly so each value reaches uv as a single argument, quoting
# intact (e.g. PEP 508 markers). The unquoted expansions are worker configuration
# and split into separate arguments on purpose.
set -- /usr/local/bin/uv pip install \
    "$REQ" \
    --target "$TARGET" \
    --no-cache \
    --no-config \
    --no-color \
    --no-deps \
    --link-mode=copy \
    $PY_PATH \
    $INDEX_URL_ARG $EXTRA_INDEX_URL_ARG $TRUSTED_HOST_ARG \
    --system \
    --reinstall \
    --compile-bytecode

echo "$@"
exec "$@"
