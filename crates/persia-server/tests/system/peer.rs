//! A raw HTTP/2 peer for the scenarios no client library would produce (`limits`): it writes the frames of a gRPC
//! call by hand, so a test decides what each DATA frame holds and whether a stream ever ends, and it reads the
//! server's answer: the status of a call, from the header block the server sent.
//!
//! The generated client sends whole messages, and [`support::raw`] a whole body that then ends. A length prefix
//! with nothing after it on a stream that stays open, a message cut into frames of one byte, a body that goes on
//! after the server refused it: those need the frames.
//!
//! Reading the answer needs HPACK (RFC 7541): the server's encoder indexes its headers and Huffman-codes its
//! strings. So this file has a decoder, of what a status holds and no more: the dynamic table with its eviction, the
//! static table's entries a response uses, and the Huffman codes of printable ASCII (every code of at most 15 bits;
//! a status is ASCII, its message percent-encoded). The codes are not a table copied by hand: the code is canonical,
//! so they follow from the symbols of each length in their order (RFC 7541 Appendix B), which is what
//! [`huffman_codes`] writes down. A header the decoder cannot read fails the test that reads it, with the bytes.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpStream;

use super::stop::{ACK, END_HEADERS, GOAWAY, HEADERS, PING, PREFACE, RST_STREAM, SETTINGS, frame};
use super::*;

const DATA: u8 = 0;
const WINDOW_UPDATE: u8 = 8;
/// `END_STREAM` on DATA and HEADERS.
const END_STREAM: u8 = 0x1;
/// `PADDED` and `PRIORITY` on HEADERS: the server sets neither, and this peer reads neither.
const PADDED_OR_PRIORITY: u8 = 0x8 | 0x20;

/// What the server sent on one stream.
#[derive(Debug, Default, Clone)]
pub(super) struct Answer {
    /// The fields of every header block of the stream, in order: the response's headers, then its trailers.
    pub(super) fields: Vec<(String, String)>,
    /// The bytes of its DATA frames: the response message with its five-byte prefix, if the call has one.
    pub(super) data: Vec<u8>,
    /// Whether the server ended the stream (`END_STREAM`): an answer.
    ended: bool,
    /// The error code of the server's `RST_STREAM`, if it sent one before the stream's end was read.
    reset: Option<u32>,
}

impl Answer {
    fn values(&self, name: &str) -> Vec<&str> {
        let named = self.fields.iter().filter(|(field, _)| field == name);
        named.map(|(_, value)| value.as_str()).collect()
    }

    /// The gRPC status of the call, as [`support::raw`] returns it: the code and the message of `grpc-status` and
    /// `grpc-message`, and of the metadata the request id, the error code and the `Put` count, each as often as
    /// the server sent it. The stream must have ended with an HTTP status of 200 and one `grpc-status`.
    #[track_caller]
    pub(super) fn status(&self, context: &str) -> Status {
        assert!(self.ended, "{context}: the stream did not end: {self:?}");
        assert_eq!(self.values(":status"), ["200"], "{context}: {self:?}");
        let codes = self.values("grpc-status");
        let [code] = codes.as_slice() else {
            panic!("{context}: not one grpc-status: {self:?}");
        };
        let code: i32 = code.parse().unwrap();
        let message = self.values("grpc-message").first().copied();
        let mut status = Status::new(Code::from(code), percent_decoded(message.unwrap_or("")));
        for key in [REQUEST_ID, ERROR_CODE, PUT_COUNT] {
            for value in self.values(key) {
                status.metadata_mut().append(key, value.parse().unwrap());
            }
        }
        status
    }
}

/// The text a `grpc-message` holds: `%XX` is the byte `XX`.
fn percent_decoded(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let digits = [rest.next().unwrap(), rest.next().unwrap()];
            let digits = std::str::from_utf8(&digits).unwrap();
            bytes.push(u8::from_str_radix(digits, 16).unwrap());
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).unwrap()
}

