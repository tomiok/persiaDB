//! The nesting bound of the request and filter JSON readers (SPEC §7.1.2, §7.1.4; ROADMAP 13.0.32).
//!
//! `serde_json` refuses the 128th array or object open at once, with an error that only its message tells from any
//! other syntax error, and no error's text is matched. A filter nested 125 `not`s deep in a request therefore answered
//! as a filter past `max_depth` (SPEC §7.1.3) and one of 126 as text that is not a request. So these two readers count
//! the nesting themselves and stop one array or object earlier, where they still know what they refuse: nesting of
//! filters, which is a filter past `max_depth`, or anything else, which is text of another shape as at every depth.
//! `serde_json`'s bound stays behind it, as the stack's backstop.
//!
//! The count is also what bounds the filter parser, which recurses on the value read before `max_depth` is checked:
//! it never sees a value nested deeper than [`MAX_JSON_NESTING`].

use std::cell::Cell;

use serde::de::DeserializeSeed;
use serde_json::Value as J;

use super::QueryLimits;
use crate::document::json::{Container, Nesting, StrictSeed};

/// The most arrays and objects a request's or a filter's JSON has open at once, counted from the text's root (SPEC
/// §7.1.2): the reader refuses the 127th, one before `serde_json` would refuse its 128th.
pub(crate) const MAX_JSON_NESTING: usize = 126;

/// The message of the refusal, where it is a syntax error: the reader's own, stating [`MAX_JSON_NESTING`].
const TOO_NESTED: &str = "nested deeper than 126 arrays and objects";

/// What a text holds at its root.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Root {
    /// A request (SPEC §7.1.4): its `filter` and `soft_filter` each take a filter.
    Request,
    /// A filter (SPEC §7.1.2).
    Filter,
}

/// Why [`read`] did not read a text.
#[derive(Debug)]
pub(crate) enum Unread {
    /// Nested past [`MAX_JSON_NESTING`] on a path of filter nesting: a filter nested deeper than `limit` levels, as
    /// [`super::QueryError::TooDeep`] states it.
    TooDeep {
        /// The smaller of `max_depth` and the levels the filter is certainly nested deeper than.
        limit: usize,
    },
    /// Anything else, with its message: malformed text, a repeated key, text after the value, or nesting past the
    /// bound that is not filter nesting.
    Syntax(String),
}

/// Reads `json` as one strict JSON value (no key repeated at any level, nothing after it but whitespace) nested at
/// most [`MAX_JSON_NESTING`] arrays and objects deep.
///
/// The reader stops at the first fault it meets, in text order: text that is malformed after the 127th array or
/// object opened is refused for the nesting, and text malformed before it for its syntax.
///
/// The limit [`Unread::TooDeep`] names keeps "nested deeper than `limit` levels" true whatever `max_depth` is: it is
/// the smaller of `max_depth` and the levels proven when the reader stops ([`Place`]), and a filter nested deeper than
/// the larger of two numbers is nested deeper than the smaller. 126 arrays and objects of filter nesting are at least
/// 62 levels (a level is at most an object and an array, and a request's own object is one of the 126), so at the
/// default `max_depth` of 32 the limit named is always `max_depth`.
pub(crate) fn read(json: &str, root: Root, limits: &QueryLimits) -> Result<J, Unread> {
    // The side channel: `serde`'s error type carries a message only, so the seed writes here what it refused.
    let proven = Cell::new(None);
    let seed = StrictSeed(Counted {
        open: 0,
        place: match root {
            Root::Request => Place::Request,
            Root::Filter => Place::Filter(0),
        },
        proven: &proven,
    });
    let mut text = serde_json::Deserializer::from_str(json);
    // As `serde_json::from_str`: the value, then the end of the text.
    let value = seed
        .deserialize(&mut text)
        .and_then(|value| text.end().map(|()| value));
    value.map_err(|e| match proven.get() {
        Some(levels) => Unread::TooDeep {
            limit: limits.max_depth.min(levels),
        },
        None => Unread::Syntax(e.to_string()),
    })
}

