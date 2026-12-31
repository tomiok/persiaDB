//! The message limits (SPEC §12.2 "Message sizes", §14; ROADMAP 13.0.12, its message half; ADR-0079 item 11).
//!
//! Two settings, [`Limits`], and what follows from them: the refusal of a request message over the request limit
//! (made by the transport, rewritten by the request-id service), the check of a `Get` or `Search` response against
//! the response limit, and the blob cap. One constant beside them: the documents of a `Put` message. Every refusal
//! here is `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, and its message is the service's own text.

use tonic::Status;

use crate::{MAX_BLOB_BYTES, status};

/// The default of `--max-request-bytes` (SPEC §14): 17 MiB, above the 16 MiB of the longest JSON text `put_json`
/// takes (SPEC §6.4.1) and the 71 bytes a `PutRequest` adds at most, and above the longest `PutBlob` request the
/// blob cap allows (a constant assertion in `lib.rs`).
pub const DEFAULT_MAX_REQUEST_BYTES: u32 = 17 << 20;

/// The default of `--max-response-bytes` (SPEC §14): 128 MiB, above the longest text SPEC §12.2 computes for one
/// document's `get` (some 96 MiB).
pub const DEFAULT_MAX_RESPONSE_BYTES: u32 = 128 << 20;

/// The smallest value of either size flag (SPEC §14). It keeps the blob cap's subtraction above zero, and a
/// response that is only a `manifest_seq` always fits.
pub const MIN_MESSAGE_BYTES: u32 = 1024;

/// The most documents one `Put` message holds (SPEC §12.2): the bound of a `Search` page (§7.4). A constant, not a
/// setting. It bounds what a stream holds while its batch waits its turn, the length of one write job, and what
/// decoding the message takes: `persia-proto`'s codec refuses a message of more before it decodes it (ROADMAP 13.0.34).
pub const MAX_PUT_DOCUMENTS: usize = persia_proto::MAX_PUT_DOCUMENTS;

/// What a `GetBlobResponse` adds to its data at most (SPEC §12.2): the 5 bytes of the data's tag and length (the
/// length of at most 16 MiB takes four) and the 11 of the largest `manifest_seq`. `persia-proto` has the test.
const BLOB_RESPONSE_OVERHEAD: u32 = 16;

/// The flag of the request limit, as a status message names it.
const REQUEST_FLAG: &str = "--max-request-bytes";

/// The flag of the response limit, as a status message names it.
const RESPONSE_FLAG: &str = "--max-response-bytes";

/// The two settings of SPEC §12.2 "Message sizes", in bytes of an encoded message, without its five-byte prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// The longest request message the server reads.
    max_request_bytes: u32,
    /// The longest `Get`, `Search` or `GetBlob` response the server sends.
    max_response_bytes: u32,
}

impl Limits {
    /// The defaults of SPEC §14.
    pub(crate) const DEFAULT: Self =
        Self::new(DEFAULT_MAX_REQUEST_BYTES, DEFAULT_MAX_RESPONSE_BYTES);

    /// The limits of a server started with these two values. The binary's flags hold each to the range of SPEC
    /// §14; nothing here needs that range: a response limit under 16 leaves a blob cap of zero.
    pub(crate) const fn new(max_request_bytes: u32, max_response_bytes: u32) -> Self {
        Self {
            max_request_bytes,
            max_response_bytes,
        }
    }

    /// The request limit as the transport takes it: the longest length a message's prefix may declare.
    pub(crate) fn max_request_bytes(self) -> usize {
        // A `u32` fits a length of every target the server builds for; if not, the transport's own cap holds.
        usize::try_from(self.max_request_bytes).unwrap_or(usize::MAX)
    }

