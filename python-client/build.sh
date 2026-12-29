#!/usr/bin/env bash

set -e

if [[ "$OSTYPE" == "darwin"* ]]; then
    sed() {
        gsed "$@"
    }
fi

mkdir openapi || true
# cp  ../backend/windmill-api/openapi.yaml openapi/openapi.yaml

LEGACY_WILDCARD="\$ref: \"..\/..\/openflow.openapi.yaml#\/components\/schemas\""
# We will need to use old syntax of openapi to maintain compatability with previous windmill-api versions.
# If we use new format, many models use another namespace, thus make it not fully compatible with old versions

# Replace everything between markers with legacy wildcard
sed -z "
    s/# -- INLINE START --\n.*# -- INLINE END --\n/$LEGACY_WILDCARD\n/g;
" ../backend/windmill-api/openapi.yaml > openapi/openapi.yaml

npx @redocly/openapi-cli@latest bundle openapi/openapi.yaml > openapi-bundled.yaml

# The dereferenced JSON below cannot express a cycle, so every self-referencing schema
# must be renamed and left with an empty stub under its original name: the refs pointing
# back at it then resolve to the stub. A new recursive schema fails the bundle step with
# "Detected circular reference which can't be converted to JSON" until it is listed here.
sed -z 's/FlowModuleValue:/FlowModuleValue2:/;s/RestartedFrom:/RestartedFrom2:/;s/TriggerFilter:/TriggerFilter2:/' openapi-bundled.yaml > openapi-decycled.yaml

echo "    FlowModuleValue: {}" >> openapi-decycled.yaml
echo "    RestartedFrom: {}" >> openapi-decycled.yaml
echo "    TriggerFilter: {}" >> openapi-decycled.yaml
npx @redocly/openapi-cli@latest bundle openapi-decycled.yaml --ext json -d > openapi-deref.json
# redocly reports a bundling error on stderr but still exits 0, leaving the file empty
[ -s openapi-deref.json ] || { echo "openapi-deref.json is empty: bundling failed" >&2; exit 1; }

sed '$d' .gitignore > .gitignore2
mv .gitignore2 .gitignore

rm -rf windmill-api/ || true
openapi-python-client generate --config $PWD/python-gen.yaml --path openapi-deref.json
echo "" > windmill-api/windmill_api/models/__init__.py 
rm -rf openapi/
rm openapi*

cp LICENSE windmill-api/

sed -i '5 i license = "Apache-2.0"' windmill-api/pyproject.toml

sed -i 's/authors = \[\]/authors = \["Ruben Fiszel <ruben@windmill.dev>"\]/g' windmill-api/pyproject.toml

sed -i 's/^description = .*/description = "Deprecated, use wmill instead. Raw generated client for the Windmill API."/' windmill-api/pyproject.toml
sed -i '/^license = /a classifiers = ["Development Status :: 7 - Inactive"]' windmill-api/pyproject.toml

echo "# Deprecated: use [wmill](https://pypi.org/project/wmill/) instead" >> windmill-api/README.md.tmp
echo "This raw generated client is no longer updated. Published versions stay available, but \
they will not cover API endpoints added later. [wmill](https://pypi.org/project/wmill/) is the \
maintained Python client for Windmill. For what it does not wrap, its \`Windmill\` client has \
\`get\` and \`post\` methods that call the [API](https://app.windmill.dev/openapi.html) directly."\
>> windmill-api/README.md.tmp

echo "" >> windmill-api/README.md.tmp

if [[ "$OSTYPE" == "darwin"* ]]; then
    tail -r windmill-api/README.md | tail -n +14 | tail -r >> windmill-api/README.md.tmp
else
    head -n -13 windmill-api/README.md >> windmill-api/README.md.tmp
fi

mv windmill-api/README.md.tmp windmill-api/README.md

cd windmill-api && poetry build
cd ../wmill && poetry build
cd .. && echo "windmill-api/" >> .gitignore

# Build documentation (similar to typescript-client/build_typedoc.sh)
./build_pdoc.sh 
