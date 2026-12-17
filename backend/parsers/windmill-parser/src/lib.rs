/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use std::mem::discriminant;

use convert_case::{Boundary, Case, Casing};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod asset_parser;
pub mod duckdb_builtins;
pub mod duckdb_macros;
pub mod json_schema;
pub mod sql_materialize;

/// S3 output format for SQL queries (moved here to avoid pulling sqlx into WASM via windmill-types)
#[derive(Clone, Copy, Debug)]
pub enum S3ModeFormat {
    Json,
    Csv,
    Parquet,
}

/// Returns the file extension for the given S3 mode format
pub fn s3_mode_extension(format: S3ModeFormat) -> &'static str {
    match format {
        S3ModeFormat::Json => "json",
        S3ModeFormat::Csv => "csv",
        S3ModeFormat::Parquet => "parquet",
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Default)]
pub struct MainArgSignature {
    pub star_args: bool,
    pub star_kwargs: bool,
    pub args: Vec<Arg>,
    pub auto_kind: Option<String>,
    pub has_preprocessor: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_cmd_binding: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_should_process: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub struct ObjectProperty {
    pub key: String,
    pub typ: Box<Typ>,
}

impl ObjectProperty {
    pub fn new(key: String, typ: Box<Typ>) -> ObjectProperty {
        ObjectProperty { key, typ }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ObjectType {
    pub name: Option<String>,
    pub props: Option<Vec<ObjectProperty>>,
}

impl ObjectType {
    pub fn new(name: Option<String>, props: Option<Vec<ObjectProperty>>) -> ObjectType {
        ObjectType { name, props }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub struct OneOfVariant {
    pub label: String,
    pub properties: Vec<ObjectProperty>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Typ {
    Str(Option<Vec<String>>),
    Int,
    Float,
    Bool,
    List(Box<Typ>),
    Bytes,
    Datetime,
    Date,
    Resource(String),
    Email,
    Sql,
    DynSelect(String),
    DynMultiselect(String),
    Object(ObjectType),
    OneOf(Vec<OneOfVariant>),
    #[default]
    Unknown,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Arg {
    pub name: String,
    pub otyp: Option<String>,
    pub typ: Typ,
    pub default: Option<serde_json::Value>,
    pub has_default: bool,
    pub oidx: Option<i32>,
    /// `true` when `otyp` is the parser's fallback default rather than a value
    /// the user (or SDK) actually wrote down. Currently only set by the PG SQL
    /// parser when a placeholder has no `-- $N name (TYPE)` declaration *and*
    /// no `$N::TYPE` inline cast — the otyp is `"text"` purely as a
    /// placeholder. Consumers that care about original intent (e.g. the PG
    /// executor deciding whether to coerce `Number → String` for a text
    /// target) should treat `otyp_inferred = true` as "type unknown".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub otyp_inferred: bool,
}

pub fn json_to_typ(js: &Value, precise_arrays: bool) -> Typ {
    match js {
        Value::String(_) => Typ::Str(None),
        Value::Number(n) if n.is_i64() => Typ::Int,
        Value::Number(_) => Typ::Float,
        Value::Bool(_) => Typ::Bool,
        Value::Object(o) => Typ::Object(ObjectType::new(
            None,
            Some(
                o.iter()
                    .map(|(k, v)| ObjectProperty {
                        key: k.to_string(),
                        typ: Box::new(json_to_typ(v, precise_arrays)),
                    })
                    .collect(),
            ),
        )),
        Value::Array(a) => Typ::List(Box::new({
            // Check if all variant types are the same
            if !precise_arrays
                || a.windows(2).all(|pair| {
                    let (l, r) = (&pair[0], &pair[1]);
                    discriminant(l) == discriminant(r)
                })
            {
                a.first()
                    .map(|js| json_to_typ(js, precise_arrays))
                    .unwrap_or(Typ::Unknown)
            } else {
                Typ::Unknown
            }
        })),
        _ => Typ::Unknown,
    }
}

/// Deepest a signature's types may nest. Each level is up to five levels of the signature's
/// JSON, which downstream parsers refuse past 128.
pub const MAX_TYP_DEPTH: usize = 24;

/// Replaces what `typ` nests deeper than `max_depth` levels with `Typ::Unknown`.
pub fn truncate_typ_depth(typ: &mut Typ, max_depth: usize) {
    if max_depth == 0 {
        *typ = Typ::Unknown;
        return;
    }
    match typ {
        Typ::List(inner) => truncate_typ_depth(inner, max_depth - 1),
        Typ::Object(ObjectType { props: Some(props), .. }) => {
            for prop in props {
                truncate_typ_depth(&mut prop.typ, max_depth - 1);
            }
        }
        Typ::OneOf(variants) => {
            for prop in variants.iter_mut().flat_map(|v| v.properties.iter_mut()) {
                truncate_typ_depth(&mut prop.typ, max_depth - 1);
            }
        }
        _ => {}
    }
}

/// Most bytes of source a signature parser takes.
pub const MAX_PARSED_SOURCE_BYTES: usize = 8 * 1024 * 1024;

/// Deepest bracket nesting a parsed source may have. The parsers spend kilobytes of memory per
/// nesting level, so a few megabytes of brackets would cost gigabytes. Brackets inside strings
/// and comments are counted too, which no real source comes near this limit with.
pub const MAX_BRACKET_NESTING: usize = 2048;

fn bracket_nesting_exceeds(source: &str, limit: usize) -> bool {
    let mut depth = 0usize;
    for byte in source.bytes() {
        match byte {
            b'(' | b'[' | b'{' => {
                depth += 1;
                if depth > limit {
                    return true;
                }
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

/// Most prefix operators (`- ! not await …`) a parsed source may chain in a row. Each nests one
/// level at the cost of a bracket, but separator lines of dashes in comments count too, so the
/// limit sits above any such run while still bounding one chain to megabytes.
pub const MAX_PREFIX_OPERATOR_RUN: usize = 4096;

/// Whether `source` chains more than `limit` prefix operators in a row.
fn prefix_operator_run_exceeds(source: &str, limit: usize) -> bool {
    const KEYWORDS: [&[u8]; 7] = [
        b"not", b"await", b"typeof", b"void", b"delete", b"new", b"yield",
    ];
    let bytes = source.as_bytes();
    let mut run = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if matches!(byte, b'-' | b'+' | b'~' | b'!') {
            run += 1;
            i += 1;
        } else if byte.is_ascii_alphanumeric() || byte == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if KEYWORDS.contains(&&bytes[start..i]) {
                run += 1;
            } else {
                run = 0;
            }
        } else {
            run = 0;
            i += 1;
        }
        if run > limit {
            return true;
        }
    }
    false
}

/// A limit from the environment variable `name`, or `default` when it is unset or not a number.
fn env_limit(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// [`MAX_PARSED_SOURCE_BYTES`], raised or lowered by `PARSER_MAX_SOURCE_BYTES`.
pub fn max_parsed_source_bytes() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| env_limit("PARSER_MAX_SOURCE_BYTES", MAX_PARSED_SOURCE_BYTES))
}

/// [`MAX_BRACKET_NESTING`], raised or lowered by `PARSER_MAX_BRACKET_NESTING`.
pub fn max_bracket_nesting() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| env_limit("PARSER_MAX_BRACKET_NESTING", MAX_BRACKET_NESTING))
}

fn max_prefix_operator_run() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| env_limit("PARSER_MAX_PREFIX_OPERATOR_RUN", MAX_PREFIX_OPERATOR_RUN))
}

/// Most stack one parse may reserve, so that a source of chained operators cannot make a parse
/// commit gigabytes; at about 25 times the largest estimate of real scripts measured.
pub const MAX_PARSER_STACK_BYTES: usize = 512 * 1024 * 1024;

pub fn max_parser_stack() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| env_limit("PARSER_MAX_STACK_BYTES", MAX_PARSER_STACK_BYTES))
}

/// An upper bound of the stack a release build needs to parse `source` and walk its tree. Each
/// level of recursion consumes at least one token, so the cost of every token that can open one
/// is summed. Weights are at least twice the most stack one level was measured to take, per
/// shape, over the TypeScript, Python and Go parsers: `A<A<…` and `x=>x=>…` about 2.4 KiB,
/// prefix operators (`- - …` in Python, `!!…` in Go, `await await …`) up to 870 B, `a=a=…`
/// 460 B, `f()()…` 420 B, `a?a:a?…` 260 B, `a.b.b…`, `a+a+…` and `$>$>…` under 100 B.
pub fn parser_stack_estimate(source: &str) -> usize {
    const WORD_WEIGHT: usize = 512;
    const PREFIX_WEIGHT: usize = 2048;
    const PREFIX_KEYWORDS: [&[u8]; 7] = [
        b"not", b"await", b"typeof", b"void", b"delete", b"new", b"yield",
    ];
    let bytes = source.as_bytes();
    let mut cost = 0usize;
    // Whether the last byte that is not whitespace ends an operand, after which `-` and the
    // like are binary operators rather than prefix ones.
    let mut after_operand = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80;
        if word(b) {
            let start = i;
            while i < bytes.len() && word(bytes[i]) {
                i += 1;
            }
            cost += if PREFIX_KEYWORDS.contains(&&bytes[start..i]) {
                PREFIX_WEIGHT
            } else {
                WORD_WEIGHT
            };
            after_operand = true;
            continue;
        }
        cost += match b {
            // Quotes delimit an operand; two operands nest only through the operator between
            // them (`''>>''`), which is charged. Backticks are, since `` f`a``b` `` nests.
            _ if b.is_ascii_whitespace() => 0,
            b'\'' | b'"' => 0,
            b'-' | b'+' | b'!' | b'~' | b'^' | b'*' | b'&' if !after_operand => PREFIX_WEIGHT,
            b'<' | b'=' => 5 * 1024,
            b'(' | b'?' | b'*' => 1024,
            // Every other byte can stand between two operands (`a>a`, `a#a`) or open a level
            // of its own, so none is free.
            _ => 512,
        };
        if !b.is_ascii_whitespace() {
            after_operand = matches!(b, b')' | b']' | b'}' | b'\'' | b'"' | b'`');
        }
        i += 1;
    }
    cost
}

fn check_parser_stack(source: &str, max_stack: usize) -> Result<usize, String> {
    let estimate = parser_stack_estimate(source);
    if estimate > max_stack {
        return Err(format!(
            "parsing the script could take up to {} MiB of stack, over the limit of {} MiB: \
             split long expressions or deeply nested code into smaller functions (an instance \
             administrator can raise this limit)",
            estimate.div_ceil(1024 * 1024),
            max_stack / (1024 * 1024)
        ));
    }
    Ok(estimate)
}

/// Why `source` is refused before it is parsed, if it is.
pub fn check_parsed_source(source: &str) -> Result<(), String> {
    check_parsed_source_with(
        source,
        max_parsed_source_bytes(),
        max_bracket_nesting(),
        max_prefix_operator_run(),
    )?;
    check_parser_stack(source, max_parser_stack()).map(|_| ())
}

fn check_parsed_source_with(
    source: &str,
    max_bytes: usize,
    max_nesting: usize,
    max_prefix_run: usize,
) -> Result<(), String> {
    if source.len() > max_bytes {
        return Err(format!(
            "the script is {} bytes, over the limit of {max_bytes} bytes its signature is parsed \
             from: move large data out of the code, into a resource, a variable or a file (an \
             instance administrator can raise this limit)",
            source.len()
        ));
    }
    if bracket_nesting_exceeds(source, max_nesting) {
        return Err(format!(
            "the script nests brackets more than {max_nesting} levels deep: move inner parts into \
             variables or functions of their own (an instance administrator can raise this limit)"
        ));
    }
    if prefix_operator_run_exceeds(source, max_prefix_run) {
        return Err(format!(
            "the script chains more than {max_prefix_run} prefix operators in a row: shorten the \
             chain (an instance administrator can raise this limit)"
        ));
    }
    Ok(())
}

/// Runs `parse` over `source` after [`check_parsed_source`], on a thread whose stack covers
/// [`parser_stack_estimate`]. Parsers, the walks over their trees and dropping them recurse once
/// per nesting level or chained operator of the source, a depth the script's author controls,
/// and overflowing a stack aborts the whole process. The stack is reserved, not committed, so a
/// shallow source costs no more than usual.
pub fn with_parser_stack<T: Send>(
    source: &str,
    parse: impl FnOnce() -> T + Send,
) -> Result<T, String> {
    check_parsed_source_with(
        source,
        max_parsed_source_bytes(),
        max_bracket_nesting(),
        max_prefix_operator_run(),
    )?;
    let estimate = check_parser_stack(source, max_parser_stack())?;
    run_on_parser_stack(estimate, parse)
}

/// [`with_parser_stack`] for a parser that bounds its own stack use more tightly than
/// [`parser_stack_estimate`] does: `estimate` must be an upper bound, in bytes of a release
/// build, of what parsing `source`, walking its tree and dropping it take beyond the minimum
/// parser stack, and the caller has already checked it against [`max_parser_stack`].
pub fn with_parser_stack_estimate<T: Send>(
    source: &str,
    estimate: usize,
    parse: impl FnOnce() -> T + Send,
) -> Result<T, String> {
    check_parsed_source_with(
        source,
        max_parsed_source_bytes(),
        max_bracket_nesting(),
        max_prefix_operator_run(),
    )?;
    run_on_parser_stack(estimate, parse)
}

/// Stack every parse is given at least, which also covers what any parser takes for the nesting
/// its own recursion limit allows.
pub const MIN_PARSER_STACK_BYTES: usize = 64 * 1024 * 1024;

/// Most stack all parses running at once may commit together, in bytes of their estimates.
pub const MAX_PARSER_STACK_BUDGET_BYTES: usize = 1024 * 1024 * 1024;

#[cfg(not(target_arch = "wasm32"))]
mod stack_budget {
    use std::sync::{Condvar, Mutex};