    /// The blob cap (SPEC §12.2): the most bytes of blob data one message carries, the smaller of
    /// [`MAX_BLOB_BYTES`] and the response limit less what a `GetBlobResponse` adds to its data. `PutBlob` refuses
    /// data over it and `GetBlob` a reference over it, so every blob `PutBlob` took fits a `GetBlob` answer the
    /// server sends, and `GetBlob` keeps the response limit before it reads anything.
    pub(crate) fn blob_cap(self) -> usize {
        // Checked: a response limit under the overhead, which the flags never give, leaves no room for data.
        let Some(room) = self.max_response_bytes.checked_sub(BLOB_RESPONSE_OVERHEAD) else {
            return 0;
        };
        usize::try_from(room).map_or(MAX_BLOB_BYTES, |room| room.min(MAX_BLOB_BYTES))
    }

    /// The refusal of a request message over the request limit (SPEC §12.2). The text names the limit and the
    /// flag, never the length the message declared: that length exists only in the transport's own text, which the
    /// server does not read (ADR-0079 item 11).
    pub(crate) fn request_too_long(self) -> Status {
        let max = self.max_request_bytes;
        status::limit(&format!(
            "a request message longer than {max} bytes: the server reads at most that ({REQUEST_FLAG})"
        ))
    }

    /// The most bytes of JSON text a `Get` or a `Search` job writes (SPEC §12.2; ROADMAP 13.0.35): the response limit less
    /// the two bytes, a tag and a length, that a response adds to its text at least. A text over it is in no response
    /// the server sends, and [`Limits::admit_response`] has the last word on one within it.
    pub(crate) fn max_response_text(self) -> usize {
        usize::try_from(self.max_response_bytes.saturating_sub(2)).unwrap_or(usize::MAX)
    }

    /// Whether `err` is the embedded API's refusal of a text over [`Limits::max_response_text`], by the message
    /// `Collection::get_json_within` documents: a search request breaks limits of its own with the same code.
    pub(crate) fn is_text_too_long(self, err: &persia::Error) -> bool {
        let max = self.max_response_text();
        err.code() == persia::ErrorCode::Limit
            && err.message() == format!("the JSON text is longer than the {max} bytes asked for")
    }

    /// The refusal of a response over the response limit (SPEC §12.2): `call` is `Get` or `Search`, and `levers` what the
    /// client can do about it, empty when the request has no lever. The text names the limit and the flag, not the
    /// response's length: the job stopped at the limit, so nobody knows it.
    pub(crate) fn response_too_long(self, call: &str, levers: &str) -> Status {
        let max = self.max_response_bytes;
        status::limit(&format!(
            "a {call} response longer than {max} bytes: the server sends at most that ({RESPONSE_FLAG}){levers}"
        ))
    }

    /// Refuses a response of `encoded` bytes that is over the response limit ([`Limits::response_too_long`]). A response
    /// of exactly the limit passes.
    pub(crate) fn admit_response(
        self,
        call: &str,
        encoded: usize,
        levers: &str,
    ) -> Result<(), Status> {
        let max = self.max_response_bytes;
        // A length that fits no `u32` is over every limit.
        if u32::try_from(encoded).is_ok_and(|encoded| encoded <= max) {
            return Ok(());
        }
        Err(self.response_too_long(call, levers))
    }

    /// Refuses blob data of `bytes` bytes that is over the blob cap (SPEC §12.2): `what` is how the call names
    /// its data, `call` the call. The text names the size and the cap, and the flag when the flag is what holds the
    /// cap under [`MAX_BLOB_BYTES`]. `bytes` is `None` for a size that fits no length of this target: over any cap.
    pub(crate) fn admit_blob(
        self,
        what: &str,
        call: &str,
        size: u64,
        bytes: Option<usize>,
    ) -> Result<(), Status> {
        let cap = self.blob_cap();
        if bytes.is_some_and(|bytes| bytes <= cap) {
            return Ok(());
        }
        let because = if cap < MAX_BLOB_BYTES {
            format!(" ({BLOB_RESPONSE_OVERHEAD} bytes under {RESPONSE_FLAG})")
        } else {
            String::new()
        };
        Err(status::limit(&format!(
            "{what} of {size} bytes: a {call} message carries at most {cap}{because}"
        )))
    }
}