/// What the text is expected to hold at a value, which says whether an array or an object opening there is filter
/// nesting. The number each such place carries is a count of levels the filter is certainly nested deeper than once
/// the array or object opens (SPEC §7.1.3: a leaf is 1, a node one more than its deepest child).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// The root of a request: an object whose `filter` and `soft_filter` take a filter.
    Request,
    /// A filter: an object here is one, a level below the `not`, `and` and `or` nodes open above it, which the number
    /// counts.
    Filter(usize),
    /// The list of an `and` or `or` node: an array here is one. The node is open and may be empty, so the number does
    /// not count it: it is one level below the nodes above it, which is all an empty list proves.
    List(usize),
    /// The `[field, value]` of a `term`, `terms` or `range`: an array here is the leaf's own, and so is the array of
    /// values (`terms`) or the object of bounds (`range`) in it, if `holds` names one. The number counts the nodes
    /// above the leaf, which is open.
    Pair {
        above: usize,
        holds: Option<Container>,
    },
    /// Inside a leaf's pair: the array of values of a `terms` or the object of bounds of a `range`, as `is` says.
    Held { above: usize, is: Container },
    /// Anything else, for good: the value of another key, an array where an object is expected or an object where an
    /// array is, and everything inside those.
    Other,
}

impl Place {
    /// The levels the filter is certainly nested deeper than if `container` opens here: `None` unless it is filter
    /// nesting.
    fn proves(self, container: Container) -> Option<usize> {
        match (self, container) {
            (Self::Filter(above), Container::Object)
            | (Self::List(above) | Self::Pair { above, .. }, Container::Array) => Some(above),
            (Self::Held { above, is }, container) if is == container => Some(above),
            _ => None,
        }
    }

    /// The place of an element of the array open here.
    fn element(self) -> Self {
        match self {
            // A filter in the list is a level below the list's node.
            Self::List(above) => Self::Filter(above.saturating_add(1)),
            Self::Pair {
                above,
                holds: Some(is),
            } => Self::Held { above, is },
            _ => Self::Other,
        }
    }

    /// The place of the value of `key` of the object open here.
    fn value_of(self, key: &str) -> Self {
        match (self, key) {
            (Self::Request, "filter" | "soft_filter") => Self::Filter(0),
            (Self::Filter(above), "not") => Self::Filter(above.saturating_add(1)),
            (Self::Filter(above), "and" | "or") => Self::List(above),
            (Self::Filter(above), "term") => Self::Pair { above, holds: None },
            (Self::Filter(above), "terms") => Self::Pair {
                above,
                holds: Some(Container::Array),
            },
            (Self::Filter(above), "range") => Self::Pair {
                above,
                holds: Some(Container::Object),
            },
            _ => Self::Other,
        }
    }
}

/// The seed's state: how many arrays and objects are open above a value, what the text is expected to hold there, and
/// where to write what a refusal proves.
#[derive(Debug, Clone, Copy)]
struct Counted<'a> {
    open: usize,
    place: Place,
    proven: &'a Cell<Option<usize>>,
}

impl Counted<'_> {
    fn inside(self, place: Place) -> Self {
        Self {
            open: self.open.saturating_add(1),
            place,
            proven: self.proven,
        }
    }
}

