//! Structural check of an FST payload (`TermDict`, `IdMap`; SPEC §5.3 "Framing", §5.3.1, §5.3.6) before the `fst`
//! crate touches it.
//!
//! `fst` 0.4.7 trusts its input: `fst::Map::new` checks the header and little else (it never checks the root
//! address unless it is 0, nor the checksum), and its node parser (`raw/node.rs`) indexes, slices, subtracts and
//! unpacks without bounds checks. A payload with a valid section CRC but crafted bytes makes it panic, and a
//! transition address that wraps around (`end - delta`) points back up the graph, so a stream could run forever. So
//! [`check`] parses the payload itself, with checked arithmetic and `get`, the way `fst` will, and rejects anything
//! `fst` could not read safely (SPEC §5.3 "Framing").
//!
//! The writer (`fst::MapBuilder`) lays nodes out back to back from the end of the 16-byte header to the root, the
//! last one, and every transition points at the last byte (the state byte) of a node written before. [`check`]
//! requires exactly that: it walks the nodes down from the root, each node's first byte following the previous
//! node's last, until it reaches the header, so it parses every node once without following transitions; then it
//! goes back up the nodes (by ascending address, children first) to check every transition target and add up keys,
//! output sums and path lengths.
//!
//! Why `fst` cannot panic afterwards: every `fst` operation the reader uses (`Map::get`, `Map::len`, `Map::stream`,
//! `Map::search` with an automaton and range bounds, as `TermIndex` and `Segment::docid_of` do) starts at the root
//! and only ever moves to `Transition::addr` of a node it already parsed, or to `EMPTY_ADDRESS`, which `fst` turns
//! into an empty final node without reading bytes. Those addresses are computed from the same bytes with the same
//! formulas as here, and each is the address of a node [`check`] parsed. For each node [`check`] verified that every
//! byte any `Node` method reads (`Node::new`: state, sizes, transition count, final output, `end_addr`; then
//! `find_input` with or without the 256-byte index, `transition(i)`, `transition_addr(i)`, `input`, `output` for
//! `i < len()`) lies in the node's span `[end, addr]`, inside the payload; that every packed size `unpack_uint`
//! asserts on is in `1..=8`; that no subtraction `fst` performs (`end - delta`, `end - 1`, the backward offsets from
//! `addr`) underflows; and that no sum of outputs along any path (`Output::cat`, done by `get` and by every stream
//! step) overflows a `u64`. Transitions point strictly below the node's first byte, so the graph is acyclic and every
//! stream ends; the stream's `inp.pop().unwrap()` holds because no node below the root shares its address.
//! Out-of-range index values (`>= len()`) mean "no transition" in `fst` too, and `Transitions` only calls
//! `transition(i)` for `i < len()`.
//!
//! A stream walks every path from the root its automaton can still match, so [`check`] requires every node but an
//! empty map's root to hold a key (ROADMAP 15.2.48): then every prefix a stream visits leads to a key, and a stream
//! costs at most the total length of the FST's keys (of the keys it yields, without an automaton or bounds). A small
//! graph can still make that huge (many keys sharing a long suffix): [`check`] bounds the longest path by the
//! caller's `max_path` (SPEC §5.3.1, §5.3.6).
//!
//! # Bumping `fst`
//!
//! This module is audited against `fst` 0.4.7, and the workspace pins `fst = "=0.4.7"` for that reason
//! (`cargo test -p xtask` fails if the pin, either lockfile's version, source or checksum, or this sentence names
//! another version, ROADMAP 5.4.6). A bump means, against the new version's source:
//! 1. Diff `raw/node.rs`, `bytes.rs`, `raw/mod.rs` (`Fst::new`, the header and footer, `VERSION`, `EMPTY_ADDRESS`),
//!    `raw/build.rs` (node layout, which the downward walk assumes), `map.rs` (`Map::new`, `get`, `len`, the
//!    stream builders) and `automaton/mod.rs` (`AlwaysMatch`) with 0.4.7; carry every change into [`check`] and the
//!    argument above.
//! 2. Re-read the paths the engine takes: `Map::new`, `Map::get`, `Map::len`, `Map::stream`, and `Map::search` with
//!    an automaton and `StreamBuilder::{ge, gt, le, lt}` bounds (`TermIndex`, `Segment::docid_of`, `read.rs`); any
//!    new read of node bytes, any new arithmetic on addresses or outputs, or any new `unwrap`/index must be covered
//!    by what [`check`] verifies.
//! 3. Run the tests of this module and the `segment` tests, then fuzz the `segment` target (`just fuzz segment
//!    <seconds>`, which edits the raw FST sections with valid CRCs) long enough to reach FST nodes.
//! 4. Update the version in this section, the pin in `Cargo.toml` and `fuzz/Cargo.toml`, and `FST_AUDITED` and
//!    `FST_AUDITED_CHECKSUM` in `xtask/src/repo_checks.rs`, in one PR that states what the diff changed.

use std::cmp::max;

use persia_format::widen::usize_from_u32;

/// The only FST version the writer produces (`fst` 0.4's `VERSION`).
const VERSION: u64 = 3;
/// Version and type, two `u64`s; the first node starts right after.
const HEADER_LEN: usize = 16;
/// Key count (`u64`), root address (`u64`), checksum (`u32`).
const FOOTER_LEN: usize = 20;
/// The address of the empty final node, which takes no bytes.
const EMPTY_ADDRESS: usize = 0;
/// Nodes with more transitions than this carry a 256-byte input index.
const INDEX_THRESHOLD: usize = 32;
const INDEX_LEN: usize = 256;
/// Packed integers (`fst::bytes::unpack_uint`) take 1 to 8 bytes.
const MAX_PACK: usize = 8;

/// What a valid FST holds, from [`check`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FstShape {
    /// The number of keys, which is also the footer's key count (`fst::Map::len`).
    pub(super) keys: u64,
    /// The length of the longest path from the root: no key is longer, and no stream goes deeper.
    pub(super) longest_path: u64,
    /// Whether every key's value is its rank in key order, what a `TermDict` must hold (SPEC §5.3.1): what a stream
    /// over the keys comparing each value with a counter finds, without the stream ([`Run`]).
    pub(super) ranks: bool,
}

/// Why [`check`] rejected an FST: the rule broken, and the byte offset in the payload where it was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FstDamage {
    pub(super) what: &'static str,
    pub(super) at: usize,
}

type Result<T> = core::result::Result<T, FstDamage>;

fn damage<T>(what: &'static str, at: usize) -> Result<T> {
    Err(FstDamage { what, at })
}