/// The Huffman code of HPACK for printable ASCII (RFC 7541 Appendix B), every symbol whose code has at most 15
/// bits: the code, its length, the symbol. The code is canonical: the symbols of one length are consecutive
/// numbers, and the first of a length is the number after the last of the length before, shifted to the new
/// length. So the lengths and the symbols in order are the whole table. `\` and the bytes outside printable ASCII
/// have longer codes, and no status the server sends holds them.
fn huffman_codes() -> Vec<(u32, u32, char)> {
    const BY_LENGTH: [(u32, &str); 10] = [
        (5, "012aceiost"),
        (6, " %-./3456789=A_bdfghlmnpru"),
        (7, ":BCDEFGHIJKLMNOPQRSTUVWYjkqvwxyz"),
        (8, "&*,;XZ"),
        (10, "!\"()?"),
        (11, "'+|"),
        (12, "#>"),
        (13, "\0$@[]~"),
        (14, "^}"),
        (15, "<`{"),
    ];
    let mut codes = Vec::new();
    let (mut code, mut length) = (0_u32, 5);
    for (bits, symbols) in BY_LENGTH {
        code <<= bits - length;
        length = bits;
        for symbol in symbols.chars() {
            codes.push((code, bits, symbol));
            code += 1;
        }
    }
    codes
}

/// The text of a Huffman-coded string: its codes, then fewer than eight bits of padding, all ones.
#[track_caller]
fn huffman_decoded(bytes: &[u8]) -> String {
    let codes = huffman_codes();
    let mut text = String::new();
    let (mut code, mut bits) = (0_u32, 0_u32);
    for byte in bytes {
        for shift in (0..8).rev() {
            code = code << 1 | u32::from(byte >> shift & 1);
            bits += 1;
            let found = codes
                .iter()
                .find(|(of, length, _)| (*of, *length) == (code, bits));
            if let Some((_, _, symbol)) = found {
                text.push(*symbol);
                (code, bits) = (0, 0);
            }
            assert!(
                bits <= 15,
                "a Huffman code this peer does not know: {bytes:?}"
            );
        }
    }
    assert!(
        bits < 8 && code == (1 << bits) - 1,
        "the padding of a Huffman-coded string: {bytes:?}"
    );
    text
}

/// What is left of a header block.
struct Block<'a>(&'a [u8]);

impl Block<'_> {
    fn byte(&mut self) -> u8 {
        let (first, rest) = self.0.split_first().unwrap();
        self.0 = rest;
        *first
    }

    /// An integer with a prefix of `prefix` bits (RFC 7541 §5.1).
    fn integer(&mut self, prefix: u32) -> usize {
        let mask = (1_u8 << prefix) - 1;
        let mut value = usize::from(self.byte() & mask);
        if value < usize::from(mask) {
            return value;
        }
        let mut shift = 0;
        loop {
            let byte = self.byte();
            value += usize::from(byte & 0x7f) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                return value;
            }
        }
    }

    /// A string (§5.2): Huffman-coded or not, as its first bit says.
    #[track_caller]
    fn string(&mut self) -> String {
        let coded = self.0.first().unwrap() & 0x80 != 0;
        let length = self.integer(7);
        let (bytes, rest) = self.0.split_at(length);
        self.0 = rest;
        if coded {
            huffman_decoded(bytes)
        } else {
            String::from_utf8(bytes.to_vec()).unwrap()
        }
    }
}

/// The decoder's side of one connection's HPACK state: the dynamic table, newest first.
struct Hpack {
    table: VecDeque<(String, String)>,
    /// The table's size as §4.1 counts it, and the most it may be.
    size: usize,
    max: usize,
}

impl Hpack {
    fn new() -> Self {
        Self {
            table: VecDeque::new(),
            size: 0,
            max: 4096,
        }
    }