impl Nesting for Counted<'_> {
    fn open(self, container: Container) -> Result<(), &'static str> {
        if self.open < MAX_JSON_NESTING {
            return Ok(());
        }
        // Written only for filter nesting: the caller answers `TooDeep` when it finds a count, and otherwise the
        // syntax error with this message.
        self.proven.set(self.place.proves(container));
        Err(TOO_NESTED)
    }

    fn element(self) -> Self {
        self.inside(self.place.element())
    }

    fn value_of(self, key: &str) -> Self {
        self.inside(self.place.value_of(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(max_depth: usize) -> QueryLimits {
        QueryLimits {
            max_depth,
            ..QueryLimits::default()
        }
    }

    /// `depth` arrays, one inside the other.
    fn arrays(depth: usize) -> String {
        format!("{}{}", "[".repeat(depth), "]".repeat(depth))
    }

    #[test]
    fn the_message_states_the_bound() {
        assert_eq!(
            TOO_NESTED,
            format!("nested deeper than {MAX_JSON_NESTING} arrays and objects")
        );
    }

    #[test]
    fn the_bound_is_one_under_the_json_readers_own() {
        // `serde_json` reads 127 nested arrays and refuses 128: this reader's bound has to be met first.
        assert!(serde_json::from_str::<J>(&arrays(MAX_JSON_NESTING + 1)).is_ok());
        assert!(serde_json::from_str::<J>(&arrays(MAX_JSON_NESTING + 2)).is_err());
        for root in [Root::Request, Root::Filter] {
            assert!(read(&arrays(MAX_JSON_NESTING), root, &limits(32)).is_ok());
            let refused = read(&arrays(MAX_JSON_NESTING + 1), root, &limits(32));
            let Err(Unread::Syntax(message)) = refused else {
                panic!("{refused:?}");
            };
            assert!(message.starts_with(TOO_NESTED), "{message}");
        }
    }

    #[test]
    fn a_refusal_names_the_smaller_of_max_depth_and_the_levels_proven() {
        // 126 `not`s are open above the 127th object: the filter is nested deeper than 126 levels.
        let nots = "{\"not\":".repeat(MAX_JSON_NESTING + 1);
        for (max_depth, named) in [(0, 0), (32, 32), (126, 126), (127, 126), (usize::MAX, 126)] {
            let refused = read(&nots, Root::Filter, &limits(max_depth));
            assert!(
                matches!(refused, Err(Unread::TooDeep { limit }) if limit == named),
                "{max_depth}: {refused:?}"
            );
        }
        // Alone, the 127th is the object of a 64th `and`, under 63 of them.
        let ands = "{\"and\":[".repeat(MAX_JSON_NESTING / 2);
        let refused = read(
            &format!("{ands}{{\"and\":["),
            Root::Filter,
            &limits(usize::MAX),
        );
        assert!(
            matches!(refused, Err(Unread::TooDeep { limit: 63 })),
            "{refused:?}"
        );
        // In a request, it is the list of the 63rd `and`, which may be empty and so is not counted.
        let refused = read(
            &format!("{{\"filter\":{ands}"),
            Root::Request,
            &limits(usize::MAX),
        );
        assert!(
            matches!(refused, Err(Unread::TooDeep { limit: 62 })),
            "{refused:?}"
        );
    }

    #[test]
    fn a_place_is_filter_nesting_or_other_for_good() {
        let (array, object) = (Container::Array, Container::Object);
        let request = Place::Request;
        assert_eq!(request.proves(object), None);
        assert_eq!(request.value_of("q"), Place::Other);
        assert_eq!(request.element(), Place::Other);
        for key in ["filter", "soft_filter"] {
            assert_eq!(request.value_of(key), Place::Filter(0));
        }
        let filter = Place::Filter(7);
        assert_eq!(
            (filter.proves(object), filter.proves(array)),
            (Some(7), None)
        );
        assert_eq!(filter.value_of("not"), Place::Filter(8));
        assert_eq!(filter.element(), Place::Other);
        for key in ["and", "or"] {
            let list = filter.value_of(key);
            assert_eq!(list, Place::List(7));
            assert_eq!((list.proves(array), list.proves(object)), (Some(7), None));
            assert_eq!(list.element(), Place::Filter(8));
            assert_eq!(list.value_of("not"), Place::Other);
        }
        // A leaf's own arrays and objects, and nothing nested further.
        let term = filter.value_of("term");
        assert_eq!((term.proves(array), term.proves(object)), (Some(7), None));
        assert_eq!(term.element(), Place::Other);
        for (key, held, other) in [("terms", array, object), ("range", object, array)] {
            let pair = filter.value_of(key);
            assert_eq!((pair.proves(array), pair.proves(object)), (Some(7), None));
            let inside = pair.element();
            assert_eq!((inside.proves(held), inside.proves(other)), (Some(7), None));
            assert_eq!(inside.element(), Place::Other);
            assert_eq!(inside.value_of("lte"), Place::Other);
            assert_eq!(pair.value_of("not"), Place::Other);
        }
        for key in ["exists", "nor", "filter", ""] {
            assert_eq!(filter.value_of(key), Place::Other);
        }
        let other = Place::Other;
        assert_eq!((other.proves(array), other.proves(object)), (None, None));
        assert_eq!(other.value_of("not"), Place::Other);
        assert_eq!(other.value_of("filter"), Place::Other);
        assert_eq!(other.element(), Place::Other);
    }
}