/// Checks that `data`, an FST payload, is one `fst` 0.4.7 can open and read without panicking or looping, that its
/// footer's key count is right, that every node but an empty map's root holds a key, and that no path from the root
/// is longer than `max_path`; and whether its values are its keys' ranks. Linear in the payload size: one pass down
/// the nodes, one back up (two on a payload whose counts do not fit [`Narrow`] records, or which is damaged).
///
/// # Errors
/// An [`FstDamage`] naming the first broken rule.
pub(super) fn check(data: &[u8], max_path: u64) -> Result<FstShape> {
    let len = data.len();
    let Some(footer) = len.checked_sub(FOOTER_LEN).filter(|&f| f >= HEADER_LEN) else {
        return damage("an FST shorter than its header and footer", 0);
    };
    if uint(data, 0, 8)? != VERSION {
        return damage("an FST version other than 3", 0);
    }
    let keys = uint(data, footer, 8)?;
    let root_at = footer.saturating_add(8);
    let root = usize::try_from(uint(data, root_at, 8)?).unwrap_or(usize::MAX);
    // `fst` converts both with `u64_to_usize`, which panics on a 32-bit target.
    if usize::try_from(keys).is_err() {
        return damage("an FST key count that does not fit a usize", footer);
    }
    if root == EMPTY_ADDRESS {
        // Only the map holding just the empty key with output 0 has no node bytes.
        return if footer == HEADER_LEN && keys == 1 {
            // `fst` reads the empty node as final with output 0: one key, of rank 0.
            Ok(FstShape {
                keys,
                longest_path: 0,
                ranks: true,
            })
        } else {
            damage(
                "an FST whose root is the empty node but which is not empty",
                root_at,
            )
        };
    }
    // The root is the last node written: its state byte is the one right before the footer.
    if footer.checked_sub(1) != Some(root) {
        return damage("an FST root address other than the last node byte", root_at);
    }
    let nodes = NodeSet::down_from(data, root)?;
    let total = nodes.root_total(data, max_path)?;
    if total.keys != keys {
        return damage("an FST key count other than the keys it holds", footer);
    }
    Ok(FstShape {
        keys,
        longest_path: total.longest_path,
        ranks: matches!(total.run, Run::Empty | Run::From(0)),
    })
}

/// The values of the keys below a node, relative to it (the outputs summed from the node down, a final output
/// included), in the order a stream yields the keys: the node's own key first if it is final, then each transition's
/// keys by transition number (`fst`'s `StreamWithState::next_with`).
///
/// An FST's values are its keys' ranks if and only if the root's run is [`Run::Empty`] or [`Run::From`]`(0)`:
/// - The keys below a node, reached by any path to it, are a contiguous range of the stream (they share that path as
///   a prefix), and their values are the path's output sum plus their values relative to the node. So if the root's
///   values are `0, 1, 2, …`, every node a path reaches has consecutive values too.
/// - Conversely, a node's values are consecutive when its own key (if final) and each child's values, each shifted by
///   its transition's output, are consecutive and each part starts where the one before ends: what [`Run::then`]
///   checks, bottom-up.
///
/// A node no path reaches changes no stream, and does not change the root's run either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Run {
    /// No keys.
    Empty,
    /// One value per key: `first, first + 1, …`.
    From(u64),
    /// Anything else.
    Broken,
}

impl Run {
    /// This run, of `keys` values, followed by the run `child` shifted by `output`.
    fn then(self, keys: u64, output: u64, child: Self) -> Self {
        let Self::From(child_first) = child else {
            // An empty child adds nothing; a broken one breaks every run above it.
            return if child == Self::Empty { self } else { child };
        };
        let Some(start) = output.checked_add(child_first) else {
            return Self::Broken;
        };
        match self {
            Self::Empty => Self::From(start),
            Self::From(first) if first.checked_add(keys) == Some(start) => self,
            Self::From(_) | Self::Broken => Self::Broken,
        }
    }
}

/// What [`check`] needs of the root: its keys, its longest path, and the run of its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Total {
    keys: u64,
    longest_path: u64,
    run: Run,
}

/// What [`NodeSet::sums`] keeps of each node for the nodes above it, which read it through their transitions.
///
/// One is kept per node, written once and read by the node's parents: 899 000 of them for a dictionary of 200 000
/// terms, so their size is what the pass's memory traffic and its page faults follow (40-byte records, past glibc's
/// largest mmap threshold, were faulted in fresh at every check; ROADMAP 15.2.44). [`NodeSet::root_total`] tries
/// [`Narrow`] records first, 12 bytes against 40; a [`Narrow`] pass gives up wherever it cannot decide, and then
/// [`Sums`] decide alone.
trait Record: Copy {
    /// The empty final node's: one key, the empty one, of value 0.
    const EMPTY_FINAL: Self;
    /// `node`'s record before its transitions: its own key, if it is final. `outputs` adds up the FST's outputs.
    fn own(node: &Node<'_>, outputs: &mut u64) -> Result<Self>;
    /// Adds the keys of the transition `t` (of the node at `at`), whose target's record is `child`.
    fn then(
        &mut self,
        t: Trans,
        child: Self,
        max_path: u64,
        outputs: &mut u64,
        at: usize,
    ) -> Result<()>;
    fn keys(&self) -> u64;
    fn total(self) -> Total;
}

/// Per node: the keys below it (itself included if final), the largest output sum of any path from it (a final
/// output included), its longest path, and the run its keys' values form.
#[derive(Debug, Clone, Copy)]
struct Sums {
    keys: u64,
    max_output: u64,
    longest_path: u64,
    run: Run,
}

impl Record for Sums {
    const EMPTY_FINAL: Self = Self {
        keys: 1,
        max_output: 0,
        longest_path: 0,
        run: Run::From(0),
    };

    fn own(node: &Node<'_>, _: &mut u64) -> Result<Self> {
        Ok(Self {
            keys: u64::from(node.is_final),
            max_output: node.final_output,
            longest_path: 0,
            run: if node.is_final {
                Run::From(node.final_output)
            } else {
                Run::Empty
            },
        })
    }

    fn then(&mut self, t: Trans, child: Self, max_path: u64, _: &mut u64, at: usize) -> Result<()> {
        let overflow = |what| FstDamage { what, at };
        // Before the keys are added: the run so far holds `self.keys` values.
        self.run = self.run.then(self.keys, t.output, child.run);
        self.keys = self
            .keys
            .checked_add(child.keys)
            .ok_or(overflow("an FST with more than 2^64 keys"))?;
        let output = t
            .output
            .checked_add(child.max_output)
            .ok_or(overflow("an FST output sum that overflows"))?;
        self.max_output = max(self.max_output, output);
        let path = child.longest_path.saturating_add(1);
        if path > max_path {
            return damage("an FST path longer than its keys can be", at);
        }
        self.longest_path = max(self.longest_path, path);
        Ok(())
    }

    fn keys(&self) -> u64 {
        self.keys
    }

    fn total(self) -> Total {
        Total {
            keys: self.keys,
            longest_path: self.longest_path,
            run: self.run,
        }
    }
}

/// [`Sums`] in 12 bytes, for an FST whose key counts, path lengths and run starts each fit a `u32` (every FST a
/// segment writes: its values are ranks or docids). Instead of each node's largest output sum, it adds up every output
/// of the FST: when that total fits a `u64`, so does every sum along a path, which visits a node at most once and
/// takes one of its transitions' outputs and its final output.
///
/// A [`Narrow`] pass fails where [`Sums`] would, and also where a count does not fit or the total overflows; any
/// failure is decided again with [`Sums`]. When it succeeds, [`Sums`] would have succeeded with the same [`Total`]: the
/// same keys (no `u32` overflowed, so no `u64` did), the same paths against the same bound, the same runs (no start
/// was cut), and no output sum that overflows (the total did not).
#[derive(Debug, Clone, Copy)]
struct Narrow {
    keys: u32,
    longest_path: u32,
    /// The run's first value: [`Narrow::BROKEN`] for [`Run::Broken`], anything for [`Run::Empty`] (no keys).
    first: u32,
}

impl Narrow {
    const BROKEN: u32 = u32::MAX;

