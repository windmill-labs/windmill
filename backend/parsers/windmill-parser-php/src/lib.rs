use serde_json::Value;
use windmill_parser::{to_snake_case, Arg, MainArgSignature, ObjectType, Typ};

use php_parser_rs::lexer::{
    token::{OpenTagKind, Token, TokenKind},
    Lexer,
};
use php_parser_rs::parser::{
    self,
    ast::{
        data_type::Type,
        functions::{FunctionParameterList, FunctionStatement},
        literals::Literal,
        Expression, Statement,
    },
};

fn parse_php_type(e: Type) -> Typ {
    match e {
        Type::Float(_) => Typ::Float,
        Type::Boolean(_) => Typ::Bool,
        Type::Integer(_) => Typ::Int,
        Type::String(_) => Typ::Str(None),
        Type::Array(_) => Typ::List(Box::new(Typ::Str(None))),
        Type::Object(_) => Typ::Object(ObjectType::new(None, Some(vec![]))),
        Type::Named(_, name) => Typ::Resource(to_snake_case(name.to_string().as_ref())),
        _ => Typ::Unknown,
    }
}

fn parse_default_expr(e: Expression) -> Option<Value> {
    match e {
        Expression::Literal(l) => match l {
            Literal::String(s) => Some(Value::String(s.value.to_string())),
            Literal::Integer(i) => match i.value.to_string().parse() {
                Ok(i) => Some(Value::Number(i)),
                Err(_) => None,
            },
            Literal::Float(f) => match f.value.to_string().parse() {
                Ok(i) => Some(Value::Number(i)),
                Err(_) => None,
            },
        },
        Expression::Bool(b) => Some(Value::Bool(b.value)),
        _ => None,
    }
}

/// Most tokens the header of the entrypoint or the preprocessor (`function name(…): type`) may
/// hold. php-parser-rs spends up to about 21 KiB of stack per nesting level, so only these
/// headers are parsed, and their size bounds the depth it reaches.
const MAX_FUNCTION_HEADER_TOKENS: usize = 2048;
/// Stack one header token may take in a release build, at twice the most measured per level.
const HEADER_TOKEN_STACK_BYTES: usize = 48 * 1024;

