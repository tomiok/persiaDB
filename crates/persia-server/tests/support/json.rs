//! A reader of JSON text, for the tests that assert on the fields of a search response (SPEC §7.5.2). The crate has
//! no JSON dependency of its own: the server passes the embedded API's text through and never parses it, so the
//! tests read it here, with std only. It reads RFC 8259 JSON and panics on anything else: a response that is not
//! JSON fails the test that reads it.

use std::iter::Peekable;
use std::str::Chars;

/// One JSON value. An object keeps its keys in the text's order, which §7.5.2 fixes.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Self>),
    Object(Vec<(String, Self)>),
}

impl Json {
    /// The value `text` holds.
    #[track_caller]
    pub fn parse(text: &str) -> Self {
        let mut chars = text.chars().peekable();
        let value = value(&mut chars);
        blanks(&mut chars);
        assert_eq!(chars.next(), None, "text after the JSON value: {text}");
        value
    }

    /// The value under `key` of an object, if it has the key.
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    /// The value under `key` of an object that has it.
    #[track_caller]
    pub fn at(&self, key: &str) -> &Self {
        self.get(key)
            .unwrap_or_else(|| panic!("no key {key:?} in {self:?}"))
    }

    /// The keys of an object, in the text's order.
    #[track_caller]
    pub fn keys(&self) -> Vec<&str> {
        match self {
            Self::Object(entries) => entries.iter().map(|(name, _)| name.as_str()).collect(),
            other => panic!("not an object: {other:?}"),
        }
    }

    /// The items of an array.
    #[track_caller]
    pub fn list(&self) -> &[Self] {
        match self {
            Self::List(items) => items,
            other => panic!("not an array: {other:?}"),
        }
    }

    /// The text of a string.
    #[track_caller]
    pub fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            other => panic!("not a string: {other:?}"),
        }
    }

    /// The value of a number.
    #[track_caller]
    pub fn number(&self) -> f64 {
        match self {
            Self::Number(number) => *number,
            other => panic!("not a number: {other:?}"),
        }
    }

    /// The value of `true` or `false`.
    #[track_caller]
    pub fn bool(&self) -> bool {
        match self {
            Self::Bool(value) => *value,
            other => panic!("not a boolean: {other:?}"),
        }
    }
}

fn blanks(chars: &mut Peekable<Chars<'_>>) {
    while chars
        .next_if(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
        .is_some()
    {}
}

#[track_caller]
fn expect(chars: &mut Peekable<Chars<'_>>, word: &str) {
    for expected in word.chars() {
        assert_eq!(chars.next(), Some(expected), "in {word:?}");
    }
}

#[track_caller]
fn value(chars: &mut Peekable<Chars<'_>>) -> Json {
    blanks(chars);
    match chars.peek().copied() {
        Some('{') => {
            chars.next();
            let mut entries = Vec::new();
            blanks(chars);
            if chars.next_if_eq(&'}').is_some() {
                return Json::Object(entries);
            }
            loop {
                blanks(chars);
                let key = string(chars);
                blanks(chars);
                expect(chars, ":");
                entries.push((key, value(chars)));
                blanks(chars);
                match chars.next() {
                    Some(',') => {}
                    Some('}') => return Json::Object(entries),
                    other => panic!("in an object: {other:?}"),
                }
            }
        }
        Some('[') => {
            chars.next();
            let mut items = Vec::new();
            blanks(chars);
            if chars.next_if_eq(&']').is_some() {
                return Json::List(items);
            }
            loop {
                items.push(value(chars));
                blanks(chars);
                match chars.next() {
                    Some(',') => {}
                    Some(']') => return Json::List(items),
                    other => panic!("in an array: {other:?}"),
                }
            }
        }
        Some('"') => Json::Text(string(chars)),
        Some('t') => {
            expect(chars, "true");
            Json::Bool(true)
        }
        Some('f') => {
            expect(chars, "false");
            Json::Bool(false)
        }
        Some('n') => {
            expect(chars, "null");
            Json::Null
        }
        Some(_) => {
            let mut number = String::new();
            while let Some(c) =
                chars.next_if(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))
            {
                number.push(c);
            }
            Json::Number(
                number
                    .parse()
                    .unwrap_or_else(|_| panic!("not a number: {number:?}")),
            )
        }
        None => panic!("the text ended where a value starts"),
    }
}

/// Four hex digits of a `\u` escape.
#[track_caller]
fn unit(chars: &mut Peekable<Chars<'_>>) -> u32 {
    let digits: String = chars.take(4).collect();
    assert_eq!(digits.len(), 4, "a \\u escape cut short");
    u32::from_str_radix(&digits, 16).unwrap_or_else(|_| panic!("not hex: {digits:?}"))
}

#[track_caller]
fn string(chars: &mut Peekable<Chars<'_>>) -> String {
    expect(chars, "\"");
    let mut text = String::new();
    loop {
        match chars.next() {
            Some('"') => return text,
            Some('\\') => match chars.next() {
                Some('"') => text.push('"'),
                Some('\\') => text.push('\\'),
                Some('/') => text.push('/'),
                Some('b') => text.push('\u{8}'),
                Some('f') => text.push('\u{c}'),
                Some('n') => text.push('\n'),
                Some('r') => text.push('\r'),
                Some('t') => text.push('\t'),
                Some('u') => {
                    let mut code = unit(chars);
                    // A character outside the basic plane is two escapes, a surrogate pair.
                    if (0xD800..0xDC00).contains(&code) {
                        expect(chars, "\\u");
                        let low = unit(chars);
                        assert!((0xDC00..0xE000).contains(&low), "a lone surrogate");
                        code = 0x1_0000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                    }
                    text.push(char::from_u32(code).unwrap_or_else(|| panic!("U+{code:04X}")));
                }
                other => panic!("an escape that JSON does not have: {other:?}"),
            },
            Some(c) => text.push(c),
            None => panic!("the text ended inside a string"),
        }
    }
}