/// Refuses a `Put` message of `count` documents that is over [`MAX_PUT_DOCUMENTS`] (SPEC §12.2). The text names
/// the count and the cap.
pub(crate) fn admit_documents(count: usize) -> Result<(), Status> {
    if count <= MAX_PUT_DOCUMENTS {
        return Ok(());
    }
    Err(status::limit(&format!(
        "a Put message of {count} documents: a message holds at most {MAX_PUT_DOCUMENTS}"
    )))
}

/// The largest value of `--max-request-bytes` (SPEC §14): 1 GiB, 1 073 741 824 bytes. Under the largest length a
/// gRPC message's prefix declares on purpose: the transport reserves the length a prefix declares, up to the limit,
/// before any byte of the body, and where that reservation fails the process ends (SPEC §12.2 "Message sizes"). A
/// limit of 4 GiB is a setting most machines cannot serve; this one still raises the default 60 times over.
pub(crate) const MAX_REQUEST_BYTES_CEILING: u32 = 1 << 30;

/// The value of `--max-request-bytes` (SPEC §14): [`parse_bytes`] up to [`MAX_REQUEST_BYTES_CEILING`].
pub(crate) fn parse_request_bytes(text: &str) -> Result<u32, String> {
    parse_bytes(text, MAX_REQUEST_BYTES_CEILING)
}

/// The value of `--max-response-bytes` (SPEC §14): [`parse_bytes`] up to 4 294 967 295, the largest length a gRPC
/// message's prefix declares.
pub(crate) fn parse_response_bytes(text: &str) -> Result<u32, String> {
    parse_bytes(text, u32::MAX)
}

/// The default of `--max-connections` (SPEC §14, §12.2 "Load limits"): the connections the server holds at a time.
pub const DEFAULT_MAX_CONNECTIONS: usize = 512;

/// The default of `--max-concurrent-requests` (SPEC §14, §12.2 "Load limits"): the calls the server serves at a time
/// over all connections, and the streams one connection may have open.
pub const DEFAULT_MAX_CONCURRENT_REQUESTS: usize = 128;

/// The default of `--request-timeout` (SPEC §14, §12.2 "Load limits"), in seconds.
pub const DEFAULT_REQUEST_TIMEOUT_SECONDS: u32 = 300;

/// The default of `--shutdown-timeout` (SPEC §14), in seconds: the stop bound.
pub const DEFAULT_SHUTDOWN_TIMEOUT_SECONDS: u32 = 5;

/// The largest value of `--request-timeout` and of `--shutdown-timeout` (SPEC §14), in seconds: one day.
pub(crate) const MAX_REQUEST_TIMEOUT_SECONDS: u32 = 86_400;

/// The largest value of a count flag (SPEC §14): 65 536, above any number of connections or calls one process serves
/// well, and small enough that every count is a length on every target.
pub(crate) const MAX_COUNT: u32 = 65_536;

/// The value of `--max-connections` (SPEC §14): [`parse_count`] of connections.
pub(crate) fn parse_connections(text: &str) -> Result<usize, String> {
    parse_count(text, "connections", MAX_COUNT).and_then(as_length)
}

/// The value of `--max-concurrent-requests` (SPEC §14): [`parse_count`] of calls.
pub(crate) fn parse_concurrent_requests(text: &str) -> Result<usize, String> {
    parse_count(text, "calls", MAX_COUNT).and_then(as_length)
}

/// The value of `--request-timeout` and of `--shutdown-timeout` (SPEC §14): [`parse_count`] of seconds, up to a day.
pub(crate) fn parse_timeout_seconds(text: &str) -> Result<u32, String> {
    parse_count(text, "seconds", MAX_REQUEST_TIMEOUT_SECONDS)
}

/// A count that a flag's range holds, as a length. It fits on every target the server builds for; the refusal is
/// for one where it would not.
fn as_length(count: u32) -> Result<usize, String> {
    usize::try_from(count).map_err(|_| format!("{count} is more than this machine can count"))
}