    static USED: Mutex<usize> = Mutex::new(0);
    static FREED: Condvar = Condvar::new();

    thread_local! {
        static ON_PARSER_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub struct Reservation(usize);

    /// Waits until `bytes` fit in the budget next to the parses already running. A parse
    /// started from a parser thread takes nothing: its parent holds a reservation already, and
    /// waiting there for the parent's own bytes would never end.
    pub fn reserve(bytes: usize, budget: usize) -> Reservation {
        if ON_PARSER_THREAD.with(|on| on.get()) {
            return Reservation(0);
        }
        let bytes = bytes.min(budget);
        let mut used = USED.lock().unwrap_or_else(|e| e.into_inner());
        while *used + bytes > budget {
            used = FREED.wait(used).unwrap_or_else(|e| e.into_inner());
        }
        *used += bytes;
        Reservation(bytes)
    }

    pub fn mark_parser_thread() {
        ON_PARSER_THREAD.with(|on| on.set(true));
    }

    impl Drop for Reservation {
        fn drop(&mut self) {
            if self.0 > 0 {
                let mut used = USED.lock().unwrap_or_else(|e| e.into_inner());
                *used -= self.0;
                FREED.notify_all();
            }
        }
    }
}

fn parser_stack_budget() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| env_limit("PARSER_STACK_BUDGET_BYTES", MAX_PARSER_STACK_BUDGET_BYTES))
}