    /// The entry of an index: the static table's (§Appendix A) up to 61, the dynamic table's from 62. Of the static
    /// table only what a gRPC response uses is written out; any other entry reads as a name no test asks for.
    #[track_caller]
    fn entry(&self, index: usize) -> (String, String) {
        let fixed = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        match index {
            0 => panic!("the index 0"),
            8 => fixed(":status", "200"),
            28 => fixed("content-length", ""),
            31 => fixed("content-type", ""),
            33 => fixed("date", ""),
            1..=61 => fixed(&format!("static-{index}"), ""),
            _ => self.table.get(index - 62).cloned().unwrap(),
        }
    }

    fn evict(&mut self) {
        while self.size > self.max {
            let (name, value) = self.table.pop_back().unwrap();
            self.size -= name.len() + value.len() + 32;
        }
    }

    fn insert(&mut self, name: &str, value: &str) {
        self.size += name.len() + value.len() + 32;
        self.table.push_front((name.to_owned(), value.to_owned()));
        self.evict();
    }

    /// The name of a literal field: a string when its index is 0, the indexed entry's otherwise.
    #[track_caller]
    fn name(&self, index: usize, block: &mut Block<'_>) -> String {
        if index == 0 {
            block.string()
        } else {
            self.entry(index).0
        }
    }

    /// The fields of one header block (§6), in order.
    #[track_caller]
    fn decoded(&mut self, block: &[u8]) -> Vec<(String, String)> {
        let mut block = Block(block);
        let mut fields = Vec::new();
        while let Some(first) = block.0.first().copied() {
            if first & 0x80 != 0 {
                fields.push(self.entry(block.integer(7)));
            } else if first & 0x40 != 0 {
                // A literal that the table takes.
                let name = self.name(block.integer(6), &mut block);
                let value = block.string();
                self.insert(&name, &value);
                fields.push((name, value));
            } else if first & 0x20 != 0 {
                self.max = block.integer(5);
                self.evict();
            } else {
                // A literal that the table does not take, indexed never or not.
                let name = self.name(block.integer(4), &mut block);
                fields.push((name, block.string()));
            }
        }
        fields
    }
}

/// What a peer writes its frames to: a socket, or a TLS stream over one.
pub(super) trait Socket: Read + Write {}

impl<S: Read + Write> Socket for S {}

/// One raw connection to the server, after the handshake.
pub(super) struct Peer {
    socket: Box<dyn Socket>,
    /// The next stream this peer opens: a client's are odd.
    next: u32,
    hpack: Hpack,
    answers: BTreeMap<u32, Answer>,
    /// Every GOAWAY read so far: its last stream id, its error code, and its debug data as text.
    pub(super) goaways: Vec<(u32, u32, String)>,
    /// Whether a PING is acknowledged. A peer that does not acknowledge the stop's PING keeps the server taking
    /// its new streams during the stop (the transport ends a connection gracefully in two steps).
    pub(super) acknowledges_pings: bool,
    /// How many of this peer's own PINGs the server acknowledged.
    acknowledged: u64,
    context: String,
}

impl Peer {
    /// Connects and shakes hands: the preface and an empty SETTINGS frame. The server's SETTINGS is acknowledged
    /// when it is read, with the first answer.
    pub(super) fn connect(addr: SocketAddr, context: &str) -> Self {
        Self::over(TcpStream::connect(addr).unwrap(), context)
    }

    /// [`Peer::connect`] over a socket the test connected: from an address of its choice (`strangers`).
    pub(super) fn over(socket: TcpStream, context: &str) -> Self {
        Self::over_any(Box::new(ready(socket)), context)
    }

    /// [`Peer::connect`] over TLS, with the handshake of `by`, which offers `h2`.
    pub(super) fn over_tls(addr: SocketAddr, by: &support::tls::Peer, context: &str) -> Self {
        let socket = ready(TcpStream::connect(addr).unwrap());
        Self::over_any(Box::new(by.blocking(socket)), context)
    }