    /// Why a pass gave up. [`NodeSet::root_total`] never reports it: [`Sums`] decide then.
    const TOO_WIDE: FstDamage = FstDamage {
        what: "an FST count that does not fit a narrow record",
        at: 0,
    };

    fn run(self) -> Run {
        match (self.keys, self.first) {
            (0, _) => Run::Empty,
            (_, Self::BROKEN) => Run::Broken,
            (_, first) => Run::From(u64::from(first)),
        }
    }

    fn first(run: Run) -> Result<u32> {
        match run {
            Run::Empty => Ok(0),
            Run::Broken => Ok(Self::BROKEN),
            Run::From(first) => u32::try_from(first)
                .ok()
                .filter(|&f| f != Self::BROKEN)
                .ok_or(Self::TOO_WIDE),
        }
    }
}

impl Record for Narrow {
    const EMPTY_FINAL: Self = Self {
        keys: 1,
        longest_path: 0,
        first: 0,
    };

    fn own(node: &Node<'_>, outputs: &mut u64) -> Result<Self> {
        *outputs = outputs
            .checked_add(node.final_output)
            .ok_or(Self::TOO_WIDE)?;
        let run = if node.is_final {
            Run::From(node.final_output)
        } else {
            Run::Empty
        };
        Ok(Self {
            keys: u32::from(node.is_final),
            longest_path: 0,
            first: Self::first(run)?,
        })
    }

    fn then(
        &mut self,
        t: Trans,
        child: Self,
        max_path: u64,
        outputs: &mut u64,
        _: usize,
    ) -> Result<()> {
        *outputs = outputs.checked_add(t.output).ok_or(Self::TOO_WIDE)?;
        let run = self.run().then(u64::from(self.keys), t.output, child.run());
        self.keys = self.keys.checked_add(child.keys).ok_or(Self::TOO_WIDE)?;
        self.first = Self::first(run)?;
        let path = child.longest_path.checked_add(1).ok_or(Self::TOO_WIDE)?;
        if u64::from(path) > max_path {
            return Err(Self::TOO_WIDE);
        }
        self.longest_path = max(self.longest_path, path);
        Ok(())
    }

    fn keys(&self) -> u64 {
        u64::from(self.keys)
    }

    fn total(self) -> Total {
        Total {
            keys: u64::from(self.keys),
            longest_path: u64::from(self.longest_path),
            run: self.run(),
        }
    }
}

/// The addresses of the nodes' state bytes, one bit per payload byte.
struct NodeSet {
    bits: Vec<u64>,
    /// How many nodes there are.
    count: usize,
}

impl NodeSet {
    /// Parses and checks every node, from the root down to the header, each starting right after the one below.
    fn down_from(data: &[u8], root: usize) -> Result<Self> {
        let mut bits = vec![0_u64; data.len().div_ceil(64)];
        let mut count = 0_usize;
        let mut addr = root;
        loop {
            let node = Node::parse(data, addr)?;
            node.check_inputs(addr)?;
            count = count.saturating_add(1);
            if let Some(word) = bits.get_mut(addr / 64) {
                *word |= bit(addr);
            }
            if node.end == HEADER_LEN {
                return Ok(Self { bits, count });
            }
            // `Node::parse` checked `end >= HEADER_LEN`, so this is a node byte: the last of the node below.
            addr = sub(node.end, 1, addr)?;
        }
    }

    /// The root's [`Total`], in [`Narrow`] records when the payload's offsets fit a `u32` (so does every path, which
    /// is shorter than the nodes it crosses), else, or when that pass gives up, in [`Sums`]: what [`Sums`] alone
    /// return, the same error included.
    fn root_total(&self, data: &[u8], max_path: u64) -> Result<Total> {
        if u32::try_from(data.len()).is_ok()
            && let Ok(total) = self.sums::<Narrow>(data, max_path)
        {
            return Ok(total);
        }
        self.sums::<Sums>(data, max_path)
    }

    /// The root's [`Total`], going up the nodes: every transition points lower, so its target's record is already
    /// known.
    fn sums<R: Record>(&self, data: &[u8], max_path: u64) -> Result<Total> {
        // `sums[r]` is the node of rank `r` (by address); `rank_base[w]` the rank of the first node in word `w`.
        let mut sums: Vec<R> = Vec::with_capacity(self.count);
        let mut rank_base: Vec<usize> = Vec::with_capacity(self.bits.len());
        let mut outputs = 0_u64;
        for (w, &word) in self.bits.iter().enumerate() {
            rank_base.push(sums.len());
            let mut rest = word;
            while rest != 0 {
                let addr = add(mul(w, 64, 0)?, usize_from_u32(rest.trailing_zeros()), 0)?;
                rest &= rest.wrapping_sub(1);
                let node = Node::parse(data, addr)?;
                let s = self.node_sums(&node, addr, &sums, &rank_base, max_path, &mut outputs)?;
                // Only an empty map's root holds no keys, and it is then the FST's only node. Anywhere else a keyless node
                // adds paths that end in no key, which a stream walks all the same: a few hundred bytes of them can hold
                // 2^60 paths (ROADMAP 15.2.48).
                if s.keys() == 0 && self.count != 1 {
                    return damage("an FST node that holds no keys", addr);
                }
                sums.push(s);
            }
        }
        match sums.last() {
            Some(&s) => Ok(s.total()),
            None => damage("an FST without a root node", 0),
        }
    }

    fn node_sums<R: Record>(
        &self,
        node: &Node<'_>,
        addr: usize,
        sums: &[R],
        rank_base: &[usize],
        max_path: u64,
        outputs: &mut u64,
    ) -> Result<R> {
        let mut s = R::own(node, outputs)?;
        for i in 0..node.ntrans {
            let t = node.transition(i)?;
            let child = if t.target == EMPTY_ADDRESS {
                R::EMPTY_FINAL
            } else {
                self.rank(t.target, rank_base)
                    .and_then(|r| sums.get(r))
                    .copied()
                    .ok_or(FstDamage {
                        what: "an FST transition to a byte that is not a node's last",
                        at: addr,
                    })?
            };
            s.then(t, child, max_path, outputs, addr)?;
        }
        Ok(s)
    }

    /// The rank of the node at `addr` (how many nodes lie below it), if a node ends there and was ranked already.
    fn rank(&self, addr: usize, rank_base: &[usize]) -> Option<usize> {
        let word = *self.bits.get(addr / 64)?;
        let b = bit(addr);
        if word & b == 0 {
            return None;
        }
        let below = usize_from_u32((word & b.wrapping_sub(1)).count_ones());
        rank_base.get(addr / 64)?.checked_add(below)
    }
}

/// `addr`'s bit in its word of a [`NodeSet`].
fn bit(addr: usize) -> u64 {
    1_u64.wrapping_shl(u32::try_from(addr % 64).unwrap_or(0))
}

/// A node's encoding (`fst::raw::node::State`), by the two high bits of its state byte.
#[derive(Debug, Clone, Copy)]
enum Kind {
    /// One transition, output 0, to the node whose last byte is right below this one.
    OneTransNext,
    /// One transition: output (`osize` bytes) at `end`, address delta (`tsize` bytes) after it.
    OneTrans,
    /// Any number of transitions. Going down from the state byte: transition count (if not in the state byte),
    /// sizes, the index (if any), inputs, address deltas, outputs, final output (if final); `inputs_end` and
    /// `deltas_end` are one past the inputs and the deltas.
    AnyTrans {
        inputs_end: usize,
        deltas_end: usize,
    },
}

/// A node parsed with every offset checked. It spans `[end, addr]`, `end >= HEADER_LEN`.
#[derive(Debug)]
struct Node<'a> {
    data: &'a [u8],
    end: usize,
    kind: Kind,
    ntrans: usize,
    tsize: usize,
    osize: usize,
    is_final: bool,
    final_output: u64,
}

