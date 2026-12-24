/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! The imports a Python script declares, read from its syntax tree.

use itertools::Itertools;
use lazy_static::lazy_static;
use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
use regex::Regex;
#[cfg(target_arch = "wasm32")]
use regex_lite::Regex;

use ruff_python_ast::{Stmt, StmtImport, StmtImportFrom};
use ruff_python_parser::parse_module;

use crate::imports_mapping::{FULL_IMPORTS_MAP, SHORT_IMPORTS_MAP};

fn replace_import(x: String) -> String {
    SHORT_IMPORTS_MAP
        .get(&x)
        .map(|x| x.to_owned())
        .unwrap_or(&x)
        .to_string()
}

fn replace_full_import(x: &str) -> Option<String> {
    FULL_IMPORTS_MAP.get(x).map(|x| (*x).to_owned())
}

lazy_static! {
    static ref PIN_RE: Regex = Regex::new(r"(?:\s*#\s*(pin|repin):\s*)(\S*)").unwrap();
    // Regex to properly match main function definition at line start,
    // capturing both sync and async variants
    static ref DEF_MAIN_RE: Regex = Regex::new(r"(?m)^(async\s+)?def\s+main\s*\(").unwrap();
}

fn process_import(module: Option<String>, path: &str, level: usize) -> Vec<NImport> {
    if level > 0 {
        let mut imports = vec![];
        let splitted_path = path.split("/");
        let base = splitted_path
            .clone()
            .take(splitted_path.count() - level)
            .join("/");
        if let Some(m) = module {
            imports.push(NImport::Relative(format!("{base}/{}", m.replace(".", "/"))));
        } else {
            imports.push(NImport::Relative(format!("{base}")));
        }
        imports
    } else if let Some(module) = module {
        let imprt = module.split('.').next().unwrap_or("").replace("_", "-");
        if imprt == "u" || imprt == "f" {
            vec![NImport::Relative(module.replace(".", "/"))]
        } else {
            let pkg = replace_full_import(&module).unwrap_or(replace_import(imprt));
            vec![NImport::Auto { key: if module == pkg { None } else { Some(module) }, pkg }]
        }
    } else {
        vec![]
    }
}

