ARG DEBIAN_IMAGE=debian:trixie-slim
ARG RUST_IMAGE=rust:1.97-slim-trixie
# NOTE: If changing, also change go version in workspace dependencies template at WorkspaceDependenciesEditor.svelte
ARG GO_VERSION=1.27.4

# crane is built from source rather than downloaded: its release binaries are built with whatever
# Go was current at release time, so their stdlib lags behind the Go the image installs.
FROM golang:${GO_VERSION}-trixie AS crane
ARG CRANE_VERSION=v0.22.1
RUN CGO_ENABLED=0 GOBIN=/out go install -trimpath -ldflags="-s -w" \
    "github.com/google/go-containerregistry/cmd/crane@${CRANE_VERSION}"

FROM debian:trixie-slim AS nsjail

WORKDIR /nsjail

RUN apt-get -y update \
    && apt-get install -y \
    bison=2:3.8.* \
    flex=2.6.* \
    g++=4:14.2.* \
    gcc=4:14.2.* \
    git=1:2.47.* \
    libprotobuf-dev=3.21.* \
    libnl-route-3-dev=3.7.* \
    make=4.4.* \
    pkg-config=1.8.* \
    protobuf-compiler=3.21.*

COPY docker/nsjail-patches/ /nsjail-patches/
RUN git clone -b master --single-branch https://github.com/google/nsjail.git . && git checkout dccf911fd2659e7b08ce9507c25b2b38ec2c5800 \
    && git apply /nsjail-patches/*.patch
RUN make

FROM ${RUST_IMAGE} AS rust_base

RUN apt-get update && apt-get install -y git libssl-dev pkg-config npm mold clang

RUN apt-get -y update \
    && apt-get install -y \
    curl nodejs

RUN rustup component add rustfmt

RUN CARGO_NET_GIT_FETCH_WITH_CLI=true cargo install cargo-chef --version 0.1.68
RUN cargo install sccache --version ^0.8
ENV RUSTC_WRAPPER=sccache SCCACHE_DIR=/backend/sccache

WORKDIR /windmill

ENV SQLX_OFFLINE=true
# ENV CARGO_INCREMENTAL=1

FROM rust_base AS windmill_duckdb_ffi_internal_builder

WORKDIR /windmill-duckdb-ffi-internal

RUN apt-get update && apt-get install -y clang=1:19.0* libclang-dev=1:19.0* cmake=3.31.* && \
    apt-get clean && \
    rm -rf /var/lib/apt/lists/*

COPY ./backend/windmill-duckdb-ffi-internal .

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=$SCCACHE_DIR,sharing=locked \
    cargo build --release -p windmill_duckdb_ffi_internal

# Its layer, made like binary_layer below: the runner changes far less often than the binary, so
# the image takes it below the binary with pinned times and an upgrade reuses it.
FROM windmill_duckdb_ffi_internal_builder AS duckdb_runner_layer
ARG APP=/usr/src/app
RUN mkdir -p /layer${APP} \
    && cp /windmill-duckdb-ffi-internal/target/release/windmill_duckdb_runner /layer${APP}/windmill_duckdb_runner \
    && chmod 755 /layer${APP}/windmill_duckdb_runner \
    && find /layer -exec touch -h -d @1767225600 {} +

FROM node:24-alpine as frontend

# install dependencies
WORKDIR /frontend
COPY ./frontend/package.json ./frontend/package-lock.json ./frontend/.npmrc ./
COPY ./frontend/scripts/ ./scripts/
RUN npm ci

# Copy all local files into the image.
COPY frontend .
RUN mkdir /backend
COPY /backend/windmill-api/openapi.yaml /backend/windmill-api/openapi.yaml
COPY /backend/oauth_connect.json /backend/oauth_connect.json
COPY /openflow.openapi.yaml /openflow.openapi.yaml
COPY /backend/windmill-api/build_openapi.sh /backend/windmill-api/build_openapi.sh
COPY /system_prompts/auto-generated /system_prompts/auto-generated
# The flow chat imports the chat SDK's source (svelte.config.js alias `windmill-chat`).
COPY /chat-sdk/src /chat-sdk/src
# Shared with the CLI (svelte.config.js alias `windmill-utils-internal`).
COPY /cli/windmill-utils-internal/src /cli/windmill-utils-internal/src

RUN cd /backend/windmill-api && . ./build_openapi.sh
COPY /backend/parsers/windmill-parser-wasm/pkg/ /backend/parsers/windmill-parser-wasm/pkg/
COPY /typescript-client/docs/ /frontend/static/tsdocs/
COPY /python-client/docs/ /frontend/static/pydocs/

RUN npm run generate-backend-client
ENV NODE_OPTIONS "--max-old-space-size=8192"
# Must be declared for the build-arg to reach the bundle. See frontend/svelte.config.js.
ARG WM_BUILD_VERSION=""
# Read more about macro in docker/dev.nu
# -- MACRO-SPREAD-WASM-PARSER-DEV-ONLY -- #
RUN npm run build


FROM rust_base AS planner

COPY ./openflow.openapi.yaml /openflow.openapi.yaml
COPY ./backend ./

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=$SCCACHE_DIR,sharing=locked \
    CARGO_NET_GIT_FETCH_WITH_CLI=true cargo chef prepare --recipe-path recipe.json

FROM rust_base AS builder
ARG features=""

# --icf=all folds byte-identical functions: generic instances get compiled again in each crate and
# codegen unit that uses them, and folding the identical copies takes about 30 MB off the binary.
# Release-only because folding slows the link. RUSTFLAGS replaces the rustflags in
# backend/.cargo/config.toml, so mold is named again here; cook and build must see the same value.
ENV RUSTFLAGS="-C link-arg=-fuse-ld=mold -C link-arg=-Wl,--icf=all"

COPY --from=planner /windmill/recipe.json recipe.json

RUN apt-get update && apt-get install -y libxml2-dev=2.12.* libxmlsec1-dev=1.2.* libkrb5-dev libsasl2-dev libcurl4-openssl-dev clang=1:19.0* libclang-dev=1:19.0* cmake=3.31.* && \
    apt-get clean && \
    rm -rf /var/lib/apt/lists/*

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=$SCCACHE_DIR,sharing=locked \
    CARGO_NET_GIT_FETCH_WITH_CLI=true RUST_BACKTRACE=1 cargo chef cook --release --features "$features" --recipe-path recipe.json

COPY ./openflow.openapi.yaml /openflow.openapi.yaml
COPY ./backend ./

RUN mkdir -p /frontend

COPY --from=frontend /frontend/build /frontend/build
COPY --from=frontend /backend/windmill-api/openapi-deref.yaml ./windmill-api/openapi-deref.yaml
COPY .git/ .git/

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=$SCCACHE_DIR,sharing=locked \
    CARGO_NET_GIT_FETCH_WITH_CLI=true cargo build --release --features "$features"

# Split debug info into a separate file, then strip the binary.
# The .debug file can be extracted as a CI artifact for production debugging.
# The debuglink allows gdb to auto-discover the debug file when placed next to the binary.
RUN objcopy --only-keep-debug /windmill/target/release/windmill /windmill/target/release/windmill.debug \
    && strip /windmill/target/release/windmill \
    && objcopy --add-gnu-debuglink=/windmill/target/release/windmill.debug /windmill/target/release/windmill

# Standalone stage for extracting the .debug file without including it in the final image.
# Build with: docker build --target debuginfo --output type=local,dest=./out .
FROM scratch AS debuginfo
COPY --from=builder /windmill/target/release/windmill.debug /windmill.debug

# The frontend build, for the release job to upload to S3. The binary embeds it, so
# the image does not carry a second copy.
# Build with: docker build --target frontend_export --output type=local,dest=./out .
FROM scratch AS frontend_export
COPY --from=frontend /frontend/build /

# The binary's layer, built so its bytes depend on the binary alone: docker/DockerfileSlim and
# docker/DockerfileSlimEe build the same layer with the same commands, so a node running both
# images downloads it once. COPY stamps the directories it creates with the build's time, so the
# tree is made here with pinned times and copied in from /. Keep all three copies identical.
FROM builder AS binary_layer
ARG APP=/usr/src/app
RUN mkdir -p /layer${APP} \
    && cp /windmill/target/release/windmill /layer${APP}/windmill \
    && chmod 755 /layer${APP}/windmill \
    && find /layer -exec touch -h -d @1767225600 {} +

FROM ${DEBIAN_IMAGE} AS runtime

ARG TARGETPLATFORM
ARG POWERSHELL_VERSION=7.5.13
ARG KUBECTL_VERSION=1.37.2
ARG HELM_VERSION=3.22.1
ARG GO_VERSION
# Pinned to the patch: an unpinned install is cached by the image build and stops picking up
# security releases.
ARG NODE_VERSION=24.22.3
ARG APP=/usr/src/app
ARG WITH_POWERSHELL=true
ARG WITH_KUBECTL=true
ARG WITH_HELM=true
ARG WITH_GIT=true
ARG features=""

# Instances keep the Python version they were initialized with, so both are preinstalled:
# LATEST_STABLE_PY is what instances initialized before the version was raised are on
# (PyVAlias::default() in the backend), NEW_INSTANCE_PY the one new instances start on
# (PyVAlias::NEW_INSTANCE). When raising the latter, keep installing every earlier value.
ARG LATEST_STABLE_PY=3.12
ARG NEW_INSTANCE_PY=3.13
ENV UV_PYTHON_INSTALL_DIR=/tmp/windmill/cache/py_runtime
ENV UV_PYTHON_PREFERENCE=only-managed

RUN mkdir -p /usr/local/uv
ENV UV_TOOL_BIN_DIR=/usr/local/bin
ENV UV_TOOL_DIR=/usr/local/uv

ENV PATH /usr/local/bin:/root/.local/bin:/tmp/.local/bin:$PATH

# The build cache keeps the apt layer while the base image digest and this line are unchanged, so
# Debian security updates are not picked up by later builds. Bump to force a fresh apt-get upgrade;
# bump it in docker/DockerfileSlim and docker/DockerfileSlimEe too.
ARG APT_REFRESH=2
RUN echo "apt refresh ${APT_REFRESH}" \
    && apt-get update \
    && apt-get upgrade -y \
    && apt-get install -y --no-install-recommends netbase tzdata ca-certificates wget curl jq unzip build-essential unixodbc xmlsec1 tini gnupg libargon2-1 \
    && if echo "$features" | grep -q "ee"; then apt-get install -y --no-install-recommends libsasl2-modules-gssapi-mit krb5-user; fi \
    && apt-get clean \
    && rm -rf /var/lib/apt/lists/*

# Install latest PostgreSQL client (pg_dump) from official PostgreSQL apt repository
RUN curl -fsSL https://www.postgresql.org/media/keys/ACCC4CF8.asc | gpg --dearmor -o /usr/share/keyrings/postgresql-archive-keyring.gpg \
    && echo "deb [signed-by=/usr/share/keyrings/postgresql-archive-keyring.gpg] https://apt.postgresql.org/pub/repos/apt $(. /etc/os-release; echo "$VERSION_CODENAME")-pgdg main" > /etc/apt/sources.list.d/pgdg.list \
    && apt-get update \
    && apt-get install -y --no-install-recommends postgresql-client \
    && apt-get clean \
    && rm -rf /var/lib/apt/lists/*

RUN if [ "$WITH_GIT" = "true" ]; then \
    apt-get update  -y \
    && apt-get install -y --no-install-recommends git openssh-client less \
    && apt-get clean \
    && rm -rf /var/lib/apt/lists/*; \
    else echo 'Building the image without git'; fi;

# PowerShell ships as a tarball: the upstream .deb depends on libicu<=74 which no longer exists in trixie
RUN if [ "$WITH_POWERSHELL" = "true" ]; then \
    case "$TARGETPLATFORM" in \
    "linux/amd64") pwsh_arch=x64 ;; \
    "linux/arm64") pwsh_arch=arm64 ;; \
    *) pwsh_arch="" ;; \
    esac; \
    if [ -n "$pwsh_arch" ]; then apt-get update -y && apt install libicu76 -y && wget -O powershell.tar.gz "https://github.com/PowerShell/PowerShell/releases/download/v${POWERSHELL_VERSION}/powershell-${POWERSHELL_VERSION}-linux-${pwsh_arch}.tar.gz" && apt-get clean \
    && rm -rf /var/lib/apt/lists/* && \
    mkdir -p /opt/microsoft/powershell/7 && \
    tar zxf powershell.tar.gz -C /opt/microsoft/powershell/7 && \
    chmod +x /opt/microsoft/powershell/7/pwsh && \
    ln -s /opt/microsoft/powershell/7/pwsh /usr/bin/pwsh && \
    rm powershell.tar.gz; \
    else echo 'Could not install pwshell, not on amd64 or arm64'; fi;  \
    else echo 'Building the image without powershell'; fi

RUN if [ "$WITH_HELM" = "true" ]; then \
    arch="$(dpkg --print-architecture)"; arch="${arch##*-}"; \
    wget -O /tmp/helm.tar.gz "https://get.helm.sh/helm-v${HELM_VERSION}-linux-$arch.tar.gz" && \
    tar -zxf /tmp/helm.tar.gz -C /tmp && \
    mv /tmp/linux-$arch/helm /usr/local/bin/helm && \
    chmod +x /usr/local/bin/helm && \
    rm -rf /tmp/helm.tar.gz /tmp/linux-$arch; \
    else echo 'Building the image without helm'; fi

RUN if [ "$WITH_KUBECTL" = "true" ]; then \
    arch="$(dpkg --print-architecture)"; arch="${arch##*-}"; \
    curl -fL -o /tmp/kubectl "https://dl.k8s.io/release/v${KUBECTL_VERSION}/bin/linux/$arch/kubectl" && \
    install -o root -g root -m 0755 /tmp/kubectl /usr/local/bin/kubectl && \
    rm /tmp/kubectl; \
    else echo 'Building the image without kubectl'; fi

# The official bundle, not Debian's awscli: that package lags upstream by years and pulls in
# python3-* libraries (urllib3, cryptography, ...) that nothing else in the image uses. Bumping the
# version means updating both checksums (the zips are signed by the AWS CLI key, FB5DB77F...4672475C).
ARG WITH_AWSCLI=true
ARG AWSCLI_VERSION=2.39.1
ARG AWSCLI_SHA256_X86_64=5b6c10e0a8ccdcf30c84bd643fea511f103d257a4787a7cef878691d63169804
ARG AWSCLI_SHA256_AARCH64=5adf0b5052843e542b55a846d49ba2a2b3f3fb4960f35c11df9ac7c395cffaaf
RUN if [ "$WITH_AWSCLI" = "true" ]; then \
    case "$(dpkg --print-architecture)" in \
    amd64) aws_arch=x86_64; aws_sha="$AWSCLI_SHA256_X86_64" ;; \
    arm64) aws_arch=aarch64; aws_sha="$AWSCLI_SHA256_AARCH64" ;; \
    *) echo >&2 "error: unsupported arch for awscli"; exit 1 ;; \
    esac; \
    curl -fsSL -o /tmp/awscli.zip "https://awscli.amazonaws.com/awscli-exe-linux-${aws_arch}-${AWSCLI_VERSION}.zip" \
    && echo "${aws_sha}  /tmp/awscli.zip" | sha256sum -c - \
    && unzip -q /tmp/awscli.zip -d /tmp/awscli \
    && /tmp/awscli/aws/install --bin-dir /usr/local/bin --install-dir /usr/local/aws-cli \
    && rm -rf /tmp/awscli /tmp/awscli.zip; \
    else echo 'Building the image without awscli'; fi


RUN set -eux; \
    arch="$(dpkg --print-architecture)"; arch="${arch##*-}"; \
    case "$arch" in \
    "amd64") \
    targz="go${GO_VERSION}.linux-amd64.tar.gz"; \
    ;; \
    "arm64") \
    targz="go${GO_VERSION}.linux-arm64.tar.gz"; \
    ;; \
    "armhf") \
    targz="go${GO_VERSION}.linux-armv6l.tar.gz"; \
    ;; \
    *) echo >&2 "error: unsupported architecture '$arch' (likely packaging update needed)"; exit 1 ;; \
    esac; \
    wget "https://golang.org/dl/$targz" -nv && tar -C /usr/local -xzf "$targz" && rm "$targz";

ENV PATH="${PATH}:/usr/local/go/bin"
ENV GO_PATH=/usr/local/go/bin/go

# Install UV
RUN curl --proto '=https' --tlsv1.2 -LsSf https://github.com/astral-sh/uv/releases/download/0.13.8/uv-installer.sh | sh && mv /root/.local/bin/uv /usr/local/bin/uv

# --compile-bytecode precompiles the stdlib to .pyc so jobs don't recompile it on every run
# under the read-only nsjail runtime mount (uv >= 0.9.25).
# Any UID must be able to write the runtimes, and the chmod has to run in the layer that
# installs them: a chmod in a later layer stores a second copy of every file it touches.
RUN UV_CACHE_DIR=/tmp/uv-build-cache uv python install 3.11 $LATEST_STABLE_PY $NEW_INSTANCE_PY --compile-bytecode \
    && rm -rf /tmp/uv-build-cache \
    && chmod -R a+rw /tmp/windmill/cache

# The setup script runs apt-get update: the package lists it fetches are removed in the same layer.
# /usr/include/node (67 MB) is never read: this node build has use_prefix_to_find_headers off, so
# node-gyp downloads the headers matching its version instead of using the packaged ones.
RUN curl -sL https://deb.nodesource.com/setup_${NODE_VERSION%%.*}.x | bash - \
    && apt-get install -y --no-install-recommends curl procps nodejs=${NODE_VERSION}-1nodesource1 \
    && apt-get clean \
    && rm -rf /var/lib/apt/lists/* /usr/include/node

# The npm bundled with nodejs is replaced by a pinned one: it is what `//npm` scripts install with
# (NPM_PATH=/usr/bin/npm). npm 12 skips dependency install scripts not covered by an allowScripts
# policy (package.json or .npmrc).
RUN npm install -g npm@12.2.1 && npm cache clean --force
# npm 12.2.1 bundles undici 6.29.0 (node-gyp's), below the 6.29.1 fix for its TLS and DoS
# advisories. undici 6 has no dependencies, so the package is swapped in place. Drop this once an
# npm release bundles undici >= 6.29.1.
RUN d="$(npm root -g)/npm/node_modules/undici" \
    && grep -q '"version": "6.29.0"' "$d/package.json" \
    && rm -rf "$d" && mkdir "$d" \
    && curl -fsSL https://registry.npmjs.org/undici/-/undici-6.29.1.tgz | tar -xz -C "$d" --strip-components=1

# go build is slower the first time it is ran, so we prewarm it in the build
# This mirrors Windmill's Go wrapper structure: main.go imports inner package, uses encoding/json, os, fmt
RUN export GOCACHE=/tmp/windmill/cache/go && \
    mkdir -p /tmp/gobuildwarm/inner && \
    cd /tmp/gobuildwarm && \
    go mod init mymod && \
    printf 'package main\nimport (\n\t"encoding/json"\n\t"os"\n\t"fmt"\n\t"mymod/inner"\n)\nfunc main() {\n\tdat, _ := os.ReadFile("args.json")\n\tvar req inner.Req\n\tjson.Unmarshal(dat, &req)\n\tres, _ := inner.Run(req)\n\tres_json, _ := json.Marshal(res)\n\tfmt.Println(string(res_json))\n}' > main.go && \
    printf 'package inner\ntype Req struct {\n\tX int `json:"x"`\n}\nfunc Run(req Req) (interface{}, error) {\n\treturn main(req.X)\n}\nfunc main(x int) (interface{}, error) {\n\treturn x, nil\n}' > inner/inner.go && \
    go build -x . && \
    rm -rf /tmp/gobuildwarm && \
    chmod -R a+rw /tmp/windmill/cache/go && \
    mkdir -p -m 777 /tmp/windmill/cache/uv /tmp/windmill/cache/rustup /tmp/windmill/cache/cargo

# Runtime cache locations
ENV UV_CACHE_DIR=/tmp/windmill/cache/uv
ENV UV_PYTHON_INSTALL_DIR=/tmp/windmill/cache/py_runtime
ENV GOCACHE=/tmp/windmill/cache/go

ENV TZ=Etc/UTC

COPY --from=oven/bun:1.5.0 /usr/local/bin/bun /usr/bin/bun

# Stands in for Claude Code, which it runs from the worker's cache or downloads
COPY --chmod=755 docker/claude.sh /usr/bin/claude

# add the docker client to call docker from a worker if enabled
COPY --from=docker:29-dind /usr/local/bin/docker /usr/local/bin/

ENV RUSTUP_HOME="/tmp/windmill/cache/rustup"
ENV CARGO_HOME="/tmp/windmill/cache/cargo"
ENV LD_LIBRARY_PATH="."

# nsjail runtime deps and binary
RUN apt-get update && apt-get install -y --no-install-recommends libprotobuf32t64 libnl-route-3-200 libnl-3-200 \
    && apt-get clean && rm -rf /var/lib/apt/lists/*
COPY --from=nsjail /nsjail/nsjail /bin/nsjail

# crane: pulls + flattens images for the sandboxed container runtime (`# sandbox <image>`).
# Single static binary — no daemon/store/root needed. See docs/docker-v2-runtime.md.
COPY --from=crane /out/crane /usr/local/bin/crane

# The hub pre-cache, made in its own stage so the image can take it below the binary: its bytes
# stay the same while the cached scripts do, so an upgrade reuses the layer. COPY applies the
# copied directories' modes and times, so the modes are taken from this image (/tmp keeps 1777)
# and the times are pinned. The resource types change more often, so they get their own layer.
FROM runtime AS hub_cache
ARG APP=/usr/src/app
COPY --from=binary_layer /layer/ /
COPY ./frontend/src/lib/hubPaths.json /hubPaths.json
# Type declarations, source maps and readmes are never read when a script runs (bun bundles it
# first), and are a fifth of the pre-cached packages.
RUN ${APP}/windmill cache /hubPaths.json \
    && find /tmp/windmill/cache_nomount/bun -type f \( -name '*.d.ts' -o -name '*.d.mts' -o -name '*.d.cts' -o -name '*.map' -o -name '*.md' \) -delete \
    && ${APP}/windmill cache-rt \
    && mkdir -p /scripts/tmp/windmill/cache /scripts/tmp/windmill/cache_nomount /rt/tmp/windmill/cache \
    && mv /tmp/windmill/cache/hub /tmp/windmill/cache/bun /scripts/tmp/windmill/cache/ \
    && mv /tmp/windmill/cache_nomount/bun /scripts/tmp/windmill/cache_nomount/ \
    && mv /tmp/windmill/cache/hub_rt /rt/tmp/windmill/cache/ \
    && for d in /tmp /tmp/windmill /tmp/windmill/cache /tmp/windmill/cache_nomount; do \
         chmod --reference=$d /scripts$d; \
         if [ -d /rt$d ]; then chmod --reference=$d /rt$d; fi; \
       done \
    && find /scripts /rt -exec touch -h -d @1767225600 {} +

# windmill-cli in two layers: its dependencies only change when the CLI's do, so the image takes
# them below the binary with pinned times, and the package itself, new every release, goes on top.
# The install is unpinned: the binary's mount makes it rerun every build, or the build cache would
# freeze the CLI's version. The download cache is left out: the installed files are its hardlinks.
FROM runtime AS cli_install
RUN --mount=type=bind,from=binary_layer,source=/layer,target=/cache-bust \
    BUN_INSTALL_CACHE_DIR=/tmp/bun-install-cache bun install -g windmill-cli \
    && rm -rf /tmp/bun-install-cache \
    && G=/root/.bun/install/global \
    && mkdir -p /deps$G/node_modules /cli$G/node_modules /cli/root/.bun \
    && mv $G/node_modules/windmill-cli /cli$G/node_modules/ \
    && mv $G/package.json $G/bun.lock /cli$G/ \
    && mv /root/.bun/bin /cli/root/.bun/ \
    && find $G/node_modules -mindepth 1 -maxdepth 1 -exec mv -t /deps$G/node_modules/ {} + \
    && for d in /root /root/.bun /root/.bun/install $G $G/node_modules; do \
         chmod --reference=$d /deps$d; chmod --reference=$d /cli$d; \
       done \
    && find /deps /cli -exec touch -h -d @1767225600 {} +

FROM runtime
ARG APP=/usr/src/app

# DuckDB jobs run in this binary, which the worker looks for next to its own.
COPY --from=duckdb_runner_layer /layer/ /
COPY --from=hub_cache /scripts/ /
COPY --from=hub_cache /rt/ /
COPY --from=cli_install /deps/ /

# Layers that change every release go last, so the ones above stay cached and an upgrade
# downloads only these.
COPY --from=binary_layer /layer/ /
COPY --from=cli_install /cli/ /

WORKDIR ${APP}

RUN ln -s ${APP}/windmill /usr/local/bin/windmill \
    && ln -s $(bun pm bin -g)/wmill /usr/bin/wmill

# Create a non-root user 'windmill' with UID and GID 1000
RUN addgroup --gid 1000 windmill && \
    adduser --disabled-password --gecos "" --uid 1000 --gid 1000 windmill

# /tmp/.cache may be created by earlier build steps with 755; chmod ensures any UID can write
RUN mkdir -p -m 777 /tmp/windmill/logs /tmp/windmill/search /tmp/.cache && chmod 777 /tmp/.cache

# Make directories world-accessible for any UID
# (the runtime installs above already made their files a+rw, cache_nomount is read-only)
RUN find ${APP} /tmp/windmill -type d -exec chmod 777 {} +

EXPOSE 8000

CMD ["windmill"]
