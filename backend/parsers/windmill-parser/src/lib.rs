/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use std::mem::discriminant;

use convert_case::{Boundary, Case, Casing};
use serde::Serialize;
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

#[derive(Serialize, Debug, PartialEq, Default)]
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

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all(serialize = "lowercase"))]
pub struct ObjectProperty {
    pub key: String,
    pub typ: Box<Typ>,
}

impl ObjectProperty {
    pub fn new(key: String, typ: Box<Typ>) -> ObjectProperty {
        ObjectProperty { key, typ }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ObjectType {
    pub name: Option<String>,
    pub props: Option<Vec<ObjectProperty>>,
}

impl ObjectType {
    pub fn new(name: Option<String>, props: Option<Vec<ObjectProperty>>) -> ObjectType {
        ObjectType { name, props }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all(serialize = "lowercase"))]
pub struct OneOfVariant {
    pub label: String,
    pub properties: Vec<ObjectProperty>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all(serialize = "lowercase"))]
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

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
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

fn max_parser_stack() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| env_limit("PARSER_MAX_STACK_BYTES", MAX_PARSER_STACK_BYTES))
}

/// An upper bound of the stack a release build needs to parse `source` and walk its tree. Each
/// level of recursion consumes at least one token, so the cost of every token that can open one
/// is summed. Weights are twice the most stack one level was measured to take, per shape and
/// parser: `A<A<…` and `x=>x=>…` about 2.4 KiB, `a=a=…` 460 B, `f()()…` 420 B, `a?a:a?…`
/// 260 B, `a.b.b…` and `a+a+…` under 100 B.
fn parser_stack_estimate(source: &str) -> usize {
    let mut cost = 0usize;
    let mut prev_word = false;
    for &b in source.as_bytes() {
        let word = b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
        cost += match b {
            _ if word => {
                if prev_word {
                    0
                } else {
                    512
                }
            }
            b'<' | b'=' => 5 * 1024,
            b'(' | b'?' | b'*' => 1024,
            b'.' | b'+' | b'-' | b'/' | b'%' | b'&' | b'|' | b'^' | b'!' | b'~' | b',' | b':'
            | b';' | b'[' | b'{' | b'@' => 512,
            _ => 0,
        };
        prev_word = word;
    }
    cost
}

fn check_parser_stack(source: &str, max_stack: usize) -> Result<usize, String> {
    let estimate = parser_stack_estimate(source);
    if estimate > max_stack {
        return Err(format!(
            "parsing the script could take up to {} MiB of stack, over the limit of \
             {} MiB (raise it with the PARSER_MAX_STACK_BYTES environment variable)",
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
             from (raise it with the PARSER_MAX_SOURCE_BYTES environment variable)",
            source.len()
        ));
    }
    if bracket_nesting_exceeds(source, max_nesting) {
        return Err(format!(
            "the script nests brackets more than {max_nesting} levels deep (raise the limit with \
             the PARSER_MAX_BRACKET_NESTING environment variable)"
        ));
    }
    if prefix_operator_run_exceeds(source, max_prefix_run) {
        return Err(format!(
            "the script chains more than {max_prefix_run} prefix operators in a row (raise the \
             limit with the PARSER_MAX_PREFIX_OPERATOR_RUN environment variable)"
        ));
    }
    Ok(())
}

/// Runs `parse` over `source` after [`check_parsed_source`], on a thread whose stack covers
/// [`parser_stack_estimate`]. Parsers, the walks over their trees and dropping them recurse once
/// per nesting level or chained operator of the source, a depth the script's author controls,
/// and overflowing a stack aborts the whole process. The stack is reserved, not committed, so a
/// shallow source costs no more than usual.
#[cfg(not(target_arch = "wasm32"))]
pub fn with_parser_stack<T: Send>(
    source: &str,
    parse: impl FnOnce() -> T + Send,
) -> Result<T, String> {
    // Unoptimized builds spend several times more stack per level.
    const DEBUG_FACTOR: usize = if cfg!(debug_assertions) { 4 } else { 1 };
    const MIN_STACK: usize = 64 * 1024 * 1024;
    check_parsed_source_with(
        source,
        max_parsed_source_bytes(),
        max_bracket_nesting(),
        max_prefix_operator_run(),
    )?;
    let stack = check_parser_stack(source, max_parser_stack())?
        .saturating_mul(DEBUG_FACTOR)
        .max(MIN_STACK);
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("signature-parser".to_string())
            .stack_size(stack)
            .spawn_scoped(scope, parse)
            .map_err(|e| format!("cannot start the signature parser: {e}"))?;
        handle
            .join()
            .map_err(|payload| std::panic::resume_unwind(payload))
    })
}

#[cfg(target_arch = "wasm32")]
pub fn with_parser_stack<T: Send>(
    source: &str,
    parse: impl FnOnce() -> T + Send,
) -> Result<T, String> {
    check_parsed_source(source)?;
    Ok(parse())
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
        assert!(err.contains("PARSER_MAX_STACK_BYTES"), "{err}");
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