    fn over_any(socket: Box<dyn Socket>, context: &str) -> Self {
        let mut peer = Self {
            socket,
            next: 1,
            hpack: Hpack::new(),
            answers: BTreeMap::new(),
            goaways: Vec::new(),
            acknowledges_pings: true,
            acknowledged: 0,
            context: context.to_owned(),
        };
        peer.write(PREFACE);
        peer.write(&frame(SETTINGS, 0, 0, &[]));
        peer
    }

    #[track_caller]
    fn write(&mut self, bytes: &[u8]) {
        if let Err(err) = self.socket.write_all(bytes) {
            panic!("{}: the server closed the connection: {err}", self.context);
        }
    }

    /// Starts the gRPC call `method` on a new stream, with the request id `id` if there is one, and does not end
    /// it. The header block is HPACK by hand, with no Huffman coding and nothing for the dynamic table: `:method
    /// POST` and `:scheme http` from the static table, the rest as literals.
    pub(super) fn open(&mut self, method: &str, id: Option<&str>) -> u32 {
        self.open_with(method, id, &[])
    }

    /// [`Peer::open`] with `more` header fields after its own, each a name and a value: a `grpc-timeout`, which
    /// this peer only sends and never times itself.
    pub(super) fn open_with(
        &mut self,
        method: &str,
        id: Option<&str>,
        more: &[(&str, &str)],
    ) -> u32 {
        let stream = self.next;
        self.next += 2;
        let text = |block: &mut Vec<u8>, text: &str| {
            let length = u8::try_from(text.len()).unwrap();
            assert!(length < 0x7f, "{text:?}");
            block.push(length);
            block.extend_from_slice(text.as_bytes());
        };
        let mut block = vec![0x83, 0x86, 0x04];
        text(&mut block, &format!("/persia.v1.PersiaService/{method}"));
        block.push(0x01);
        text(&mut block, "localhost");
        block.extend_from_slice(&[0x0f, 0x10]);
        text(&mut block, "application/grpc");
        let own = [("te", Some("trailers")), (REQUEST_ID, id)];
        let more = more.iter().map(|(name, value)| (*name, Some(*value)));
        for (name, value) in own.into_iter().chain(more) {
            if let Some(value) = value {
                block.push(0x00);
                text(&mut block, name);
                text(&mut block, value);
            }
        }
        self.write(&frame(HEADERS, END_HEADERS, stream, &block));
        stream
    }

    /// Starts a request that is no gRPC call of [`Peer::open`], on a new stream: one HEADERS frame of `block`, a
    /// header block the test encoded, which ends the stream if `end`. For the requests of `load`: a health check
    /// over HTTP/2, a header list over the transport's limit, a block that is no request at all.
    #[track_caller]
    pub(super) fn request(&mut self, block: &[u8], end: bool) -> u32 {
        let stream = self.next;
        self.next += 2;
        let flags = if end {
            END_HEADERS | END_STREAM
        } else {
            END_HEADERS
        };
        self.write(&frame(HEADERS, flags, stream, block));
        stream
    }

    /// Ends the stream of a call that was refused, as a client's library does when it reads the status. The server
    /// takes in what a refused call still sends (SPEC §12.2 "Load"), so until its client ends it, or for a second,
    /// the call's stream is one of those the connection may have open.
    pub(super) fn end_refused(&mut self, stream: u32) {
        self.send(stream, &[], true);
    }

    /// Reads until the server reset `stream`: the error code of its `RST_STREAM`. A connection that ends first
    /// fails the test.
    #[track_caller]
    pub(super) fn reset_of(&mut self, stream: u32) -> u32 {
        loop {
            if let Some(code) = self.answers.get(&stream).and_then(|answer| answer.reset) {
                return code;
            }
            self.read();
        }
    }

