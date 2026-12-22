import asyncio
import logging
import shutil
import subprocess
import threading
import time
import tomllib
import os
import uuid
import urllib.error
import urllib.parse
import urllib.request

from tornado import ioloop, process, web, websocket

from pylsp_jsonrpc import streams

try:
    import ujson as json
except Exception:  # pylint: disable=broad-except
    import json

log = logging.getLogger(__name__)
logging.basicConfig(level=os.environ.get("LOGLEVEL", "INFO"))


# Named explicitly by the python editor's ruff initializationOptions, which must
# stay in sync with this path (Editor.svelte explains why ruff needs it named).
RUFF_CONFIG_PATH = "/tmp/monaco/ruff.toml"
# How often to re-fetch the instance ruff config from the backend. Existing
# ruff server processes won't pick up the change mid-session, but the next
# editor reload / WebSocket reconnect will.
RUFF_CONFIG_POLL_INTERVAL_SECS = int(os.environ.get("RUFF_CONFIG_POLL_INTERVAL_SECS", "60"))

# Written whenever the instance sets no `ruff_config` of its own. Ruff's own
# defaults grow between releases (0.16 went from 59 to 413 enabled rules), so
# without this every ruff bump would change the diagnostics script authors see.
DEFAULT_RUFF_CONFIG = '[lint]\nselect = ["E4", "E7", "E9", "F"]\n'


# The Python versions a session may ask its documents to be checked against: the ones a
# worker can run a script on (PyVAlias in windmill-common/src/worker.rs).
PYTHON_VERSIONS = ("3.10", "3.11", "3.12", "3.13", "3.14", "3.15")
RUFF_VERSION_CONFIG_DIR = "/tmp/monaco/.ruff"


def _ruff_version_config_path(version):
    return os.path.join(RUFF_VERSION_CONFIG_DIR, "py%s.toml" % version.replace(".", ""))


def _write_file(path, content):
    """Write content to path, skipping the write when unchanged."""
    try:
        if os.path.exists(path):
            with open(path, "r") as f:
                if f.read() == content:
                    return
        os.makedirs(os.path.dirname(path), exist_ok=True)
        # Rename into place: a server spawned mid-write must never read a truncated config,
        # which would drop that session onto the server's defaults.
        tmp_path = path + ".tmp"
        with open(tmp_path, "w") as f:
            f.write(content)
        os.replace(tmp_path, path)
        log.info("Wrote %s (%d bytes)", path, len(content))
    except OSError as e:
        log.warning("Could not write %s: %s", path, e)


def _write_ruff_config(content):
    """Write the instance config, and beside it one config per Python version that extends it
    with that version as `target-version`, unless the instance config sets its own."""
    _write_file(RUFF_CONFIG_PATH, content)
    try:
        sets_target = "target-version" in tomllib.loads(content)
    except tomllib.TOMLDecodeError:
        sets_target = False
    for version in PYTHON_VERSIONS:
        extended = 'extend = "%s"\n' % RUFF_CONFIG_PATH
        if not sets_target:
            extended += 'target-version = "py%s"\n' % version.replace(".", "")
        _write_file(_ruff_version_config_path(version), extended)


def _sync_ruff_config_once():
    """Fetch the instance ruff config from the windmill backend and write it to
    disk, falling back to DEFAULT_RUFF_CONFIG when the instance has none.
    Falls back without fetching when WINDMILL_BASE_URL is unset (e.g., running
    the LSP standalone for local development)."""
    base_url = os.environ.get("WINDMILL_BASE_URL") or os.environ.get("BASE_INTERNAL_URL")
    if not base_url:
        _write_ruff_config(DEFAULT_RUFF_CONFIG)
        return
    url = base_url.rstrip("/") + "/api/settings_u/ruff_config"
    try:
        with urllib.request.urlopen(url, timeout=5) as resp:
            body = resp.read().decode("utf-8")
    except (urllib.error.URLError, TimeoutError, OSError) as e:
        log.warning("Could not fetch instance ruff config from %s: %s", url, e)
        return

    # A blank-but-not-empty setting (a stray newline left in the codearea) would
    # otherwise parse as a valid config selecting ruff's defaults.
    _write_ruff_config(body if body.strip() else DEFAULT_RUFF_CONFIG)