pub fn parse_relative_imports(code: &str, path: &str) -> anyhow::Result<Vec<String>> {
    let nimports = parse_code_for_imports(code, path)?;
    return Ok(nimports
        .into_iter()
        .filter_map(|x| match x {
            NImport::Relative(path) => Some(path),
            _ => None,
        })
        .collect());
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum NImport {
    // Order matters! First we want to resolve all repins

    // manually repinned requirement
    // e.g.:
    // import pandas # repin: pandas==x.y.z
    Repin {
        pin: ImportPin,
        key: String,
    },
    // manually pinned requirements
    // e.g.:
    // import pandas # pin: pandas>=x.y.z
    // import pandas # pin: pandas<=x.y.z
    //
    // NOTE: It is possible for multiple pins exist on same import
    // That's why we store vector of pins
    Pin {
        pins: Vec<ImportPin>,
        key: String,
    },
    // Automatically inferred requirement
    // e.g.:
    // import pandas
    Auto {
        // Take `x.y.z` for example
        // x is going to be the `root`
        // and x.y.z is `full`
        //
        // `full` will be None if it is equal to root
        //
        // We will use `root` as a requirement name and pass to `uv pip compile` if it was not replaced with any pin
        pkg: String,

        // However we still need full, since all pins pin against full import names
        key: Option<String>,
    },
    // Relative imports
    Relative(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ImportPin {
    pub pkg: String,
    pub path: String,
}

pub fn parse_code_for_imports(code: &str, path: &str) -> anyhow::Result<Vec<NImport>> {
    windmill_parser::with_parser_stack(code, || parse_code_for_imports_inner(code, path))
        .map_err(anyhow::Error::msg)?
}

fn parse_code_for_imports_inner(code: &str, path: &str) -> anyhow::Result<Vec<NImport>> {
    let full_code = code;
    // Use regex to safely find the main function definition
    let mut code = DEF_MAIN_RE
        .split(code)
        .next()
        .unwrap_or_default()
        .to_string();

    // remove main function decorator from end of file if it exists
    if code
        .lines()
        .last()
        .map(|x| x.starts_with("@"))
        .unwrap_or(false)
    {
        code = code
            .lines()
            .take(code.lines().count() - 1)
            .collect::<Vec<&str>>()
            .join("\n")
            + "\n";
    }

    // Add a fake main function to ensure the parser can process the code correctly
    // This is needed because we've split off the real main function above
    let code_with_fake_main = format!("{}\n\ndef main(): pass", code);

    let (code, ast) = match parse_module(&code_with_fake_main) {
        Ok(parsed) => (code, parsed.into_suite()),
        // The split lands on any line reading like the definition of `main`, one inside a
        // string included: what precedes it is then not a module, while the whole file is.
        Err(e) => match parse_module(full_code) {
            Ok(parsed) => (full_code.to_string(), parsed.into_suite()),
            Err(_) => anyhow::bail!("Error parsing code for imports: {}", e.to_string()),
        },
    };
    // Note: We're still using the original code for finding pins,
    // as the TextRange values from the parsed AST would be based on code_with_fake_main
    // but we want to match against the original code
    // `stmt_end` is a byte offset; read only the rest of that line so the cost per
    // import stays bounded by the line, not the file.
    let find_pin = |stmt_end: usize, key: String| {
        let rest = code.get(stmt_end..)?;
        let hs = rest.split('\n').next().unwrap_or_default();

        if hs.trim_start().is_empty() {
            return None;
        }

        PIN_RE.captures(hs).and_then(|x| {
            x.get(1).zip(x.get(2)).and_then(|(ty_m, pkg_m)| {
                let pkg = pkg_m.as_str().to_owned();
                if ty_m.as_str() == "pin" {
                    Some(vec![NImport::Pin {
                        pins: vec![ImportPin { pkg, path: path.to_owned() }],
                        key,
                    }])
                } else if ty_m.as_str() == "repin" {
                    Some(vec![NImport::Repin {
                        pin: ImportPin { pkg, path: path.to_owned() },
                        key,
                    }])
                } else {
                    None
                }
            })
        })
    };

    let mut nimports: Vec<NImport> = ast
        .into_iter()
        .filter_map(|x| match x {
            Stmt::Import(StmtImport { names, range, .. }) => names
                .get(0)
                .and_then(|al| find_pin(range.end().to_usize(), al.name.to_string()))
                .or(Some(
                    names
                        .into_iter()
                        .map(|x| {
                            let name = x.name.to_string();
                            process_import(Some(name), path, 0)
                        })
                        .flatten()
                        .collect::<Vec<NImport>>(),
                )),
            Stmt::ImportFrom(StmtImportFrom { level, module, .. }) if level > 0 => Some(
                process_import(module.map(|x| x.to_string()), path, level as usize),
            ),
            Stmt::ImportFrom(StmtImportFrom { level: _, module, range, .. }) => find_pin(
                range.end().to_usize(),
                module.clone().map(|x| x.to_string()).unwrap_or_default(),
            )
            .or(Some(process_import(module.map(|x| x.to_string()), path, 0))),
            _ => None,
        })
        .flatten()
        .filter(|x| {
            if let NImport::Auto { ref pkg, .. } = x {
                !STDIMPORTS.contains(&(*pkg).as_str())
            } else {
                true
            }
        })
        .unique()
        .collect();

    nimports.sort();
    return Ok(nimports);
}

// Union of `sys.stdlib_module_names` over every `PyVAlias` version (3.10 to 3.15), `_`
// written as `-` like the inferred package names. Regenerate when a version is added;
// modules a later version removed stay, since older workers still ship them.
const STDIMPORTS: [&str; 332] = [
    "--future--",
    "-abc",
    "-aix-support",
    "-android-support",
    "-apple-support",
    "-ast",
    "-ast-unparse",
    "-asyncio",
    "-bisect",
    "-blake2",
    "-bootsubprocess",
    "-bz2",
    "-codecs",
    "-codecs-cn",
    "-codecs-hk",
    "-codecs-iso2022",
    "-codecs-jp",
    "-codecs-kr",
    "-codecs-tw",
    "-collections",
    "-collections-abc",
    "-colorize",
    "-compat-pickle",
    "-compression",
    "-contextvars",
    "-crypt",
    "-csv",
    "-ctypes",
    "-curses",
    "-curses-panel",
    "-datetime",
    "-dbm",
    "-decimal",
    "-elementtree",
    "-frozen-importlib",
    "-frozen-importlib-external",
    "-functools",
    "-gdbm",
    "-hashlib",
    "-heapq",
    "-hmac",
    "-imp",
    "-interpchannels",
    "-interpqueues",
    "-interpreters",
    "-io",
    "-ios-support",
    "-json",
    "-locale",
    "-lsprof",
    "-lzma",
    "-markupbase",
    "-math-integer",
    "-md5",
    "-msi",
    "-multibytecodec",
    "-multiprocessing",
    "-opcode",
    "-opcode-metadata",
    "-operator",
    "-osx-support",
    "-overlapped",
    "-pickle",
    "-posixshmem",
    "-posixsubprocess",
    "-py-abc",
    "-py-warnings",
    "-pydatetime",
    "-pydecimal",
    "-pyio",
    "-pylong",
    "-pyrepl",
    "-queue",
    "-random",
    "-remote-debugging",
    "-scproxy",
    "-sha1",
    "-sha2",
    "-sha256",
    "-sha3",
    "-sha512",
    "-signal",
    "-sitebuiltins",
    "-socket",
    "-sqlite3",
    "-sre",
    "-ssl",
    "-stat",
    "-statistics",
    "-string",
    "-strptime",
    "-struct",
    "-suggestions",
    "-symtable",
    "-sysconfig",
    "-thread",
    "-threading-local",
    "-tkinter",
    "-tokenize",
    "-tracemalloc",
    "-types",
    "-typing",
    "-uuid",
    "-warnings",
    "-weakref",
    "-weakrefset",
    "-winapi",
    "-wmi",
    "-zoneinfo",
    "-zstd",
    "abc",
    "aifc",
    "annotationlib",
    "antigravity",
    "argparse",
    "array",
    "ast",
    "asynchat",
    "asyncio",
    "asyncore",
    "atexit",
    "audioop",
    "base64",
    "bdb",
    "binascii",
    "binhex",
    "bisect",
    "builtins",
    "bz2",
    "cProfile",
    "calendar",
    "cgi",
    "cgitb",
    "chunk",
    "cmath",
    "cmd",
    "code",
    "codecs",
    "codeop",
    "collections",
    "colorsys",
    "compileall",
    "compression",
    "concurrent",
    "configparser",
    "contextlib",
    "contextvars",
    "copy",
    "copyreg",
    "crypt",
    "csv",
    "ctypes",
    "curses",
    "dataclasses",
    "datetime",
    "dbm",
    "decimal",
    "difflib",
    "dis",
    "distutils",
    "doctest",
    "email",
    "encodings",
    "ensurepip",
    "enum",
    "errno",
    "faulthandler",
    "fcntl",
    "filecmp",
    "fileinput",
    "fnmatch",
    "fractions",
    "ftplib",
    "functools",
    "gc",
    "genericpath",
    "getopt",
    "getpass",
    "gettext",
    "glob",
    "graphlib",
    "grp",
    "gzip",
    "hashlib",
    "heapq",
    "hmac",
    "html",
    "http",
    "idlelib",
    "imaplib",
    "imghdr",
    "imp",
    "importlib",
    "inspect",
    "io",
    "ipaddress",
    "itertools",
    "json",
    "keyword",
    "lib2to3",
    "linecache",
    "locale",
    "logging",
    "lzma",
    "mailbox",
    "mailcap",
    "marshal",
    "math",
    "mimetypes",
    "mmap",
    "modulefinder",
    "msilib",
    "msvcrt",
    "multiprocessing",
    "netrc",
    "nis",
    "nntplib",
    "nt",
    "ntpath",
    "nturl2path",
    "numbers",
    "opcode",
    "operator",
    "optparse",
    "os",
    "ossaudiodev",
    "pathlib",
    "pdb",
    "pickle",
    "pickletools",
    "pipes",
    "pkgutil",
    "platform",
    "plistlib",
    "poplib",
    "posix",
    "posixpath",
    "pprint",
    "profile",
    "profiling",
    "pstats",
    "pty",
    "pwd",
    "py-compile",
    "pyclbr",
    "pydoc",
    "pydoc-data",
    "pyexpat",
    "queue",
    "quopri",
    "random",
    "re",
    "readline",
    "reprlib",
    "resource",
    "rlcompleter",
    "runpy",
    "sched",
    "secrets",
    "select",
    "selectors",
    "shelve",
    "shlex",
    "shutil",
    "signal",
    "site",
    "smtpd",
    "smtplib",
    "sndhdr",
    "socket",
    "socketserver",
    "spwd",
    "sqlite3",
    "sre-compile",
    "sre-constants",
    "sre-parse",
    "ssl",
    "stat",
    "statistics",
    "string",
    "stringprep",
    "struct",
    "subprocess",
    "sunau",
    "symtable",
    "sys",
    "sysconfig",
    "syslog",
    "tabnanny",
    "tarfile",
    "telnetlib",
    "tempfile",
    "termios",
    "textwrap",
    "this",
    "threading",
    "time",
    "timeit",
    "tkinter",
    "token",
    "tokenize",
    "tomllib",
    "trace",
    "traceback",
    "tracemalloc",
    "tty",
    "turtle",
    "turtledemo",
    "types",
    "typing",
    "unicodedata",
    "unittest",
    "urllib",
    "uu",
    "uuid",
    "venv",
    "warnings",
    "wave",
    "weakref",
    "webbrowser",
    "winreg",
    "winsound",
    "wsgiref",
    "xdrlib",
    "xml",
    "xmlrpc",
    "zipapp",
    "zipfile",
    "zipimport",
    "zlib",
    "zoneinfo",
    "",
];