    /// Reads until the connection ended, taking in every frame before its end: how it ended, the end of the stream
    /// or a reset. A connection still open at the read's limit fails the test.
    #[track_caller]
    pub(super) fn until_closed(&mut self) -> &'static str {
        use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
        loop {
            match self.take() {
                Ok(()) => {}
                Err(err) if err.kind() == UnexpectedEof => return "the end of its stream",
                Err(err)
                    if matches!(err.kind(), ConnectionReset | ConnectionAborted | BrokenPipe) =>
                {
                    return "a reset";
                }
                Err(err) => panic!("{}: the connection did not end: {err}", self.context),
            }
        }
    }

    /// Resets `stream`, as a client that gives a call up does: `CANCEL`.
    #[track_caller]
    pub(super) fn cancel(&mut self, stream: u32) {
        self.write(&frame(RST_STREAM, 0, stream, &[0, 0, 0, 8]));
    }

    /// Whether the server ended `stream`, by what was read so far.
    pub(super) fn has_answered(&self, stream: u32) -> bool {
        self.answers.get(&stream).is_some_and(|answer| answer.ended)
    }

    /// Lets the server send `bytes` more on `stream` and on the connection: a `WINDOW_UPDATE` of each. A peer that
    /// never calls it reads one window of a response, 65 535 bytes, and the rest waits at the server.
    #[track_caller]
    pub(super) fn widen(&mut self, stream: u32, bytes: u32) {
        for of in [0, stream] {
            self.write(&frame(WINDOW_UPDATE, 0, of, &bytes.to_be_bytes()));
        }
    }

    /// Reads until the server has sent at least `bytes` of DATA on `stream`.
    #[track_caller]
    pub(super) fn until_data(&mut self, stream: u32, bytes: usize) {
        while self
            .answers
            .get(&stream)
            .is_none_or(|answer| answer.data.len() < bytes)
        {
            self.read();
        }
    }

    /// Reads until the server has sent at least `bytes` of DATA on `stream`: true, or false once the server ended the
    /// stream with fewer, as a refusal does. The error is the connection's end.
    pub(super) fn has_data(&mut self, stream: u32, bytes: usize) -> std::io::Result<bool> {
        loop {
            if let Some(answer) = self.answers.get(&stream) {
                if answer.data.len() >= bytes {
                    return Ok(true);
                }
                if answer.ended {
                    return Ok(false);
                }
            }
            self.take()?;
        }
    }

    /// Reads until the server has sent the header block of its response on `stream`, which no window holds back.
    #[track_caller]
    pub(super) fn until_head(&mut self, stream: u32) {
        while !self.answers.contains_key(&stream) {
            self.read();
        }
    }

    /// [`Peer::cancel`] for a peer whose connection the server may have closed.
    pub(super) fn try_cancel(&mut self, stream: u32) -> std::io::Result<()> {
        self.socket
            .write_all(&frame(RST_STREAM, 0, stream, &[0, 0, 0, 8]))
    }

    /// [`Peer::widen`] for a peer whose connection the server may have closed.
    pub(super) fn try_widen(&mut self, stream: u32, bytes: u32) -> std::io::Result<()> {
        for of in [0, stream] {
            let update = frame(WINDOW_UPDATE, 0, of, &bytes.to_be_bytes());
            self.socket.write_all(&update)?;
        }
        Ok(())
    }

    /// A PING whose acknowledgement nobody waits for: how a peer that must not read finds out that the server closed
    /// the connection, by the error of a later write.
    pub(super) fn ping_unread(&mut self) -> std::io::Result<()> {
        self.socket.write_all(&frame(PING, 0, 0, b"persia??"))
    }

    /// One DATA frame of `bytes` on `stream`, which it ends if `end`.
    #[track_caller]
    pub(super) fn send(&mut self, stream: u32, bytes: &[u8], end: bool) {
        let flags = if end { END_STREAM } else { 0 };
        self.write(&frame(DATA, flags, stream, bytes));
    }

    /// [`Peer::send`] for a peer whose connection the server may have closed: the write's error, if it failed.
    pub(super) fn try_send(&mut self, stream: u32, bytes: &[u8], end: bool) -> std::io::Result<()> {
        let flags = if end { END_STREAM } else { 0 };
        self.socket.write_all(&frame(DATA, flags, stream, bytes))
    }

    /// Reads one frame and takes it in, or fails the test: the server closed the connection, or sent nothing.
    #[track_caller]
    fn read(&mut self) {
        if let Err(err) = self.take() {
            panic!(
                "{}: no frame from the server: {err} (GOAWAYs read: {:?})",
                self.context, self.goaways
            );
        }
    }

    /// Reads one frame and takes it in: a header block or data into its stream's [`Answer`], a reset, a GOAWAY;
    /// SETTINGS and PING are acknowledged. An error is the connection's: the server closed it.
    fn take(&mut self) -> std::io::Result<()> {
        let mut head = [0_u8; 9];
        self.socket.read_exact(&mut head)?;
        let [high, middle, low, kind, flags, id @ ..] = head;
        let length = usize::from(high) << 16 | usize::from(middle) << 8 | usize::from(low);
        let stream = u32::from_be_bytes(id) & 0x7fff_ffff;
        let mut payload = vec![0; length];
        self.socket.read_exact(&mut payload)?;
        let context = &self.context;
        match kind {
            HEADERS => {
                assert_eq!(flags & END_HEADERS, END_HEADERS, "{context}: CONTINUATION");
                assert_eq!(flags & PADDED_OR_PRIORITY, 0, "{context}: a padded block");
                let fields = self.hpack.decoded(&payload);
                let answer = self.answers.entry(stream).or_default();
                answer.fields.extend(fields);
                answer.ended |= flags & END_STREAM != 0;
            }
            DATA => {
                let answer = self.answers.entry(stream).or_default();
                answer.data.extend_from_slice(&payload);
                answer.ended |= flags & END_STREAM != 0;
            }
            RST_STREAM => {
                let code = u32::from_be_bytes(*payload.first_chunk().unwrap());
                self.answers.entry(stream).or_default().reset = Some(code);
            }
            GOAWAY => {
                let (last, rest) = payload.split_first_chunk().unwrap();
                let (code, debug) = rest.split_first_chunk().unwrap();
                let last = u32::from_be_bytes(*last) & 0x7fff_ffff;
                let debug = String::from_utf8_lossy(debug).into_owned();
                self.goaways.push((last, u32::from_be_bytes(*code), debug));
            }
            SETTINGS if flags & ACK == 0 => self.socket.write_all(&frame(SETTINGS, ACK, 0, &[]))?,
            PING if flags & ACK != 0 => self.acknowledged += 1,
            PING if self.acknowledges_pings => {
                self.socket.write_all(&frame(PING, ACK, 0, &payload))?;
            }
            // WINDOW_UPDATE and the acknowledgement of SETTINGS: this peer sends far less than a window.
            _ => {}
        }
        Ok(())
    }

    /// A PING, and the frames up to its acknowledgement: the server's connection has taken in every frame this
    /// peer sent before it. Between two of them the peer sends a few small frames only, so the transport's bound
    /// on small DATA frames that no handler has read yet is never near (h2's `too_many_data_frames`).
    #[track_caller]
    pub(super) fn round_trip(&mut self) {
        let before = self.acknowledged;
        self.write(&frame(PING, 0, 0, b"persia!!"));
        while self.acknowledged == before {
            self.read();
        }
    }

    /// [`Peer::answer`] for a peer whose connection the server may close: nothing, when it ended before the
    /// stream was answered.
    pub(super) fn answer_or_the_end(&mut self, stream: u32) -> Option<Answer> {
        loop {
            if self.answers.get(&stream).is_some_and(|answer| answer.ended) {
                return self.answers.remove(&stream);
            }
            self.take().ok()?;
        }
    }

    /// Reads until the server answered `stream`: its [`Answer`], whose stream the server ended. A stream that the
    /// server reset without an answer fails the test.
    #[track_caller]
    pub(super) fn answer(&mut self, stream: u32) -> Answer {
        loop {
            if let Some(answer) = self.answers.get(&stream) {
                if answer.ended {
                    return self.answers.remove(&stream).unwrap();
                }
                assert_eq!(
                    answer.reset, None,
                    "{}: the server reset stream {stream} with no answer: {answer:?}",
                    self.context
                );
            }
            self.read();
        }
    }

    /// Reads until the server said that it is going away: the first GOAWAY of a stop.
    #[track_caller]
    pub(super) fn until_goaway(&mut self) {
        while self.goaways.is_empty() {
            self.read();
        }
    }

    /// One whole call: `body` in one DATA frame that ends the stream, and the answer.
    #[track_caller]
    pub(super) fn call(&mut self, method: &str, id: Option<&str>, body: &[u8]) -> Answer {
        let stream = self.open(method, id);
        self.send(stream, body, true);
        self.answer(stream)
    }
}