/// Runs `parse` on a thread of its own whose stack covers `estimate`. The stack is reserved,
/// not committed, so a shallow source costs no more than usual; what deep ones commit together
/// is held under [`MAX_PARSER_STACK_BUDGET_BYTES`] by making later ones wait.
#[cfg(not(target_arch = "wasm32"))]
fn run_on_parser_stack<T: Send>(
    estimate: usize,
    parse: impl FnOnce() -> T + Send,
) -> Result<T, String> {
    // Unoptimized builds spend several times more stack per level.
    const DEBUG_FACTOR: usize = if cfg!(debug_assertions) { 4 } else { 1 };
    let stack = estimate
        .saturating_mul(DEBUG_FACTOR)
        .saturating_add(MIN_PARSER_STACK_BYTES);
    let _reservation = stack_budget::reserve(estimate, parser_stack_budget());
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("signature-parser".to_string())
            .stack_size(stack)
            .spawn_scoped(scope, move || {
                stack_budget::mark_parser_thread();
                parse()
            })
            .map_err(|e| format!("cannot start the signature parser: {e}"))?;
        handle
            .join()
            .map_err(|payload| std::panic::resume_unwind(payload))
    })
}

#[cfg(target_arch = "wasm32")]
fn run_on_parser_stack<T: Send>(
    _estimate: usize,
    parse: impl FnOnce() -> T + Send,
) -> Result<T, String> {
    Ok(parse())
}