def start_ruff_config_poller():
    """Seed the default ruff config, fetch the instance override once
    synchronously, then poll in the background."""
    # Seeded first so a backend that is unreachable at startup still leaves the
    # editor on the pinned rule selection rather than on ruff's own defaults.
    _write_ruff_config(DEFAULT_RUFF_CONFIG)
    _sync_ruff_config_once()

    def loop():
        import time
        while True:
            time.sleep(RUFF_CONFIG_POLL_INTERVAL_SECS)
            _sync_ruff_config_once()

    t = threading.Thread(target=loop, name="ruff-config-poller", daemon=True)
    t.start()


# Every document the editor opens lives under this folder (Editor.svelte's computeUri).
WORKSPACE_ROOT = "/tmp/monaco"

# Set by the entrypoint when ENABLE_NSJAIL=true: every server process then runs in its own jail.
NSJAIL_CONFIG = os.environ.get("LSP_NSJAIL_CONFIG") or None
NSJAIL_BIN = shutil.which("nsjail") or "nsjail"
SESSION_TIME_LIMIT_SECS = int(os.environ.get("LSP_SESSION_TIME_LIMIT_SECS", "14400"))
# Owns no file: inside a jail the servers can only read what is world-readable.
JAIL_ID = 65534
# What nsjail.lsp.config.proto mounts. A toolchain installed elsewhere gets a read-only bind.
_JAIL_MOUNTED = ("/bin", "/lib", "/lib64", "/usr", "/pyls", WORKSPACE_ROOT)

PYTHON_VENV = os.environ.get("LSP_PYTHON_VENV", "/pyls/.venv")
PYTHON_INTERPRETER = os.path.join(PYTHON_VENV, "bin", "python")
if not os.path.exists(PYTHON_INTERPRETER):
    PYTHON_VENV = PYTHON_INTERPRETER = None
GO_BIN = shutil.which("go")
# Set on the container by its operator, never by the editor. Not NETRC: the entrypoint writes
# that variable's content to $HOME/.netrc, where go reads it, and go would take it for a path.
GO_NETWORK_ENV = (
    "GOPROXY", "GOSUMDB", "GOPRIVATE", "GONOPROXY", "GONOSUMDB", "GOINSECURE", "GOVCS", "GOAUTH",
    "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "no_proxy",
    "SSL_CERT_FILE", "SSL_CERT_DIR",
)


def _which(name):
    # Resolved: a jail mounts the directory of the real file, not of the link on PATH.
    found = shutil.which(name)
    return os.path.realpath(found) if found else name


def _mounted_in_jail(path):
    return any(path == root or path.startswith(root + "/") for root in _JAIL_MOUNTED)


def _jail_ro_mounts():
    """Directories outside the profile's mounts that the servers need to read."""
    dirs = []
    for name in ("pyright-langserver", "node", "ruff", "gopls", "shellcheck"):
        found = shutil.which(name)
        if found:
            dirs.append(os.path.dirname(os.path.realpath(found)))
    if GO_BIN:
        # GOROOT, for the standard library sources.
        dirs.append(os.path.dirname(os.path.dirname(os.path.realpath(GO_BIN))))
    if PYTHON_INTERPRETER:
        # The venv and its interpreter's prefix, for the modules pyright resolves imports against.
        # The prefix is bound at every path the venv's link goes through, since the interpreter
        # is reached through those paths.
        dirs.append(PYTHON_VENV)
        path = PYTHON_INTERPRETER
        for _ in range(16):
            if not os.path.islink(path):
                break
            path = os.path.normpath(os.path.join(os.path.dirname(path), os.readlink(path)))
            dirs.append(os.path.dirname(os.path.dirname(path)))
        dirs.append(os.path.dirname(os.path.dirname(os.path.realpath(PYTHON_INTERPRETER))))
    return sorted({d for d in dirs if not _mounted_in_jail(d)})


_JAIL_RO_MOUNTS = _jail_ro_mounts() if NSJAIL_CONFIG else []