/// One transition: its output and target address (`EMPTY_ADDRESS` for the empty final node).
#[derive(Debug, Clone, Copy)]
struct Trans {
    output: u64,
    target: usize,
}

impl<'a> Node<'a> {
    /// Parses the node whose state byte is at `addr`, as `fst::raw::node::Node::new` does: constant time.
    fn parse(data: &'a [u8], addr: usize) -> Result<Self> {
        let Some(&state) = data.get(addr) else {
            return damage("an FST node past its end", addr);
        };
        let below = |n: usize| sub(addr, n, addr);
        // Single-transition nodes keep their input in the state byte (a common input) or in the byte below.
        let input_len = usize::from(state.trailing_zeros() >= 6);
        let mut node = Self {
            data,
            end: 0,
            kind: Kind::OneTransNext,
            ntrans: 1,
            tsize: 0,
            osize: 0,
            is_final: false,
            final_output: 0,
        };
        match state >> 6 {
            0b11 => node.end = below(input_len)?,
            0b10 => {
                let sizes_at = below(add(input_len, 1, addr)?)?;
                (node.tsize, node.osize) = sizes(data, sizes_at)?;
                if node.tsize == 0 {
                    return damage("an FST transition without address bytes", addr);
                }
                node.kind = Kind::OneTrans;
                node.end = sub(sizes_at, add(node.tsize, node.osize, addr)?, addr)?;
            }
            _ => node.parse_any(state, addr)?,
        }
        if node.end < HEADER_LEN {
            return damage("an FST node overlapping the header", addr);
        }
        Ok(node)
    }

    fn parse_any(&mut self, state: u8, addr: usize) -> Result<()> {
        let data = self.data;
        self.is_final = state & 0b0100_0000 != 0;
        let (ntrans, count_len) = match state & 0b0011_1111 {
            0 => {
                let Some(&n) = data.get(sub(addr, 1, addr)?) else {
                    return damage("an FST node past its end", addr);
                };
                // 1 never needs this byte (it fits the state byte), so it stands for 256.
                (if n == 1 { 256 } else { usize::from(n) }, 1)
            }
            n => (usize::from(n), 0),
        };
        self.ntrans = ntrans;
        let sizes_at = sub(addr, add(count_len, 1, addr)?, addr)?;
        (self.tsize, self.osize) = sizes(data, sizes_at)?;
        if ntrans > 0 && self.tsize == 0 {
            return damage("an FST transition without address bytes", addr);
        }
        let index_len = if ntrans > INDEX_THRESHOLD {
            INDEX_LEN
        } else {
            0
        };
        let inputs_end = sub(sizes_at, index_len, addr)?;
        let deltas_end = sub(inputs_end, ntrans, addr)?;
        let outputs_end = sub(deltas_end, mul(ntrans, self.tsize, addr)?, addr)?;
        let final_len = if self.is_final { self.osize } else { 0 };
        let outputs_len = add(mul(ntrans, self.osize, addr)?, final_len, addr)?;
        self.end = sub(outputs_end, outputs_len, addr)?;
        self.kind = Kind::AnyTrans {
            inputs_end,
            deltas_end,
        };
        if self.is_final && self.osize > 0 {
            self.final_output = uint(data, self.end, self.osize)?;
        }
        Ok(())
    }

    /// Not needed by `fst` to stay in bounds, but a stream relies on it for byte order, and `get` (through the
    /// index) and a stream must agree on the transitions: an `AnyTrans` node's inputs strictly increase with the
    /// transition number, and its index (if any) maps each input byte to its transition and every other byte to a
    /// value `>= ntrans`. `O(ntrans + 256)`.
    fn check_inputs(&self, addr: usize) -> Result<()> {
        let Kind::AnyTrans {
            inputs_end,
            deltas_end,
        } = self.kind
        else {
            return Ok(());
        };
        // Transition `i`'s input is at `inputs_end - 1 - i`: increasing inputs are decreasing bytes.
        let Some(inputs) = self.data.get(deltas_end..inputs_end) else {
            return damage("an FST node past its end", addr);
        };
        if inputs.windows(2).any(|w| w.first() <= w.get(1)) {
            return damage("FST transitions out of byte order", addr);
        }
        if self.ntrans <= INDEX_THRESHOLD {
            return Ok(());
        }
        let Some(index) = self.data.get(inputs_end..add(inputs_end, INDEX_LEN, addr)?) else {
            return damage("an FST node past its end", addr);
        };
        let mut present = [false; 256];
        for &b in inputs {
            if let Some(p) = present.get_mut(usize::from(b)) {
                *p = true;
            }
        }
        for (b, (&i, &has)) in (0..=u8::MAX).zip(index.iter().zip(&present)) {
            let i = usize::from(i);
            let consistent = if i < self.ntrans {
                // The transition `fst` takes for `b` must have input `b`.
                inputs.iter().rev().nth(i) == Some(&b)
            } else {
                !has
            };
            if !consistent {
                return damage("an FST index that disagrees with the inputs", addr);
            }
        }
        Ok(())
    }

    /// Transition `i < ntrans`, as `fst`'s `transition(i)` computes it, with its target checked.
    fn transition(&self, i: usize) -> Result<Trans> {
        let at = self.end;
        let (output, delta) = match self.kind {
            Kind::OneTransNext => {
                // `fst`: `end - 1`, the last byte of the node written just before.
                let target = sub(self.end, 1, at)?;
                if target < HEADER_LEN {
                    return damage("an FST transition into the header", at);
                }
                return Ok(Trans { output: 0, target });
            }
            Kind::OneTrans => {
                let output = self.output_at(self.end)?;
                let delta = uint(self.data, add(self.end, self.osize, at)?, self.tsize)?;
                (output, delta)
            }
            Kind::AnyTrans { deltas_end, .. } => {
                let next = add(i, 1, at)?;
                let delta_at = sub(deltas_end, mul(next, self.tsize, at)?, at)?;
                let outputs_end = sub(deltas_end, mul(self.ntrans, self.tsize, at)?, at)?;
                let output_at = sub(outputs_end, mul(next, self.osize, at)?, at)?;
                let delta = uint(self.data, delta_at, self.tsize)?;
                (self.output_at(output_at)?, delta)
            }
        };
        // `fst::raw::node::unpack_delta`: 0 is the empty node, anything else is `end - delta`.
        let Ok(delta) = usize::try_from(delta) else {
            return damage("an FST transition address that does not fit a usize", at);
        };
        let target = if delta == 0 {
            EMPTY_ADDRESS
        } else {
            sub(self.end, delta, at)?
        };
        // `target < end` holds (delta >= 1): the graph only points down, so it has no cycle.
        if target != EMPTY_ADDRESS && target < HEADER_LEN {
            return damage("an FST transition into the header", at);
        }
        Ok(Trans { output, target })
    }