/// The value of a count flag (SPEC §14): decimal digits alone, from 1 to `max`. The form of [`parse_bytes`], with
/// the flag's own noun and range in its usage error.
fn parse_count(text: &str, what: &str, max: u32) -> Result<u32, String> {
    let range = format!("a count of {what} from 1 to {max}");
    // `str::parse` would take a leading `+`.
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("{range}, in decimal digits alone"));
    }
    match text.parse::<u32>() {
        Ok(count) if (1..=max).contains(&count) => Ok(count),
        // Digits that fit no `u32` are above the range, and zero is below it.
        _ => Err(format!("out of range: {range}")),
    }
}

/// The value of a size flag (SPEC §14): a count of bytes in decimal digits alone, from [`MIN_MESSAGE_BYTES`] to
/// `max`, the flag's own largest value. No sign, no separator, no unit suffix: one form to parse, to document and
/// to compare. Anything else is a usage error, with this text, which names the flag's own range.
fn parse_bytes(text: &str, max: u32) -> Result<u32, String> {
    let range = format!("a count of bytes from {MIN_MESSAGE_BYTES} to {max}");
    // `str::parse` would take a leading `+`.
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("{range}, in decimal digits alone"));
    }
    match text.parse::<u32>() {
        Ok(bytes) if (MIN_MESSAGE_BYTES..=max).contains(&bytes) => Ok(bytes),
        // Digits that fit no `u32` are above the range, and fewer than the floor below it.
        _ => Err(format!("out of range: {range}")),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use tonic::Code;

    use super::*;

    #[track_caller]
    fn assert_limit(status: &Status, message: &str) {
        assert_eq!(status.code(), Code::ResourceExhausted, "{status:?}");
        let name = status.metadata().get(status::ERROR_CODE_KEY).unwrap();
        assert_eq!(name.to_str().unwrap(), "PERSIA_LIMIT");
        assert_eq!(status.message(), message);
    }

    /// SPEC §14: the numbers are the contract, so they are written out.
    #[test]
    fn the_defaults_and_the_constants_are_the_specs() {
        assert_eq!(DEFAULT_MAX_REQUEST_BYTES, 17_825_792);
        assert_eq!(DEFAULT_MAX_RESPONSE_BYTES, 134_217_728);
        assert_eq!(MIN_MESSAGE_BYTES, 1_024);
        assert_eq!(MAX_REQUEST_BYTES_CEILING, 1_073_741_824);
        assert_eq!(MAX_PUT_DOCUMENTS, 10_000);
        assert_eq!(
            Limits::DEFAULT,
            Limits::new(17_825_792, 134_217_728),
            "the defaults"
        );
        assert_eq!(Limits::DEFAULT.max_request_bytes(), 17_825_792);
    }

    /// SPEC §12.2: the blob cap is the smaller of 16 MiB and the response limit less 16 bytes, at every setting.
    #[test]
    fn the_blob_cap_is_the_smaller_of_16_mib_and_the_response_limit_less_16() {
        let cap = |max_response_bytes| Limits::new(1_024, max_response_bytes).blob_cap();
        assert_eq!(Limits::DEFAULT.blob_cap(), 16_777_216);
        assert_eq!(cap(u32::MAX), 16_777_216);
        // Where the two meet: 16 MiB and 16 bytes.
        assert_eq!(cap(16_777_232), 16_777_216);
        assert_eq!(cap(16_777_233), 16_777_216);
        assert_eq!(cap(16_777_231), 16_777_215);
        assert_eq!(cap(1 << 20), 1_048_560);
        assert_eq!(cap(1_024), 1_008);
        // Under the flag's range, which only a caller of the library can pass: the subtraction is checked.
        assert_eq!(cap(17), 1);
        assert_eq!(cap(16), 0);
        assert_eq!(cap(15), 0);
        assert_eq!(cap(0), 0);
    }

    /// The request limit's refusal names the limit and the flag, and no other number.
    #[test]
    fn a_request_over_the_limit_names_the_limit_and_the_flag() {
        assert_limit(
            &Limits::DEFAULT.request_too_long(),
            "a request message longer than 17825792 bytes: the server reads at most that (--max-request-bytes)",
        );
        assert_limit(
            &Limits::new(1_024, 2_048).request_too_long(),
            "a request message longer than 1024 bytes: the server reads at most that (--max-request-bytes)",
        );
    }

    /// A response of exactly the limit passes and one a byte longer is refused; the refusal names both numbers,
    /// the flag and the levers.
    #[test]
    fn a_response_is_admitted_up_to_the_limit() {
        let limits = Limits::new(1_024, 2_048);
        for encoded in [0, 1, 2_047, 2_048] {
            limits.admit_response("Get", encoded, "").unwrap();
        }
        assert_limit(
            &limits.admit_response("Get", 2_049, "").unwrap_err(),
            "a Get response longer than 2048 bytes: the server sends at most that (--max-response-bytes)",
        );
        assert_limit(
            &limits
                .admit_response("Search", usize::MAX, "; try less")
                .unwrap_err(),
            "a Search response longer than 2048 bytes: the server sends at most that (--max-response-bytes); try less",
        );
        let widest = Limits::new(1_024, u32::MAX);
        widest.admit_response("Get", 4_294_967_295, "").unwrap();
        if let Ok(over) = usize::try_from(4_294_967_296_u64) {
            assert!(widest.admit_response("Get", over, "").is_err());
        }
    }

    /// Blob data of exactly the cap passes; the refusal names the size and the cap, and the flag only when the
    /// flag is what holds the cap under 16 MiB.
    #[test]
    fn blob_data_is_admitted_up_to_the_cap() {
        let admit = |limits: Limits, size: u64| {
            limits.admit_blob("blob data", "PutBlob", size, usize::try_from(size).ok())
        };
        admit(Limits::DEFAULT, 0).unwrap();
        admit(Limits::DEFAULT, 16_777_216).unwrap();
        assert_limit(
            &admit(Limits::DEFAULT, 16_777_217).unwrap_err(),
            "blob data of 16777217 bytes: a PutBlob message carries at most 16777216",
        );
        let lowered = Limits::new(1_024, 2_048);
        admit(lowered, 2_032).unwrap();
        assert_limit(
            &admit(lowered, 2_033).unwrap_err(),
            "blob data of 2033 bytes: a PutBlob message carries at most 2032 (16 bytes under \
             --max-response-bytes)",
        );
        // A size that fits no length of the target is over any cap.
        assert_limit(
            &Limits::DEFAULT
                .admit_blob("a blob", "GetBlob", u64::MAX, None)
                .unwrap_err(),
            "a blob of 18446744073709551615 bytes: a GetBlob message carries at most 16777216",
        );
    }

    /// 10 000 documents pass and 10 001 are refused, by their count.
    #[test]
    fn a_put_message_holds_at_most_10_000_documents() {
        for count in [0, 1, 9_999, 10_000] {
            admit_documents(count).unwrap();
        }
        assert_limit(
            &admit_documents(10_001).unwrap_err(),
            "a Put message of 10001 documents: a message holds at most 10000",
        );
        assert!(admit_documents(usize::MAX).is_err());
    }

    /// SPEC §14: decimal digits alone, from 1 024 to 1 073 741 824 for the request limit and to 4 294 967 295 for
    /// the response limit, and each usage error names its own flag's range.
    #[test]
    fn a_size_flag_is_a_plain_count_of_bytes_in_its_range() {
        const REQUEST: &str = "a count of bytes from 1024 to 1073741824";
        const RESPONSE: &str = "a count of bytes from 1024 to 4294967295";
        type Parser = fn(&str) -> Result<u32, String>;
        let flags: [(Parser, &str, &str, u32, &[&str]); 2] = [
            (
                parse_request_bytes,
                REQUEST,
                "1073741824",
                1_073_741_824,
                &["1073741825", "2147483648", "4294967295", "4294967296"],
            ),
            (
                parse_response_bytes,
                RESPONSE,
                "4294967295",
                u32::MAX,
                &["4294967296"],
            ),
        ];
        for (parse, range, largest, largest_bytes, above) in flags {
            assert_eq!(parse("1024"), Ok(1_024));
            assert_eq!(parse(largest), Ok(largest_bytes));
            assert_eq!(parse("1073741823"), Ok(1_073_741_823));
            assert_eq!(parse("17825792"), Ok(DEFAULT_MAX_REQUEST_BYTES));
            // Digits alone: zeros in front change no number.
            assert_eq!(parse("0001024"), Ok(1_024));
            let below = ["0", "1", "1023", "99999999999999999999999"];
            for outside in below.iter().chain(above) {
                let said = parse(outside).unwrap_err();
                assert_eq!(said, format!("out of range: {range}"), "{outside}");
            }
            for form in [
                "",
                " ",
                "+1024",
                "-1024",
                "1024 ",
                " 1024",
                "1_024",
                "1,024",
                "1.024",
                "1024.0",
                "1e6",
                "0x400",
                "1k",
                "1K",
                "1KiB",
                "17MiB",
                "17m",
                "max",
                "１０２４",
            ] {
                let said = parse(form).unwrap_err();
                assert_eq!(
                    said,
                    format!("{range}, in decimal digits alone"),
                    "{form:?}"
                );
            }
        }
        // What the request limit refuses above its ceiling, the response limit takes.
        assert_eq!(parse_response_bytes("1073741825"), Ok(1_073_741_825));
    }
    /// SPEC §14: the load flags' defaults and ranges are the contract, so they are written out; each end of a range
    /// is accepted and one outside it is not.
    #[test]
    fn the_load_flags_take_a_count_within_their_range() {
        fn out_of_range<T>(range: &str) -> Result<T, String> {
            Err(format!("out of range: {range}"))
        }
        assert_eq!(DEFAULT_MAX_CONNECTIONS, 512);
        assert_eq!(DEFAULT_MAX_CONCURRENT_REQUESTS, 128);
        assert_eq!(DEFAULT_REQUEST_TIMEOUT_SECONDS, 300);
        assert_eq!(MAX_COUNT, 65_536);
        assert_eq!(MAX_REQUEST_TIMEOUT_SECONDS, 86_400);

        assert_eq!(parse_connections("1"), Ok(1));
        assert_eq!(parse_connections("512"), Ok(512));
        assert_eq!(parse_connections("65536"), Ok(65_536));
        assert_eq!(parse_concurrent_requests("1"), Ok(1));
        assert_eq!(parse_concurrent_requests("65536"), Ok(65_536));
        assert_eq!(parse_timeout_seconds("1"), Ok(1));
        assert_eq!(parse_timeout_seconds("86400"), Ok(86_400));

        let connections = "a count of connections from 1 to 65536";
        let calls = "a count of calls from 1 to 65536";
        let seconds = "a count of seconds from 1 to 86400";
        for text in ["0", "65537", "99999999999"] {
            assert_eq!(parse_connections(text), out_of_range(connections), "{text}");
            assert_eq!(
                parse_concurrent_requests(text),
                out_of_range(calls),
                "{text}"
            );
        }
        for text in ["0", "86401", "99999999999"] {
            assert_eq!(parse_timeout_seconds(text), out_of_range(seconds), "{text}");
        }
        for text in ["", "+1", "-1", "1s", "1.0", "1_000", " 1", "0x1"] {
            assert_eq!(
                parse_timeout_seconds(text),
                Err(format!("{seconds}, in decimal digits alone")),
                "{text:?}"
            );
            assert_eq!(
                parse_connections(text),
                Err(format!("{connections}, in decimal digits alone")),
                "{text:?}"
            );
        }
    }
}