/// For the tests of every parser: each repeated unit is one token class, or the shortest
/// operand-operator pair of a chain, repeated as often as the checks before parsing accept.
#[doc(hidden)]
pub mod repeated_tokens {
    const UNITS: &[&str] = &[
        "a",
        "1",
        " ",
        "\n",
        "$>",
        "''>",
        "''>>",
        "\"\">",
        "``>",
        "1+",
        "a.",
        "x=>",
        "a=",
        "a?a:",
        "f()",
        "a[0]",
        "1 OR ",
        "'a'||",
        "::INT",
        "- ",
        "not ",
        "@a",
        "#a",
        "\\a",
        "$a+",
        "'' ",
        "a``",
        "lambda:",
        "a if a else ",
    ];

    /// Sources made of one unit (every ASCII punctuation byte alone, then [`UNITS`]) repeated
    /// as far as [`crate::check_parsed_source`] lets it, each after `prefix`.
    pub fn longest_accepted(prefix: &str) -> Vec<String> {
        let punctuation = (b'!'..=b'~')
            .filter(u8::is_ascii_punctuation)
            .map(|b| (b as char).to_string());
        punctuation
            .chain(UNITS.iter().map(|u| u.to_string()))
            .map(|unit| {
                let accepted =
                    |n: usize| crate::check_parsed_source(&format!("{prefix}{}", unit.repeat(n)));
                // The estimate grows by the same amount per repetition, so the stack limit
                // gives the count directly; other limits are found by bisection below it.
                let per_unit = crate::parser_stack_estimate(&unit.repeat(3))
                    - crate::parser_stack_estimate(&unit.repeat(2));
                let by_size =
                    crate::max_parsed_source_bytes().saturating_sub(prefix.len()) / unit.len();
                let by_stack = crate::max_parser_stack() / per_unit.max(1);
                let top = by_size.min(by_stack);
                let ok = if accepted(top).is_ok() {
                    top
                } else {
                    let (mut ok, mut over) = (0usize, top);
                    while over - ok > 1 {
                        let mid = ok + (over - ok) / 2;
                        if accepted(mid).is_ok() {
                            ok = mid;
                        } else {
                            over = mid;
                        }
                    }
                    ok
                };
                format!("{prefix}{}", unit.repeat(ok))
            })
            .collect()
    }