    fn output_at(&self, at: usize) -> Result<u64> {
        if self.osize == 0 {
            Ok(0)
        } else {
            uint(self.data, at, self.osize)
        }
    }
}

/// The transition address and output sizes of the sizes byte at `at`, each at most 8.
fn sizes(data: &[u8], at: usize) -> Result<(usize, usize)> {
    let Some(&b) = data.get(at) else {
        return damage("an FST node past its end", at);
    };
    let (tsize, osize) = (usize::from(b >> 4), usize::from(b & 0x0f));
    if tsize > MAX_PACK || osize > MAX_PACK {
        return damage("an FST packed size above 8 bytes", at);
    }
    Ok((tsize, osize))
}

/// A little-endian unsigned integer of `n` (1 to 8) bytes at `at` (`fst::bytes::unpack_uint`).
fn uint(data: &[u8], at: usize, n: usize) -> Result<u64> {
    if !(1..=MAX_PACK).contains(&n) {
        return damage("an FST packed size outside 1..=8", at);
    }
    let Some(bytes) = add(at, n, at).ok().and_then(|e| data.get(at..e)) else {
        return damage("an FST node past its end", at);
    };
    let mut buf = [0_u8; 8];
    for (d, s) in buf.iter_mut().zip(bytes) {
        *d = *s;
    }
    Ok(u64::from_le_bytes(buf))
}

fn sub(a: usize, b: usize, at: usize) -> Result<usize> {
    a.checked_sub(b)
        .map_or_else(|| damage("an FST node past its start", at), Ok)
}

fn add(a: usize, b: usize, at: usize) -> Result<usize> {
    a.checked_add(b)
        .map_or_else(|| damage("an FST offset that overflows", at), Ok)
}