def server_env(jailed):
    """The whole environment of a server process: nothing is inherited from the launcher."""
    if jailed:
        home, cache = "/tmp/home", "/tmp/cache"
    else:
        home = os.environ.get("HOME") or "/tmp"
        cache = os.environ.get("XDG_CACHE_HOME") or os.path.join(home, ".cache")
    path = [os.path.join(PYTHON_VENV, "bin")] if PYTHON_VENV else []
    if GO_BIN:
        path.append(os.path.dirname(GO_BIN))
    path += ["/usr/local/sbin", "/usr/local/bin", "/usr/sbin", "/usr/bin", "/sbin", "/bin"]
    env = {
        "PATH": ":".join(dict.fromkeys(path)),
        "HOME": home,
        "TMPDIR": "/tmp",
        "LANG": "C.UTF-8",
        "XDG_CACHE_HOME": cache,
        "XDG_CONFIG_HOME": os.path.join(home, ".config"),
        "GOPATH": os.path.join(home, "go"),
        "GOCACHE": os.path.join(cache, "go-build"),
        # go runs no other toolchain and no C compiler, whatever the documents or settings ask for.
        "GOENV": "off",
        "GOFLAGS": "-mod=mod",
        "GOTOOLCHAIN": "local",
        "GOWORK": "off",
        "CGO_ENABLED": "0",
    }
    if jailed:
        # A jail has no network: go only reads the standard library and its own module cache.
        env.update({"GOPROXY": "off", "GOSUMDB": "off"})
    else:
        # Module downloads ("go get package") work as the container is configured for them.
        env.update({k: os.environ[k] for k in GO_NETWORK_ENV if k in os.environ})
    if PYTHON_VENV:
        env["VIRTUAL_ENV"] = PYTHON_VENV
    return env


# Why sessions cannot be sandboxed, when the startup check failed. They are then refused: a
# server never runs outside its jail while one is configured.
SANDBOX_ERROR = None
SANDBOX_CLOSE_REASON = "Language server sandbox unavailable, see the windmill-extra logs"


def check_sandbox():
    """None when a jail starts, otherwise what nsjail reported."""
    argv, env = sandboxed(["/bin/true"], server_env(True), 30)
    # Verbose, after the profile's log_level: the refused mount of /proc is only a warning.
    argv.insert(argv.index("--"), "-v")
    try:
        r = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired) as e:
        return str(e)
    if r.returncode == 0:
        return None
    # The refused operation names the missing setting; nsjail's last lines only say it failed.
    out = r.stderr.splitlines()
    lines = [s for s in out if "not permitted" in s] or [s for s in out if s.startswith(("[E]", "[F]"))] or out
    return lines[0].strip()[:300] if lines else "nsjail exited with %d" % r.returncode