/// `socket` with no delay, and a read and a write that fail after [`LIMIT`] instead of hanging the test.
fn ready(socket: TcpStream) -> TcpStream {
    socket.set_nodelay(true).unwrap();
    socket.set_read_timeout(Some(LIMIT)).unwrap();
    socket.set_write_timeout(Some(LIMIT)).unwrap();
    socket
}

/// A protobuf varint.
fn varint(mut value: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let low = u8::try_from(value & 0x7f).unwrap();
        value >>= 7;
        if value == 0 {
            bytes.push(low);
            return bytes;
        }
        bytes.push(low | 0x80);
    }
}

/// One length-delimited field of a protobuf message: its tag, its length, its bytes.
fn field(number: u8, bytes: &[u8]) -> Vec<u8> {
    let mut encoded = vec![number << 3 | 2];
    encoded.extend(varint(bytes.len()));
    encoded.extend_from_slice(bytes);
    encoded
}

/// A `PutRequest` as bytes: the collection, then each document.
pub(super) fn put_request(collection: &str, documents_json: &[String]) -> Vec<u8> {
    let mut encoded = field(1, collection.as_bytes());
    for document in documents_json {
        encoded.extend(field(2, document.as_bytes()));
    }
    encoded
}

/// A message of two strings as bytes, its fields 1 and 2: a `GetRequest` or a `DeleteRequest` of a collection and
/// an id.
pub(super) fn of_a_collection_and_an_id(collection: &str, id: &str) -> Vec<u8> {
    let mut encoded = field(1, collection.as_bytes());
    encoded.extend(field(2, id.as_bytes()));
    encoded
}

/// A `GetBlobRequest` of `reference`, which has no annotation, as bytes.
pub(super) fn get_blob_request(reference: &proto::BlobRef) -> Vec<u8> {
    assert!(reference.user_meta.is_empty(), "{reference:?}");
    let mut encoded = field(1, reference.blob_id.as_bytes());
    encoded.push(2 << 3);
    encoded.extend(varint(usize::try_from(reference.size).unwrap()));
    encoded.extend(field(3, reference.mime.as_bytes()));
    encoded.push(4 << 3);
    encoded.extend(varint(usize::try_from(reference.chunk_size).unwrap()));
    field(1, &encoded)
}

/// The five bytes before a gRPC message: not compressed, and a length of `declared` bytes.
pub(super) fn prefix(declared: u32) -> [u8; 5] {
    let [a, b, c, d] = declared.to_be_bytes();
    [0, a, b, c, d]
}

/// One gRPC message: its prefix, which declares the payload's length, and the payload.
pub(super) fn prefixed(payload: &[u8]) -> Vec<u8> {
    let mut bytes = prefix(u32::try_from(payload.len()).unwrap()).to_vec();
    bytes.extend_from_slice(payload);
    bytes
}