    /// Runs `parse` over every one of `sources` in a child process, the test binary itself
    /// running `test_name` alone, so that an overflowed stack fails the test instead of
    /// aborting the test runner.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn survive_in_child_process(
        test_name: &str,
        sources: impl FnOnce() -> Vec<String>,
        parse: impl Fn(&str) + Sync,
    ) {
        const CHILD: &str = "WM_REPEATED_TOKENS_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let sources = sources();
            let next = std::sync::atomic::AtomicUsize::new(0);
            // Few threads: each parse of an 8 MB source can hold a large tree.
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
            std::thread::scope(|s| {
                for _ in 0..threads {
                    s.spawn(|| loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(source) = sources.get(i) else { break };
                        eprintln!(
                            "parsing …{:?} ({} bytes)",
                            &source[source.len().saturating_sub(24)..],
                            source.len()
                        );
                        parse(source);
                    });
                }
            });
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([test_name, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "the parser process ended with {:?}; last lines:\n{}",
            out.status,
            stderr.lines().rev().take(5).collect::<Vec<_>>().join("\n")
        );
        assert!(
            stderr.contains("parsing"),
            "the child process ran no parse:\n{stderr}"
        );
    }
}

pub fn to_snake_case(s: &str) -> String {
    s.with_boundaries(&Boundary::defaults())
        .without_boundaries(&Boundary::letter_digit())
        .without_boundaries(&[Boundary::DigitLower])
        .to_case(Case::Snake)
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_snake_case() {
        assert_eq!("s3", to_snake_case("S3"));
        assert_eq!("s3", to_snake_case("s3"));
        assert_eq!("s3_object", to_snake_case("S3Object"));
        assert_eq!("s3object", to_snake_case("S3object"));
        assert_eq!("s3object", to_snake_case("s3object"));
        assert_eq!("abc", to_snake_case("ABC"));
        assert_eq!("aa_bc", to_snake_case("AaBC"));
        assert_eq!("a_b_c", to_snake_case("A_B_C"));
        assert_eq!("s_3", to_snake_case("S_3"));
        assert_eq!("type_name_here", to_snake_case("typeNameHere"));
    }

    #[test]
    fn test_empty_string() {
        assert_eq!(to_snake_case(""), "");
    }

    #[test]
    fn test_single_char_lowercase() {
        assert_eq!(to_snake_case("a"), "a");
    }

    #[test]
    fn test_single_char_uppercase() {
        assert_eq!(to_snake_case("A"), "a");
    }

    #[test]
    fn test_all_uppercase() {
        assert_eq!(to_snake_case("TEST"), "test");
    }

    #[test]
    fn test_all_lowercase() {
        assert_eq!(to_snake_case("test"), "test");
    }

    #[test]
    fn test_mixed_case() {
        assert_eq!(to_snake_case("testCase"), "test_case");
    }

    #[test]
    fn test_mixed_case_with_numbers() {
        assert_eq!(to_snake_case("testCase1"), "test_case1");
        assert_eq!(to_snake_case("Test123Case"), "test123_case");
        // digit followed by lowercase should NOT insert underscore (issue #7934)
        assert_eq!(to_snake_case("Connect2allApi"), "connect2all_api");
        assert_eq!(to_snake_case("Foo2barApi"), "foo2bar_api");
    }

    #[test]
    fn test_numbers_with_hyphen() {
        assert_eq!(to_snake_case("test-3"), "test_3");
    }

    #[test]
    fn test_string_with_spaces() {
        assert_eq!(to_snake_case("This is a Test"), "this_is_a_test");
    }

    #[test]
    fn test_snake_case_input() {
        assert_eq!(to_snake_case("already_snake_case"), "already_snake_case");
    }

    #[test]
    fn test_kebab_case_input() {
        assert_eq!(to_snake_case("already-kebab-case"), "already_kebab_case");
    }

    #[test]
    fn test_mixed_delimiters() {
        assert_eq!(
            to_snake_case("test-Case_with Spaces"),
            "test_case_with_spaces"
        );
    }

    #[test]
    fn test_leading_and_trailing_spaces() {
        assert_eq!(to_snake_case("  test case  "), "test_case");
    }

    #[test]
    fn chains_are_refused_by_their_stack_estimate_not_their_size() {
        let arrows = format!("export const main = {}1;", "x=>".repeat(1000));
        let sums = format!("export const main = 1{};", "+1".repeat(1000));
        assert!(arrows.len() > sums.len());
        let limit = parser_stack_estimate(&sums);
        assert_eq!(check_parser_stack(&sums, limit), Ok(limit));
        let err = check_parser_stack(&arrows, limit).unwrap_err();
        assert!(err.contains("MiB of stack"), "{err}");
        assert!(parser_stack_estimate(&arrows) > 4 * limit);
    }

    #[test]
    fn parsed_source_limits_are_inclusive() {
        let check = |s: &str| check_parsed_source_with(s, 64, 3, 3);
        assert!(check(&"x".repeat(64)).is_ok());
        assert!(check(&"x".repeat(65)).is_err());
        assert!(check("f([{}])").is_ok());
        assert!(check("f([{()}])").is_err());
        assert!(check("((()))(())").is_ok());
        assert!(check("a = - - -b").is_ok());
        assert!(check("a = - - - -b").is_err());
        assert!(check("a = - b; c = - - - d").is_ok());
        assert!(check("not not await x").is_ok());
        assert!(check("not not await typeof x").is_err());
        assert!(check("nothing - notable - awaited").is_ok());
    }
}
