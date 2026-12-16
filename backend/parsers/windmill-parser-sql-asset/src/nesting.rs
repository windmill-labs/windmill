use sqlparser::{keywords::Keyword, tokenizer::Token};

/// The largest nesting cost (see [`nesting_cost`]) of a statement handed to the parser.
pub(crate) const MAX_NESTING_COST: usize = 24;

/// How much a keyword that leads an expression adds to the level it opens. The parser tries such
/// an expression speculatively and, when that fails, parses the same tokens again as a plain name
/// or function call, so each of these levels nested inside another doubles the time a statement
/// that fails at its bottom takes (`POSITION` triples it).
fn reparse_weight(keyword: Keyword) -> usize {
    match keyword {
        Keyword::POSITION => 2,
        Keyword::CASE
        | Keyword::CAST
        | Keyword::TRY_CAST
        | Keyword::SAFE_CAST
        | Keyword::CONVERT
        | Keyword::TRY_CONVERT
        | Keyword::CEIL
        | Keyword::FLOOR
        | Keyword::SUBSTR
        | Keyword::SUBSTRING
        | Keyword::OVERLAY
        | Keyword::TRIM
        | Keyword::EXTRACT
        | Keyword::INTERVAL
        | Keyword::NOT
        | Keyword::EXISTS
        | Keyword::ARRAY
        | Keyword::STRUCT
        | Keyword::MAP
        | Keyword::MATCH
        | Keyword::CURRENT_DATE
        | Keyword::CURRENT_TIME
        | Keyword::CURRENT_TIMESTAMP
        | Keyword::LOCALTIME
        | Keyword::LOCALTIMESTAMP => 1,
        _ => 0,
    }
}

struct Level {
    weight: usize,
    case: bool,
    /// Speculative parses opened at this level without a bracket of their own since its last
    /// comma: a named argument (`(name =`, `, name :=`) and a lambda (`(x) ->`).
    extra: usize,
    /// `NOT`, `INTERVAL` and unary `+`/`-` whose operand is still open: it runs to the next `AND`, `OR`, comma,
    /// clause keyword or the end of this level, and is parsed again if it fails.
    prefix: usize,
}

impl Level {
    fn new(weight: usize, case: bool) -> Self {
        Level { weight, case, extra: 0, prefix: 0 }
    }

    fn cost(&self) -> usize {
        self.weight + self.extra + self.prefix
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Seen {
    Opening,
    Closing,
    Comma,
    Name,
    Value,
    Other,
}

/// The deepest point of any statement in `tokens`, counting each open bracket and `CASE` as one,
/// plus the reparse weight of the keyword that leads it, plus the weight of each named argument,
/// parenthesized lambda, `NOT`, `INTERVAL` and unary sign open in it. A statement that fails to parse takes time
/// exponential in this cost, however short it is; one that parses takes linear time. Strings,
/// quoted names and comments are single tokens, so brackets inside them do not count.
pub(crate) fn nesting_cost(tokens: &[Token]) -> usize {
    let mut levels = vec![Level::new(0, false)];
    let mut cost = 0usize;
    let mut deepest = 0usize;
    let mut lead = 0usize;
    // The two significant tokens before this one, most recent first.
    let mut seen = [Seen::Other, Seen::Other];
    for token in tokens {
        let mut now = Seen::Other;
        let mut next_lead = 0;
        match token {
            Token::Whitespace(_) => continue,
            Token::LParen | Token::LBracket | Token::LBrace => {
                let weight = 1 + lead;
                cost += weight;
                levels.push(Level::new(weight, false));
                now = Seen::Opening;
            }
            Token::RParen | Token::RBracket | Token::RBrace => {
                while levels.len() > 1 {
                    let level = levels.pop().unwrap();
                    cost -= level.cost();
                    if !level.case {
                        break;
                    }
                }
                now = Seen::Closing;
            }
            Token::Comma => {
                let level = levels.last_mut().unwrap();
                cost -= level.extra + level.prefix;
                level.extra = 0;
                level.prefix = 0;
                now = Seen::Comma;
            }
            Token::SemiColon => {
                levels.truncate(1);
                levels[0] = Level::new(0, false);
                cost = 0;
            }
            Token::Eq | Token::Assignment | Token::RArrow
                if seen[0] == Seen::Name && matches!(seen[1], Seen::Opening | Seen::Comma) =>
            {
                levels.last_mut().unwrap().extra += 2;
                cost += 2;
            }
            // `(x) -> (x) -> …` doubles per arrow without nesting any bracket.
            Token::Arrow if seen[0] == Seen::Closing => {
                levels.last_mut().unwrap().extra += 2;
                cost += 2;
            }
            Token::Word(w) if w.quote_style.is_none() && w.keyword == Keyword::CASE => {
                let weight = 1 + reparse_weight(Keyword::CASE);
                cost += weight;
                levels.push(Level::new(weight, true));
            }
            Token::Word(w) if w.quote_style.is_none() && w.keyword == Keyword::END => {
                if levels.len() > 1 && levels.last().unwrap().case {
                    let level = levels.pop().unwrap();
                    cost -= level.cost();
                }
            }
            Token::Word(w)
                if w.quote_style.is_none()
                    && matches!(w.keyword, Keyword::NOT | Keyword::INTERVAL) =>
            {
                let weight = 1 + reparse_weight(w.keyword);
                levels.last_mut().unwrap().prefix += weight;
                cost += weight;
            }
            Token::Word(w)
                if w.quote_style.is_none()
                    && matches!(
                        w.keyword,
                        Keyword::AND
                            | Keyword::OR
                            | Keyword::WHEN
                            | Keyword::THEN
                            | Keyword::ELSE
                            | Keyword::AS
                            | Keyword::SELECT
                            | Keyword::FROM
                            | Keyword::WHERE
                            | Keyword::ON
                            | Keyword::HAVING
                    ) =>
            {
                let level = levels.last_mut().unwrap();
                cost -= level.prefix;
                level.prefix = 0;
            }
            Token::Plus | Token::Minus
                if !matches!(seen[0], Seen::Name | Seen::Value | Seen::Closing) =>
            {
                levels.last_mut().unwrap().prefix += 2;
                cost += 2;
            }
            Token::Number(..)
            | Token::Char(_)
            | Token::SingleQuotedString(_)
            | Token::DoubleQuotedString(_)
            | Token::DollarQuotedString(_)
            | Token::Placeholder(_) => now = Seen::Value,
            Token::Word(w) => {
                now = Seen::Name;
                if w.quote_style.is_none() {
                    next_lead = reparse_weight(w.keyword);
                }
            }
            _ => {}
        }
        lead = next_lead;
        seen = [now, seen[0]];
        deepest = deepest.max(cost);
    }
    deepest
}