def sandboxed(argv, env, time_limit_secs):
    """The command and environment that start argv: in its own jail when one is configured."""
    if not NSJAIL_CONFIG:
        return argv, env
    if os.geteuid() == 0:
        ids = ["--user", "%d:%d:1" % (JAIL_ID, JAIL_ID), "--group", "%d:%d:1" % (JAIL_ID, JAIL_ID)]
    else:
        ids = [
            "--user", "%d:%d:1" % (JAIL_ID, os.geteuid()),
            "--group", "%d:%d:1" % (JAIL_ID, os.getegid()),
        ]
    # The profile goes first: its tmpfs /tmp must be mounted before the binds that land in it.
    cmd = [NSJAIL_BIN, "--config", NSJAIL_CONFIG, "--time_limit", str(int(time_limit_secs))] + ids
    for d in _JAIL_RO_MOUNTS:
        cmd += ["--bindmount_ro", d]
    for key, value in env.items():
        cmd += ["--env", "%s=%s" % (key, value)]
    return cmd + ["--"] + argv, {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin"}


# Requests whose results are, or contain, commands the editor can then send to the server.
COMMAND_RESULTS = frozenset({"textDocument/codeAction", "codeAction/resolve", "textDocument/codeLens", "codeLens/resolve"})


def _pick(value, names):
    """The entries of a settings object whose name is in names. gopls reads a dotted name such
    as ui.completion.usePlaceholders by its last segment, so that is the segment matched."""
    if not isinstance(value, dict):
        return {}
    return {
        k: v for k, v in value.items() if isinstance(k, str) and k.rsplit(".", 1)[-1] in names
    }


def _in_workspace(path):
    if not isinstance(path, str):
        return False
    path = os.path.normpath(path)
    return path == WORKSPACE_ROOT or path.startswith(WORKSPACE_ROOT + "/")


def _pinned_uri(uri):
    if isinstance(uri, str):
        parsed = urllib.parse.urlparse(uri)
        if parsed.scheme == "file" and not parsed.netloc and _in_workspace(urllib.parse.unquote(parsed.path)):
            return uri
    return "file://" + WORKSPACE_ROOT


def _python_version(init_options):
    """The Python version the editor asks a session's documents to be checked against."""
    version = init_options.get("pythonVersion") if isinstance(init_options, dict) else None
    return version if version in PYTHON_VERSIONS else None


class ServerPolicy:
    """What the editor may configure on one kind of language server, for one session. Settings
    that choose which programs run, with which environment or flags, are fixed here: only the
    ones that shape diagnostics, completion and hover come from the client."""

    # workspace/executeCommand commands that only compute edits.
    commands = frozenset()

    def initialization_options(self, value):
        return None

    def root(self):
        """The workspace root the server is given, when the policy chooses it."""
        return None

    def configuration(self, section, value):
        """A workspace/configuration result item, from what the client answered."""
        return None

    def close(self):
        pass


# Per-session pyright project roots, each holding only that session's pyrightconfig.json.
PYRIGHT_SESSIONS_DIR = os.path.join(WORKSPACE_ROOT, ".pyright")
PYRIGHT_TYPE_CHECKING_MODES = frozenset({"off", "basic", "standard", "strict"})
PYRIGHT_RULE_LEVELS = frozenset({"none", "information", "warning", "error"})


class PyrightPolicy(ServerPolicy):
    commands = frozenset({"pyright.organizeimports"})
    # Once a session has its config file, pyright ignores the client's analysis settings: an
    # option the editor sends works only if it is listed here and written by _write_config.
    ANALYSIS = frozenset(
        {
            "typeCheckingMode",
            "useLibraryCodeForTypes",
            "autoImportCompletions",
            "diagnosticSeverityOverrides",
            "inlayHints",
            "autoFormatStrings",
            "completeFunctionParens",
            "importFormat",
        }
    )

    def __init__(self):
        self.python_version = None
        self.project_dir = None

    def initialization_options(self, value):
        # pyright's language server reads the Python version only from a config file or the
        # interpreter, so a session asking for one gets a project root of its own holding it.
        # A client may send initialize more than once on one socket: it reuses the folder, since
        # close() removes only the one it knows.
        self.python_version = _python_version(value)
        if self.python_version:
            if not self.project_dir:
                self.project_dir = os.path.join(PYRIGHT_SESSIONS_DIR, uuid.uuid4().hex)
            self._write_config({})
        return None

    def root(self):
        return self.project_dir if self.python_version else None

    def _write_config(self, analysis):
        config = {"pythonVersion": self.python_version}
        if analysis.get("typeCheckingMode") in PYRIGHT_TYPE_CHECKING_MODES:
            config["typeCheckingMode"] = analysis["typeCheckingMode"]
        if isinstance(analysis.get("useLibraryCodeForTypes"), bool):
            config["useLibraryCodeForTypes"] = analysis["useLibraryCodeForTypes"]
        overrides = analysis.get("diagnosticSeverityOverrides")
        if isinstance(overrides, dict):
            for rule, level in overrides.items():
                if (
                    isinstance(rule, str)
                    and rule.startswith("report")
                    and rule.isalnum()
                    and (isinstance(level, bool) or level in PYRIGHT_RULE_LEVELS)
                ):
                    config[rule] = level
        _write_file(os.path.join(self.project_dir, "pyrightconfig.json"), json.dumps(config))

    def configuration(self, section, value):
        if section == "python":
            settings = {}
            analysis = _pick(value.get("analysis") if isinstance(value, dict) else None, self.ANALYSIS)
            if analysis:
                settings["analysis"] = analysis
            if PYTHON_INTERPRETER:
                settings["pythonPath"] = PYTHON_INTERPRETER
            if self.root():
                # Written before the answer reaches pyright, which reads the file on receiving it.
                self._write_config(analysis)
            return settings
        if section == "python.analysis":
            analysis = _pick(value, self.ANALYSIS)
            if self.root():
                self._write_config(analysis)
            return analysis
        if section == "pyright":
            return _pick(value, {"disableOrganizeImports", "disableTaggedHints"})
        return None

    def close(self):
        if self.project_dir:
            shutil.rmtree(self.project_dir, ignore_errors=True)


class RuffPolicy(ServerPolicy):
    commands = frozenset({"ruff.applyAutofix", "ruff.applyFormat", "ruff.applyOrganizeImports"})

    def __init__(self):
        self.settings = {"configuration": RUFF_CONFIG_PATH}

    def initialization_options(self, value):
        version = _python_version(value)
        if version:
            self.settings = {"configuration": _ruff_version_config_path(version)}
        return {"settings": dict(self.settings)}

    def configuration(self, section, value):
        return dict(self.settings) if section == "ruff" else None


class GoplsPolicy(ServerPolicy):
    # go_get_package adds a module to /tmp/monaco/go.mod; it downloads, and runs nothing.
    commands = frozenset(
        {
            "gopls.apply_fix",
            "gopls.add_import",
            "gopls.list_imports",
            "gopls.list_known_packages",
            "gopls.go_get_package",
        }
    )
    SETTINGS = frozenset(
        {
            "allowImplicitNetworkAccess",
            "usePlaceholders",
            "deepCompletion",
            "completeUnimported",
            "completionBudget",
            "completionDocumentation",
            "completeFunctionCalls",
            "experimentalPostfixCompletions",
            "matcher",
            "symbolMatcher",
            "symbolStyle",
            "symbolScope",
            "hoverKind",
            "linksInHover",
            "linkTarget",
            "importShortcut",
            "analyses",
            "staticcheck",
            "hints",
            "annotations",
            "local",
            "gofumpt",
            "semanticTokens",
            "noSemanticString",
            "noSemanticNumber",
            "diagnosticsDelay",
            "diagnosticsTrigger",
            "newGoFileHeader",
        }
    )

    def initialization_options(self, value):
        return _pick(value, self.SETTINGS)

    def configuration(self, section, value):
        return _pick(value, self.SETTINGS)


class LanguageServerWebSocketHandler(websocket.WebSocketHandler):
    """Setup tornado websocket handler to host an external language server."""

    writer = None
    id = None
    proc = None
    loop = None
    policy_class = ServerPolicy

    def open(self):
        self.id = str(self)
        self.policy = self.policy_class()
        # Ids of this server's workspace/configuration requests, with the sections each asks for.
        self.configuration_requests = {}
        # Ids of the client's requests whose results carry commands.
        self.command_requests = set()
        self.initialize_id = None
        if SANDBOX_ERROR:
            self.close(1011, SANDBOX_CLOSE_REASON)
            return
        log.info("Spawning language server subprocess" + self.id)
        argv, env = sandboxed(self.procargs, server_env(NSJAIL_CONFIG is not None), SESSION_TIME_LIMIT_SECS)
        self.proc = process.Subprocess(
            argv,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        )

        # Create a writer that formats json messages with the correct LSP headers
        self.writer = streams.JsonRpcStreamWriter(self.proc.stdin)

        # Tornado streams are not thread-safe: the thread reading the server's stdout hands each
        # message to the IOLoop that owns the websocket instead of writing it itself.
        main_loop = ioloop.IOLoop.current()

        def consume():
            self.loop = ioloop.IOLoop()
            reader = streams.JsonRpcStreamReader(self.proc.stdout)
            reader.listen(lambda msg: main_loop.add_callback(self._forward_from_server, msg))
            # The server exited (crash or session time limit): closing the websocket is what
            # makes the editor reconnect, to a new server.
            main_loop.add_callback(self.close)

        self.thread = threading.Thread(target=consume)
        self.thread.daemon = True
        self.thread.start()

    def _forward_from_server(self, msg):
        try:
            self.write_message(json.dumps(self._from_server(msg)))
        except websocket.WebSocketClosedError:
            pass
        except Exception as e:
            log.error("Error writing message: %s", e)

    def on_message(self, message):
        """Forward client->server messages to the endpoint."""
        if self.writer is None or "Unhandled method" in message:
            return
        try:
            msg = json.loads(message)
        except ValueError:
            log.warning("dropping a message that is not JSON")
            return
        if not isinstance(msg, dict):
            log.warning("dropping a message that is not a JSON-RPC object")
            return
        msg = self._from_client(msg)
        if msg is not None:
            self.writer.write(msg)

    def _from_client(self, msg):
        """msg as the server may receive it, or None when it is not forwarded."""
        method = msg.get("method")
        if method is None:
            sections = self.configuration_requests.pop(msg.get("id"), None)
            if sections is not None:
                result = msg.get("result")
                result = result if isinstance(result, list) else []
                msg = {
                    "jsonrpc": "2.0",
                    "id": msg["id"],
                    "result": [
                        self.policy.configuration(s, result[i] if i < len(result) else None)
                        for i, s in enumerate(sections)
                    ],
                }
            return msg
        if method in COMMAND_RESULTS and "id" in msg:
            self.command_requests.add(msg["id"])
        params = msg.get("params")
        if not isinstance(params, dict):
            params = {}
        if method == "initialize":
            self.initialize_id = msg.get("id")
            params["initializationOptions"] = self.policy.initialization_options(
                params.get("initializationOptions")
            )
            root = self.policy.root()
            if root:
                params["rootUri"] = "file://" + root
                params["rootPath"] = root
                params["workspaceFolders"] = [{"uri": "file://" + root, "name": "windmill"}]
            if "rootUri" in params:
                params["rootUri"] = _pinned_uri(params["rootUri"])
            if "rootPath" in params and not _in_workspace(params["rootPath"]):
                params["rootPath"] = WORKSPACE_ROOT
            if isinstance(params.get("workspaceFolders"), list):
                params["workspaceFolders"] = [
                    {"uri": _pinned_uri(f.get("uri")), "name": str(f.get("name", "windmill"))}
                    for f in params["workspaceFolders"]
                    if isinstance(f, dict)
                ]
            msg["params"] = params
        elif method == "workspace/didChangeConfiguration":
            # The server pulls its settings again through workspace/configuration.
            msg["params"] = {"settings": None}
        elif method == "workspace/didChangeWorkspaceFolders":
            return None
        elif method == "workspace/executeCommand" and params.get("command") not in self.policy.commands:
            if "id" in msg:
                self.write_message(
                    json.dumps(
                        {
                            "jsonrpc": "2.0",
                            "id": msg["id"],
                            "error": {"code": -32601, "message": "Command not available in the editor"},
                        }
                    )
                )
            return None
        return msg

    def _from_server(self, msg):
        """msg as the client receives it, noting what _from_client needs to answer for."""
        if not isinstance(msg, dict):
            return msg
        if msg.get("method") == "workspace/configuration" and "id" in msg:
            items = (msg.get("params") or {}).get("items") or []
            self.configuration_requests[msg["id"]] = [
                i.get("section") if isinstance(i, dict) else None for i in items
            ]
        elif "method" not in msg and self.initialize_id is not None and msg.get("id") == self.initialize_id:
            provider = ((msg.get("result") or {}).get("capabilities") or {}).get("executeCommandProvider")
            if isinstance(provider, dict) and isinstance(provider.get("commands"), list):
                provider["commands"] = [c for c in provider["commands"] if c in self.policy.commands]
        elif "method" not in msg and msg.get("id") in self.command_requests:
            # The editor offers no code action or lens whose command would be refused.
            self.command_requests.discard(msg["id"])
            result = msg.get("result")
            if isinstance(result, list):
                msg["result"] = [i for i in result if not isinstance(i, dict) or self._allowed(i.get("command"))]
            elif isinstance(result, dict) and not self._allowed(result.get("command")):
                result.pop("command", None)
        return msg

    def _allowed(self, command):
        """command is absent, or a Command (or its name) the server may be asked to run."""
        if isinstance(command, dict):
            command = command.get("command")
        return command is None or command in self.policy.commands

    def on_close(self) -> None:
        if self.proc is None:
            return
        log.info("CLOSING: " + str(self.id))
        self.proc.proc.terminate()
        self.policy.close()
        try:
            self.writer.close()
        except OSError:
            pass  # the server is already gone
        if self.loop is not None:
            self.loop.stop()

    def check_origin(self, origin):
        return True

class PyrightLS(LanguageServerWebSocketHandler):
    procargs = [_which("pyright-langserver"), "--stdio"]
    policy_class = PyrightPolicy

SHELLCHECK_BIN = _which("shellcheck") if shutil.which("shellcheck") else None
# The linter is configured here rather than by the editor's initializationOptions.
SHELLCHECK_ARGS = ["--norc", "--format=json1", "-"]
SHELLCHECK_TIMEOUT_SECS = float(os.environ.get("SHELLCHECK_TIMEOUT_SECS", "10"))
SHELLCHECK_MAX_DOC_CHARS = int(os.environ.get("SHELLCHECK_MAX_DOC_CHARS", "200000"))
SHELLCHECK_MAX_DOCS_PER_CONN = 8
# A document whose checks finish faster than this is checked on every change
# with no pause; see ShellcheckLS._changed.
SHELLCHECK_INSTANT_SECS = 0.05
SHELLCHECK_MAX_DEBOUNCE_SECS = 1.0
# Shared by every connection: shellcheck is CPU-bound and single-threaded, so
# more concurrent runs than cores only makes all of them slower.
_shellcheck_slots = asyncio.Semaphore(os.cpu_count() or 2)

_SHELLCHECK_SEVERITIES = {"error": 1, "warning": 2, "info": 3, "style": 3}


def _utf16_col(line, col):
    """shellcheck counts code points, LSP positions count UTF-16 code units."""
    col = max(col - 1, 0)
    if line.isascii():
        return col
    return len(line[:col].encode("utf-16-le")) // 2


def shellcheck_diagnostics(text, output):
    lines = text.split("\n")

    def position(line, col):
        line = max(line - 1, 0)
        return {
            "line": line,
            "character": _utf16_col(lines[line], col) if line < len(lines) else 0,
        }

    diagnostics = []
    for c in json.loads(output).get("comments", []):
        code = "SC%d" % c["code"]
        diagnostics.append(
            {
                "range": {
                    "start": position(c["line"], c["column"]),
                    "end": position(c["endLine"], c["endColumn"]),
                },
                "severity": _SHELLCHECK_SEVERITIES.get(c["level"], 3),
                "code": code,
                "codeDescription": {"href": "https://www.shellcheck.net/wiki/" + code},
                "source": "shellcheck",
                "message": c["message"],
            }
        )
    return diagnostics


class ShellcheckLS(websocket.WebSocketHandler):
    """Lints shell documents by running shellcheck itself, speaking only the
    slice of LSP that takes: document sync in, diagnostics out."""

    def open(self):
        self.docs = {}
        self.tasks = {}
        self.cost = {}
        self.linted = {}
        if SANDBOX_ERROR:
            self.close(1011, SANDBOX_CLOSE_REASON)

    def check_origin(self, origin):
        return True

    def on_message(self, message):
        if SANDBOX_ERROR:
            return
        try:
            msg = json.loads(message)
            method = msg.get("method")
            params = msg.get("params") or {}
            if method == "initialize":
                self._send(
                    {
                        "jsonrpc": "2.0",
                        "id": msg.get("id"),
                        "result": {
                            "capabilities": {
                                "textDocumentSync": {"openClose": True, "change": 1}
                            },
                            "serverInfo": {"name": "windmill-shellcheck"},
                        },
                    }
                )
            elif method == "textDocument/didOpen":
                doc = params["textDocument"]
                self._changed(doc["uri"], doc.get("version"), doc["text"])
            elif method == "textDocument/didChange":
                doc = params["textDocument"]
                self._changed(
                    doc["uri"], doc.get("version"), params["contentChanges"][-1]["text"]
                )
            elif method == "textDocument/didClose":
                self._forget(params["textDocument"]["uri"])
            elif method == "shutdown":
                self._send({"jsonrpc": "2.0", "id": msg.get("id"), "result": None})
            elif method is not None and "id" in msg:
                self._send(
                    {
                        "jsonrpc": "2.0",
                        "id": msg["id"],
                        "error": {"code": -32601, "message": "Method not found"},
                    }
                )
        except (ValueError, KeyError, IndexError, TypeError, AttributeError):
            log.warning("shellcheck: dropping malformed message")

    def on_close(self):
        for uri in list(self.docs):
            self._forget(uri)

    def _send(self, msg):
        try:
            self.write_message(json.dumps(msg))
        except websocket.WebSocketClosedError:
            pass

    def _forget(self, uri):
        task = self.tasks.pop(uri, None)
        if task:
            task.cancel()
        self.docs.pop(uri, None)
        self.cost.pop(uri, None)
        self.linted.pop(uri, None)

    def _changed(self, uri, version, text):
        if not isinstance(uri, str) or not isinstance(text, str):
            raise TypeError
        if uri not in self.docs and len(self.docs) >= SHELLCHECK_MAX_DOCS_PER_CONN:
            return
        if len(text) > SHELLCHECK_MAX_DOC_CHARS:
            # Not checked, so not kept either: reported as having no findings.
            text = None
        self.docs[uri] = (version, text)
        if uri in self.linted and self.linted[uri] == text:
            return
        running = self.tasks.pop(uri, None)
        # The pause before a check is what that document's checks cost: one that
        # is cheap is checked at once, one that is not waits out a typing burst
        # rather than burning a core on results the next keystroke discards.
        delay = self.cost.get(uri, 0)
        if delay < SHELLCHECK_INSTANT_SECS:
            delay = 0
        if running and not running.done():
            running.cancel()
            delay = max(delay, SHELLCHECK_INSTANT_SECS)
        self.tasks[uri] = asyncio.ensure_future(self._lint(uri, version, text, delay))

    async def _lint(self, uri, version, text, delay):
        if delay:
            await asyncio.sleep(delay)
        diagnostics = []
        if SHELLCHECK_BIN and text is not None:
            async with _shellcheck_slots:
                started = time.monotonic()
                try:
                    output = await self._run(text)
                    self.cost[uri] = 0
                finally:
                    # A killed check counts too, as a lower bound: it is the only
                    # measure a document edited faster than it can be checked gets.
                    if uri in self.docs:
                        self.cost[uri] = min(
                            max(time.monotonic() - started, self.cost.get(uri, 0)),
                            SHELLCHECK_MAX_DEBOUNCE_SECS,
                        )
            if output is None:
                return
            try:
                diagnostics = shellcheck_diagnostics(text, output)
            except (ValueError, KeyError, TypeError) as e:
                log.warning("shellcheck: unreadable output: %s", e)
                return
        if self.docs.get(uri) != (version, text):
            return
        self.linted[uri] = text
        params = {"uri": uri, "diagnostics": diagnostics}
        if version is not None:
            params["version"] = version
        self._send(
            {
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": params,
            }
        )

    async def _run(self, text):
        argv, env = sandboxed(
            [SHELLCHECK_BIN, *SHELLCHECK_ARGS],
            {"PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"},
            SHELLCHECK_TIMEOUT_SECS + 5,
        )
        try:
            proc = await asyncio.create_subprocess_exec(
                *argv,
                env=env,
                stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.DEVNULL,
            )
        except OSError as e:
            log.warning("shellcheck: could not start: %s", e)
            return None
        try:
            output, _ = await asyncio.wait_for(
                proc.communicate(text.encode("utf-8", "replace")),
                SHELLCHECK_TIMEOUT_SECS,
            )
            return output
        except asyncio.TimeoutError:
            log.warning("shellcheck: timed out on a %d char document", len(text))
            return None
        finally:
            # Also reached when a newer change cancels this check mid-run.
            if proc.returncode is None:
                proc.kill()
                await proc.wait()


class RuffLS(LanguageServerWebSocketHandler):
    procargs = [_which("ruff"), "server"]
    policy_class = RuffPolicy

class GoLS(LanguageServerWebSocketHandler):
    procargs = [_which("gopls"), "serve"]
    policy_class = GoplsPolicy

class MainHandler(web.RequestHandler):
    def get(self):
        self.write("ok")

class HealthHandler(web.RequestHandler):
    def set_default_headers(self):
        self.set_header("Access-Control-Allow-Origin", "*")
        self.set_header("Content-Type", "application/json")

    def get(self):
        log.info("HTTP GET %s", self.request.uri)
        self.write(json.dumps({"status": "ok", "service": "lsp"}))

    def options(self):
        self.set_status(204)
        self.finish()

class PingHandler(websocket.WebSocketHandler):
    def open(self):
        log.info("WS ping from %s", self.request.remote_ip)
        self.write_message(json.dumps({"type": "pong", "service": "lsp"}))
        self.close()

    def check_origin(self, origin):
        return True

if __name__ == "__main__":
    monaco_path = "/tmp/monaco"
    os.makedirs(monaco_path, exist_ok=True)
    print("The monaco directory is created!")

    # Sync instance-level ruff config into /tmp/monaco/ruff.toml so every
    # spawned `ruff server` picks it up.
    start_ruff_config_poller()

    if not SHELLCHECK_BIN:
        log.warning("shellcheck is not on PATH: shell scripts will not be linted")

    if NSJAIL_CONFIG:
        SANDBOX_ERROR = check_sandbox()
        if SANDBOX_ERROR:
            log.error(
                "ENABLE_NSJAIL=true but nsjail cannot start a language server sandbox here (%s). "
                "Every language server session is refused until the container can run it: it needs "
                "an unmasked /proc, the SYS_ADMIN, SETUID, SETGID and SETFCAP capabilities and a "
                "seccomp profile that allows pivot_root (or privileged mode). Restart it once fixed, "
                "or set ENABLE_NSJAIL=false.",
                SANDBOX_ERROR,
            )
        else:
            log.info("language server sessions run in nsjail (%s)", NSJAIL_CONFIG)

    port = int(os.environ.get("PORT", "3001"))
    app = web.Application(
        [
            (r"/ws/pyright", PyrightLS),
            (r"/ws/diagnostic", ShellcheckLS),
            (r"/ws/ruff", RuffLS),
            (r"/ws/go", GoLS),
            (r"/ws/ping", PingHandler),
            (r"/ws/health", HealthHandler),
            (r"/", MainHandler),
            (r"/health", HealthHandler),
        ]
    )
    # The entrypoint sets 127.0.0.1 when the gateway, which checks the tokens, is in front.
    app.listen(port, address=os.environ.get("LSP_HOST", "0.0.0.0"))
    ioloop.IOLoop.current().start()