/// The tokens of a program made of the headers of the top-level functions named `names`,
/// each with an empty body, in source order. The lexer is iterative; statements nested in
/// braces and everything after a `namespace` declaration are not top-level and are skipped.
fn top_level_function_headers(code: &str, names: &[&str]) -> anyhow::Result<(Vec<Token>, usize)> {
    let tokens = Lexer::new()
        .tokenize(code)
        .map_err(|e| anyhow::anyhow!("Error parsing code: {e}"))?;
    let tokens: Vec<&Token> = tokens
        .iter()
        .filter(|t| {
            !matches!(
                t.kind,
                TokenKind::SingleLineComment
                    | TokenKind::MultiLineComment
                    | TokenKind::HashMarkComment
                    | TokenKind::DocumentComment
            )
        })
        .collect();
    let token =
        |kind: TokenKind, value: &str| Token { kind, value: value.into(), ..Default::default() };
    let mut program = vec![token(TokenKind::OpenTag(OpenTagKind::Full), "<?php")];
    let mut deepest = 0usize;
    let mut found: Vec<String> = vec![];
    let (mut braces, mut i) = (0usize, 0usize);
    while i < tokens.len() {
        match tokens[i].kind {
            TokenKind::LeftBrace | TokenKind::DollarLeftBrace => braces += 1,
            TokenKind::RightBrace => braces = braces.saturating_sub(1),
            TokenKind::Namespace if braces == 0 => break,
            TokenKind::Function if braces == 0 => {
                let mut j = i + 1;
                if tokens
                    .get(j)
                    .is_some_and(|t| t.kind == TokenKind::Ampersand)
                {
                    j += 1;
                }
                let name = tokens
                    .get(j)
                    .filter(|t| t.kind == TokenKind::Identifier)
                    .map(|t| t.value.to_string());
                if let Some(name) = name.filter(|n| names.contains(&n.as_str())) {
                    let mut parens = 0usize;
                    let mut end = None;
                    for (k, t) in tokens.iter().enumerate().skip(j + 1) {
                        match t.kind {
                            TokenKind::LeftParen => parens += 1,
                            TokenKind::RightParen => parens = parens.saturating_sub(1),
                            TokenKind::LeftBrace if parens == 0 => {
                                end = Some(k);
                                break;
                            }
                            TokenKind::SemiColon if parens == 0 => break,
                            _ => {}
                        }
                    }
                    if let Some(end) = end {
                        let header = end - i;
                        if header > MAX_FUNCTION_HEADER_TOKENS {
                            anyhow::bail!(
                                "Error parsing code: the header of `{name}` is too large to \
                                 parse (over {MAX_FUNCTION_HEADER_TOKENS} tokens)"
                            );
                        }
                        if !found.contains(&name) {
                            found.push(name);
                            deepest = deepest.max(header);
                            program.extend(tokens[i..end].iter().map(|t| (*t).clone()));
                            program.push(token(TokenKind::LeftBrace, "{"));
                            program.push(token(TokenKind::RightBrace, "}"));
                        }
                        braces += 1;
                        i = end + 1;
                        continue;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    program.push(Token::default());
    Ok((program, deepest))
}

pub fn parse_php_signature(
    code: &str,
    override_entrypoint: Option<String>,
) -> anyhow::Result<MainArgSignature> {
    let entrypoint_fn_name = override_entrypoint.unwrap_or("main".to_string());
    let (program, deepest) =
        top_level_function_headers(code, &[entrypoint_fn_name.as_str(), "preprocessor"])?;
    let ast = windmill_parser::with_parser_stack_estimate(
        code,
        deepest * HEADER_TOKEN_STACK_BYTES,
        || parser::construct(&program).map_err(|e| e.to_string()),
    )
    .map_err(anyhow::Error::msg)?
    .map_err(|e| anyhow::anyhow!("Error parsing code: {e}"))?;

    let mut entrypoint_params = None;
    let mut has_preprocessor = None;
    for node in ast.into_iter() {
        match node {
            Statement::Function(FunctionStatement {
                name,
                parameters: FunctionParameterList { parameters, .. },
                ..
            }) => {
                let fn_name = name.to_string();

                if has_preprocessor.is_none() && fn_name == "preprocessor" {
                    has_preprocessor = Some(true);
                }

                if entrypoint_params.is_none() && fn_name == entrypoint_fn_name {
                    entrypoint_params = Some(parameters);
                }

                if has_preprocessor.is_some() && entrypoint_params.is_some() {
                    break;
                }
            }
            _ => {}
        };
    }

    if let Some(params) = entrypoint_params {
        let args = params
            .into_iter()
            .map(|x| {
                let typ = x.data_type.map_or(Typ::Unknown, |e| parse_php_type(e));
                let default = x.default.map_or(None, |e| parse_default_expr(e));
                Arg {
                    otyp: None,
                    name: x.name.to_string().trim_start_matches('$').to_string(),
                    typ,
                    has_default: default.is_some(),
                    default,
                    oidx: None,
                otyp_inferred: false,
                }
            })
            .collect();

        Ok(MainArgSignature {
            star_args: false,
            star_kwargs: false,
            args,
            auto_kind: None,
            has_preprocessor,
            ..Default::default()
        })
    } else {
        Ok(MainArgSignature {
            star_args: false,
            star_kwargs: false,
            args: vec![],
            auto_kind: Some("lib".to_string()),
            has_preprocessor,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {

    use serde_json::Number;

    use super::*;

    #[test]
    fn test_parse_php_sig() -> anyhow::Result<()> {
        let code = "
<?php

class Stripe {}

function main(string $input1 = \"hey\", bool $input2 = false, int $input3 = 3, float $input4 = 4.5, Stripe $resource) {
    echo 'hello';
}

";
        assert_eq!(
            parse_php_signature(code, None)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        otyp: None,
                        name: "input1".to_string(),
                        typ: Typ::Str(None),
                        has_default: true,
                        default: Some(Value::String("hey".to_string())),
                        oidx: None,
                    otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "input2".to_string(),
                        typ: Typ::Bool,
                        has_default: true,
                        default: Some(Value::Bool(false)),
                        oidx: None,
                    otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "input3".to_string(),
                        typ: Typ::Int,
                        has_default: true,
                        default: Some(Value::Number(Number::from(3))),
                        oidx: None,
                    otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "input4".to_string(),
                        typ: Typ::Float,
                        has_default: true,
                        default: Some(Value::Number(Number::from_f64(f64::from(4.5)).unwrap())),
                        oidx: None,
                    otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "resource".to_string(),
                        typ: Typ::Resource("stripe".to_string()),
                        has_default: false,
                        default: None,
                        oidx: None,
                    otyp_inferred: false,
                    }
                ],
                auto_kind: None,
                has_preprocessor: None,
                ..Default::default()
            }
        );

        Ok(())
    }
}