fn mul(a: usize, b: usize, at: usize) -> Result<usize> {
    a.checked_mul(b)
        .map_or_else(|| damage("an FST offset that overflows", at), Ok)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use fst::{Automaton, IntoStreamer, MapBuilder, Streamer};

    use super::*;

    /// [`super::check`] without a path bound.
    fn check(data: &[u8]) -> Result<FstShape> {
        super::check(data, u64::MAX)
    }

    fn build<K: AsRef<[u8]>>(entries: impl IntoIterator<Item = (K, u64)>) -> Vec<u8> {
        let mut b = MapBuilder::memory();
        for (k, v) in entries {
            b.insert(k, v).unwrap();
        }
        b.into_inner().unwrap()
    }

    fn ranks<K: AsRef<[u8]> + Ord + Clone>(keys: &[K]) -> Vec<u8> {
        let mut keys = keys.to_vec();
        keys.sort();
        keys.dedup();
        build(keys.into_iter().zip(0..))
    }

    /// Everything the reader does with an FST, with `fst` itself.
    fn exercise(data: &[u8]) -> usize {
        let map = fst::Map::new(data.to_vec()).unwrap();
        let mut n = 0;
        let mut stream = map.stream();
        while let Some((k, v)) = stream.next() {
            assert_eq!(map.get(k), Some(v));
            n += 1;
        }
        for probe in [&b""[..], b"a", b"ab", b"zz", b"\xff", b"\x00\x01"] {
            let _ = map.get(probe);
            let _ = map.range().ge(probe).into_stream().into_byte_vec();
            let _ = map.range().gt(probe).lt(b"m").into_stream().into_byte_vec();
            let starts = fst::automaton::Str::new("a").starts_with();
            let _ = map.search(starts).ge(probe).into_stream().into_byte_vec();
        }
        n
    }

    fn written() -> Vec<(&'static str, Vec<u8>)> {
        let all_bytes: Vec<Vec<u8>> = (0..=u8::MAX).map(|b| vec![b]).collect();
        let pairs: Vec<Vec<u8>> = (0..=u8::MAX).map(|b| vec![b'k', b, b'z']).collect();
        let shared: Vec<String> = (0..2000).map(|i| format!("prefix/{i:05}/suffix")).collect();
        let few: Vec<Vec<u8>> = (0..40_u8).map(|b| vec![b'q', b * 3]).collect();
        vec![
            ("empty", build(Vec::<(&[u8], u64)>::new())),
            ("empty key", build([(&b""[..], 0)])),
            ("empty key with output", build([(&b""[..], 7)])),
            ("one key", build([(&b"hello"[..], 0)])),
            ("one key, large output", build([(&b"x"[..], u64::MAX)])),
            ("shared prefixes", ranks(&shared)),
            (
                "large outputs",
                build((0..300_u64).map(|i| (format!("{i:04}"), u64::MAX - 300 + i))),
            ),
            ("all byte values", ranks(&all_bytes)),
            ("all second bytes", ranks(&pairs)),
            ("index node", ranks(&few)),
            (
                "ids",
                build((0..500_u64).map(|i| (format!("doc-{i:08x}"), i * 7919 % 500))),
            ),
        ]
    }

    #[test]
    fn every_written_fst_passes() {
        for (name, data) in written() {
            let shape = check(&data).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            let map = fst::Map::new(&data[..]).unwrap();
            assert_eq!(shape.keys, map.len() as u64, "{name}");
            let longest = map
                .stream()
                .into_byte_keys()
                .iter()
                .map(Vec::len)
                .max()
                .unwrap_or(0);
            assert_eq!(shape.longest_path, longest as u64, "{name}");
            assert_eq!(exercise(&data) as u64, shape.keys, "{name}");
        }
    }

    /// `check` accepts or rejects `data`; when it accepts, `fst` must read it all without panicking.
    fn no_panic(data: &[u8]) -> bool {
        let accepted = check(data).is_ok();
        if accepted {
            let r = catch_unwind(AssertUnwindSafe(|| exercise(data)));
            assert!(r.is_ok(), "accepted an FST fst panics on: {data:?}");
        }
        accepted
    }

    #[test]
    fn truncations_are_rejected() {
        for (name, data) in written() {
            for n in 0..data.len() {
                assert!(check(&data[..n]).is_err(), "{name} cut at {n}");
            }
        }
    }

    #[test]
    fn every_single_byte_flip_never_panics() {
        // Every value at every offset of a small FST (one with an index node is too slow for that: it gets a few).
        let small = ranks(&["a", "ab", "abc", "b", "bcd", "c", "zebra", "\u{e9}t\u{e9}"]);
        let mut accepted = 0;
        for at in 0..small.len() {
            for v in 0..=u8::MAX {
                let mut d = small.clone();
                d[at] = v;
                accepted += usize::from(no_panic(&d));
            }
        }
        // Bytes outside the reachable nodes and the checksum are ignored; everything else is mostly caught.
        assert!(accepted < small.len() * 256 / 2, "{accepted} accepted");
        let indexed = ranks(&(0..40_u8).map(|b| vec![b'q', b * 3, b]).collect::<Vec<_>>());
        for at in 0..indexed.len() {
            let b = indexed[at];
            for v in [
                0,
                1,
                u8::MAX,
                b ^ 0x01,
                b ^ 0x10,
                b ^ 0x80,
                b.wrapping_add(1),
            ] {
                let mut d = indexed.clone();
                d[at] = v;
                no_panic(&d);
            }
        }
    }

    #[test]
    fn header_and_footer_damage_is_rejected() {
        let data = ranks(&["alpha", "beta", "gamma"]);
        let footer = data.len() - FOOTER_LEN;
        let set = |at: usize, v: u64| {
            let mut d = data.clone();
            d[at..at + 8].copy_from_slice(&v.to_le_bytes());
            d
        };
        assert!(check(&set(0, 2)).is_err(), "version 2");
        assert!(check(&set(0, 4)).is_err(), "version 4");
        assert!(check(&set(footer, 2)).is_err(), "key count too low");
        assert!(check(&set(footer, 4)).is_err(), "key count too high");
        assert!(check(&set(footer, u64::MAX)).is_err(), "key count huge");
        let root = (footer - 1) as u64;
        assert!(
            check(&set(footer + 8, root - 1)).is_err(),
            "root moved down"
        );
        assert!(check(&set(footer + 8, root + 1)).is_err(), "root moved up");
        assert!(
            check(&set(footer + 8, u64::MAX)).is_err(),
            "root past the end"
        );
        assert!(
            check(&set(footer + 8, 0)).is_err(),
            "empty root in a non-empty FST"
        );
        // fst's own checks pass on these, so its reader would have run on them.
        assert!(fst::Map::new(set(footer + 8, root - 1)).is_ok());
        let mut empty = build([(&b""[..], 0)]);
        empty[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&5_u64.to_le_bytes());
        assert!(check(&empty).is_err(), "empty FST with a wrong key count");
    }

    /// A hand-made one-key FST `"a" -> 0`: a final leaf with no transitions at 16..=18 (sizes 0, count 0, state
    /// final), then the root, a `OneTrans` on `a` whose address delta is `delta` (little-endian, `delta.len()` bytes),
    /// counted from its first byte, 19. Delta 1 is the leaf.
    fn one_trans(delta: &[u8]) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&VERSION.to_le_bytes());
        d.extend_from_slice(&0_u64.to_le_bytes());
        d.extend_from_slice(&[0, 0, 0b0100_0000]);
        d.extend_from_slice(delta);
        // Sizes (tsize, osize 0), the input (no common input), the state byte.
        d.extend_from_slice(&[(delta.len() as u8) << 4, b'a', 0b1000_0000]);
        let root = d.len() - 1;
        d.extend_from_slice(&1_u64.to_le_bytes());
        d.extend_from_slice(&(root as u64).to_le_bytes());
        d.extend_from_slice(&0_u32.to_le_bytes());
        d
    }

    #[test]
    fn transition_addresses_are_checked() {
        let leaf = one_trans(&[1]);
        assert_eq!(check(&leaf).map(|s| s.keys), Ok(1));
        assert_eq!(exercise(&leaf), 1);
        // Delta 0 is the empty final node; so is a delta of exactly `end`, which lands on address 0.
        for delta in [0, 19] {
            let d = one_trans(&[delta]);
            assert_eq!(check(&d).map(|s| s.keys), Ok(1), "delta {delta}");
            assert!(no_panic(&d));
        }
        // Into the header (19 - 4 = 15), and before the payload's start (fst would underflow).
        for delta in [4, 18, 20, 200] {
            let d = one_trans(&[delta]);
            assert!(fst::Map::new(&d[..]).is_ok(), "fst opens delta {delta}");
            assert!(check(&d).is_err(), "delta {delta}");
        }
    }

    #[test]
    fn a_transition_to_itself_or_above_is_rejected() {
        // Deltas are subtracted, so a target at or above the node only comes from `end - delta` wrapping around:
        // with an 8-byte delta of 2^64 - k, a release build of fst would go to `end + k` and loop (or index out of
        // bounds); a debug build panics on the subtraction. The root is at 19 + 8 + 2 = 29.
        for k in [1_u64, 5, 10, 11, 40] {
            let d = one_trans(&0_u64.wrapping_sub(k).to_le_bytes());
            assert!(fst::Map::new(&d[..]).is_ok(), "fst opens k = {k}");
            assert!(check(&d).is_err(), "k = {k}");
        }
        // The 8-byte delta itself is fine.
        assert_eq!(
            check(&one_trans(&1_u64.to_le_bytes())).map(|s| s.keys),
            Ok(1)
        );
    }

    #[test]
    fn a_node_reaching_into_the_header_is_rejected() {
        // An `AnyTrans` root with one transition but only its sizes and state bytes: its input and delta would be
        // the header's last two bytes (input 0, delta 0, the empty node), which fst would read happily.
        let mut d = Vec::new();
        d.extend_from_slice(&VERSION.to_le_bytes());
        d.extend_from_slice(&0_u64.to_le_bytes());
        d.extend_from_slice(&[0x10, 0b0000_0001]);
        let root = d.len() - 1;
        d.extend_from_slice(&1_u64.to_le_bytes());
        d.extend_from_slice(&(root as u64).to_le_bytes());
        d.extend_from_slice(&0_u32.to_le_bytes());
        assert!(check(&d).is_err());
    }

    #[test]
    fn a_self_loop_through_one_trans_next_is_rejected() {
        // OneTransNext targets `end - 1`: a node whose own bytes start at 16 would target 15, in the header.
        let mut d = Vec::new();
        d.extend_from_slice(&VERSION.to_le_bytes());
        d.extend_from_slice(&0_u64.to_le_bytes());
        d.extend_from_slice(&[b'a', 0b1100_0000]);
        let root = d.len() - 1;
        d.extend_from_slice(&1_u64.to_le_bytes());
        d.extend_from_slice(&(root as u64).to_le_bytes());
        d.extend_from_slice(&0_u32.to_le_bytes());
        assert!(fst::Map::new(&d[..]).is_ok(), "fst opens it");
        assert!(check(&d).is_err());
    }

    #[test]
    fn output_overflow_is_rejected() {
        // Two transitions whose outputs sum past u64::MAX: "a" -> MAX on the root, then a final output of 1.
        let ok = build([(&b"a"[..], u64::MAX)]);
        assert!(check(&ok).is_ok());
        let ab = build([(&b"a"[..], u64::MAX - 1), (&b"ab"[..], u64::MAX)]);
        let shape = check(&ab).unwrap();
        assert_eq!(shape.keys, 2);
        // Bump every 8-byte run equal to MAX - 1 to MAX: the "ab" path then sums MAX + 1.
        let needle = (u64::MAX - 1).to_le_bytes();
        let mut bumped = ab.clone();
        let mut changed = false;
        for at in 0..bumped.len().saturating_sub(8) {
            if bumped[at..at + 8] == needle {
                bumped[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
                changed = true;
            }
        }
        assert!(changed);
        assert!(check(&bumped).is_err());
    }

    /// Wraps `body` (the nodes, from address 16) into an FST whose root is its last byte and holding `keys` keys.
    fn wrap(body: &[u8], keys: u64) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&VERSION.to_le_bytes());
        d.extend_from_slice(&0_u64.to_le_bytes());
        d.extend_from_slice(body);
        let root = d.len() - 1;
        d.extend_from_slice(&keys.to_le_bytes());
        d.extend_from_slice(&(root as u64).to_le_bytes());
        d.extend_from_slice(&0_u32.to_le_bytes());
        d
    }

    /// A root `AnyTrans` node, as `fst` writes it, with one transition per input (in this order) to the empty final
    /// node, no outputs, and the index `fst` writes when there are more than 32 transitions unless one is given.
    fn any_trans(inputs: &[u8], index: Option<&[u8; 256]>) -> Vec<u8> {
        let n = inputs.len();
        let mut body = vec![0_u8; n]; // address deltas: 0 is the empty node
        body.extend(inputs.iter().rev());
        if n > INDEX_THRESHOLD {
            let index = index.copied().unwrap_or_else(|| {
                let mut ix = [u8::MAX; 256];
                for (i, &b) in inputs.iter().enumerate() {
                    ix[usize::from(b)] = i as u8;
                }
                ix
            });
            body.extend_from_slice(&index);
        }
        body.push(0x10); // tsize 1, osize 0
        if n > 63 {
            body.push(if n == 256 { 1 } else { n as u8 });
            body.push(0);
        } else {
            body.push(n as u8);
        }
        wrap(&body, n as u64)
    }

    #[test]
    fn hand_built_any_trans_nodes_pass() {
        let forty: Vec<u8> = (0..40).map(|b| b * 5).collect();
        let all: Vec<u8> = (0..=u8::MAX).collect();
        for inputs in [&b"abc"[..], &forty, &all] {
            let d = any_trans(inputs, None);
            assert_eq!(check(&d).map(|s| s.keys), Ok(inputs.len() as u64));
            assert_eq!(exercise(&d), inputs.len());
        }
    }

    #[test]
    fn transitions_out_of_order_are_rejected_even_with_a_consistent_index() {
        // `any_trans` builds the index from the inputs as given, so it agrees with them.
        let mut swapped: Vec<u8> = (0..40).map(|b| b * 5).collect();
        swapped.swap(3, 4);
        let mut duplicate: Vec<u8> = (0..40).map(|b| b * 5).collect();
        duplicate[4] = duplicate[3];
        for inputs in [&swapped[..], &duplicate[..], &b"ba"[..], &b"aa"[..]] {
            let d = any_trans(inputs, None);
            assert_eq!(
                check(&d).map_err(|e| e.what),
                Err("FST transitions out of byte order"),
                "{inputs:?}"
            );
        }
    }

    #[test]
    fn an_index_that_disagrees_with_the_inputs_is_rejected() {
        let forty: Vec<u8> = (0..40).map(|b| b * 5).collect();
        let index = |inputs: &[u8]| {
            let mut ix = [u8::MAX; 256];
            for (i, &b) in inputs.iter().enumerate() {
                ix[usize::from(b)] = i as u8;
            }
            ix
        };
        let all: Vec<u8> = (0..=u8::MAX).collect();
        let mut cases = Vec::new();
        // A present input whose entry says "none" (>= ntrans): `get` would miss a key the stream yields.
        let mut ix = index(&forty);
        ix[10] = 200;
        cases.push((forty.clone(), ix));
        // An absent byte whose entry names a transition.
        let mut ix = index(&forty);
        ix[11] = 2;
        cases.push((forty.clone(), ix));
        // 256 transitions: every entry names one; two swapped.
        let mut ix = index(&all);
        ix.swap(7, 9);
        cases.push((all.clone(), ix));
        for (inputs, ix) in cases {
            let d = any_trans(&inputs, Some(&ix));
            assert_eq!(
                check(&d).map_err(|e| e.what),
                Err("an FST index that disagrees with the inputs")
            );
        }
    }

    #[test]
    fn paths_longer_than_the_bound_are_rejected() {
        // 16 x 16 two-byte prefixes sharing one long suffix: 256 keys, a short FST, but a stream yields 256 times
        // the suffix (the reviewer's 2.5 MB version takes about an hour to stream).
        let suffix = vec![b'x'; 5000];
        let mut keys = Vec::new();
        for a in b'a'..b'a' + 16 {
            for b in b'a'..b'a' + 16 {
                let mut k = vec![a, b];
                k.extend_from_slice(&suffix);
                keys.push(k);
            }
        }
        let d = build(keys.iter().map(|k| (k, 0)));
        assert!(d.len() < 6000, "{}", d.len());
        let shape = check(&d).unwrap();
        assert_eq!((shape.keys, shape.longest_path), (256, 5002));
        assert!(super::check(&d, 5002).is_ok());
        assert_eq!(
            super::check(&d, 5001).map_err(|e| e.what),
            Err("an FST path longer than its keys can be")
        );
    }

    /// `depth` layers of two transitions each to the layer below, over a non-final node with no transitions; the root
    /// is final with output 0. One key, the empty one, and `2^depth` paths that end in no key.
    fn keyless_paths(depth: usize) -> Vec<u8> {
        let mut body = vec![0_u8, 0, 0]; // sizes, a transition count of 0, the state of a non-final node
        for layer in 1..=depth {
            let state = if layer == depth { 0x42 } else { 0x02 };
            body.extend_from_slice(&[1, 1, b'b', b'a', 0x10, state]);
        }
        wrap(&body, 1)
    }

    #[test]
    fn a_node_that_holds_no_keys_is_rejected() {
        // ROADMAP 15.2.48: 171 bytes with 2^22 keyless paths took `fst`'s stream 233 ms, twice as long per layer
        // (fst::Map::stream visits every path); 60 layers would never end.
        for depth in [1, 2, 22, 60] {
            let d = keyless_paths(depth);
            assert!(fst::Map::new(&d[..]).is_ok(), "fst opens depth {depth}");
            assert_eq!(
                check(&d).map_err(|e| (e.what, e.at)),
                Err(("an FST node that holds no keys", HEADER_LEN + 2)),
                "depth {depth}"
            );
        }
        // A keyless node no transition reaches: the leaf below a one-key map whose root is final and has none.
        let unreachable = wrap(&[0, 0, 0, 0, 0, 0b0100_0000], 1);
        assert!(fst::Map::new(&unreachable[..]).is_ok());
        assert_eq!(
            check(&unreachable).map_err(|e| e.what),
            Err("an FST node that holds no keys")
        );
        // An empty map's root holds none, and is its only node.
        let empty = build(Vec::<(&[u8], u64)>::new());
        assert_eq!(check(&empty).map(|s| s.keys), Ok(0));
        // Below another node, an empty one is rejected even in a map of no keys; so is an empty root above a node.
        let two_empty = wrap(&[0, 0, 0, 0, 0, 0], 0);
        assert_eq!(
            check(&two_empty).map_err(|e| (e.what, e.at)),
            Err(("an FST node that holds no keys", HEADER_LEN + 2))
        );
        let empty_root = wrap(&[0, 0, 0b0100_0000, 0, 0, 0], 0);
        assert_eq!(
            check(&empty_root).map_err(|e| (e.what, e.at)),
            Err(("an FST node that holds no keys", HEADER_LEN + 5))
        );
    }

    proptest::proptest! {
        // A fixed seed, so every run draws the same maps (a failure prints its minimal map).
        #![proptest_config(proptest::test_runner::Config {
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x1521_5248),
            ..proptest::test_runner::Config::default()
        })]

        /// Every map `fst`'s writer builds passes, keyless rule included (ROADMAP 15.2.48): keys over a small alphabet
        /// (so they share prefixes and suffixes) or any bytes, the empty key among them, any outputs.
        #[test]
        fn every_map_the_writer_builds_passes(
            keys in proptest::collection::btree_map(
                proptest::prop_oneof![
                    proptest::collection::vec(0_u8..3, 0..10),
                    proptest::collection::vec(proptest::prelude::any::<u8>(), 0..6),
                ],
                proptest::prelude::any::<u64>(),
                0..80,
            )
        ) {
            let data = build(keys.iter().map(|(k, v)| (k, *v)));
            let shape = check(&data);
            proptest::prop_assert!(shape.is_ok(), "{shape:?} for {keys:?}");
            let longest = keys.keys().map(Vec::len).max().unwrap_or(0);
            proptest::prop_assert_eq!(shape.map(|s| (s.keys, s.longest_path)), Ok((keys.len() as u64, longest as u64)));
        }
    }

    /// The root's [`Total`] from [`Sums`] alone, and what [`NodeSet::root_total`] (narrow first) returns, for an FST
    /// whose nodes `down_from` accepts.
    fn both_totals(data: &[u8], max_path: u64) -> Option<(Result<Total>, Result<Total>)> {
        let root = data.len().checked_sub(FOOTER_LEN + 1)?;
        let nodes = NodeSet::down_from(data, root).ok()?;
        Some((
            nodes.sums::<Sums>(data, max_path),
            nodes.root_total(data, max_path),
        ))
    }

    /// What a stream over the keys finds: every value its key's rank.
    fn stream_ranks(data: &[u8]) -> bool {
        let map = fst::Map::new(data).unwrap();
        let mut stream = map.stream();
        let mut rank = 0;
        while let Some((_, v)) = stream.next() {
            if v != rank {
                return false;
            }
            rank += 1;
        }
        true
    }

    #[test]
    fn values_are_ranks_exactly_when_a_stream_says_so() {
        let keys = ["a", "ab", "abc", "b", "bcd", "c", "zebra"];
        let cases: Vec<(&str, Vec<u8>, bool)> = vec![
            ("ranks", ranks(&keys), true),
            ("empty map", build(Vec::<(&[u8], u64)>::new()), true),
            ("the empty key, 0", build([(&b""[..], 0)]), true),
            ("the empty key, 7", build([(&b""[..], 7)]), false),
            ("from 1", build(keys.iter().zip(1..)), false),
            (
                "a gap",
                build(keys.iter().zip([0, 1, 2, 4, 5, 6, 7])),
                false,
            ),
            (
                "a repeat",
                build(keys.iter().zip([0, 1, 2, 2, 3, 4, 5])),
                false,
            ),
            ("descending", build(keys.iter().zip((0..7).rev())), false),
            ("one key, 0", build([(&b"x"[..], 0)]), true),
            ("one key, 1", build([(&b"x"[..], 1)]), false),
            (
                "shared suffixes",
                ranks(&(0..2000).map(|i| format!("p/{i:05}/s")).collect::<Vec<_>>()),
                true,
            ),
        ];
        for (name, data, want) in cases {
            assert_eq!(stream_ranks(&data), want, "{name}: the stream");
            assert_eq!(check(&data).map(|s| s.ranks), Ok(want), "{name}");
        }
    }

    #[test]
    fn a_narrow_pass_gives_up_where_a_count_does_not_fit_and_the_wide_one_decides() {
        // Values past `u32`: a run start that does not fit, then an output total past `u64` (two keys near the top).
        for data in [
            build([(&b"a"[..], 1_u64 << 33), (&b"b"[..], (1 << 33) + 1)]),
            build([(&b"a"[..], u64::MAX - 1), (&b"b"[..], u64::MAX)]),
        ] {
            let root = data.len() - FOOTER_LEN - 1;
            let nodes = NodeSet::down_from(&data, root).unwrap();
            assert_eq!(nodes.sums::<Narrow>(&data, u64::MAX), Err(Narrow::TOO_WIDE));
            let (wide, total) = both_totals(&data, u64::MAX).unwrap();
            assert_eq!(total, wide);
            assert_eq!(
                total.map(|t| (t.keys, t.run)),
                Ok((2, Run::From(data_first(&data))))
            );
        }
        // A path past the bound: the narrow pass gives up, the wide one names the rule.
        let data = ranks(&["abcdef"]);
        assert_eq!(
            check_bounded(&data, 3).map_err(|e| e.what),
            Err("an FST path longer than its keys can be")
        );
    }

    /// The value of `data`'s first key.
    fn data_first(data: &[u8]) -> u64 {
        fst::Map::new(data).unwrap().stream().next().unwrap().1
    }

    fn check_bounded(data: &[u8], max_path: u64) -> Result<FstShape> {
        super::check(data, max_path)
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x1521_5244),
            ..proptest::test_runner::Config::default()
        })]

        /// On maps the writer builds (ranks, small values, values past `u32`) and on those with a byte changed, the
        /// narrow pass returns what the wide one does, or gives up and lets it decide (ROADMAP 15.2.44); and when
        /// the map is accepted, `ranks` is what a stream comparing values with ranks finds.
        #[test]
        fn narrow_and_wide_passes_agree_and_ranks_match_a_stream(
            keys in proptest::collection::btree_set(proptest::collection::vec(0_u8..4, 0..8), 0..60),
            values in proptest::prop_oneof![
                proptest::strategy::Just(0_u64),
                proptest::strategy::Just(1_u64),
                0_u64..4,
                proptest::prelude::any::<u64>(),
            ],
            flip in proptest::option::of((proptest::prelude::any::<proptest::sample::Index>(), proptest::prelude::any::<u8>())),
            max_path in proptest::prop_oneof![proptest::strategy::Just(u64::MAX), 0_u64..10],
        ) {
            // `values` picks the shape: ranks (0), ranks plus one (1), a few small values, or anything.
            let mut x = values;
            let entries: Vec<(Vec<u8>, u64)> = keys.iter().enumerate().map(|(i, k)| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let v = match values { 0 => i as u64, 1 => i as u64 + 1, 2 | 3 => x % 4, _ => x };
                (k.clone(), v)
            }).collect();
            let mut data = build(entries.iter().map(|(k, v)| (k, *v)));
            if let Some((at, byte)) = flip {
                let at = at.index(data.len());
                data[at] = byte;
            }
            if let Some((wide, total)) = both_totals(&data, max_path) {
                proptest::prop_assert_eq!(total, wide);
            }
            if let Ok(shape) = check_bounded(&data, max_path) {
                proptest::prop_assert_eq!(shape.ranks, stream_ranks(&data));
            }
        }
    }

    #[test]
    fn nodes_must_fill_the_payload() {
        // A spare byte between the header and the first node, or bytes that are not a node below the root.
        let ok = one_trans(&[1]);
        let mut gap = ok[..HEADER_LEN].to_vec();
        gap.push(0);
        gap.extend_from_slice(&ok[HEADER_LEN..]);
        let root = (gap.len() - 21) as u64;
        let n = gap.len();
        gap[n - 12..n - 4].copy_from_slice(&root.to_le_bytes());
        assert!(check(&gap).is_err());
        // A transition into the middle of a node (the leaf's count byte, 17).
        assert!(check(&one_trans(&[2])).is_err());
    }
}
