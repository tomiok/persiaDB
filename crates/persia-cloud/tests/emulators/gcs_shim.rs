//! What fake-gcs-server lacks, for these tests only: the uploads of GCS's XML API, which `object_store` sends (`PUT
//! /bucket/object`, with `x-goog-if-generation-match: 0` for a conditional create). fake-gcs-server 1.56.1 answers them
//! 400; its JSON API uploads the same bytes under the same condition (`ifGenerationMatch=0`). This server turns the one
//! into the other and passes every other request on as it came.
//!
//! So the suite over it shows what Persia makes of a GCS-like server's answers, a real 412 included. It does not show
//! that GCS honours the header: no emulator does (SPEC §10.1.2, "What the emulators show").

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;

use crate::common::{Reply, Request, Response, Server};

/// fake-gcs-server's address, and the name it routes by.
const UPSTREAM: &str = "127.0.0.1:4443";
const HOST: &str = "localhost:4443";

pub fn start() -> Server {
    Server::start(|request| {
        // A 502 is `Transient`: a test then fails with the retries used up and the status, not in a thread's panic.
        Reply::Respond(answer(request).unwrap_or_else(|err| {
            Response::new(502).body(format!("fake-gcs-server did not answer: {err}"))
        }))
    })
}

fn answer(request: &Request) -> std::io::Result<Response> {
    if request.method != "PUT" {
        let headers: Vec<(&str, &str)> = request
            .headers
            .iter()
            .filter(|(name, _)| {
                !["host", "connection", "content-length"].contains(&name.to_lowercase().as_str())
            })
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        return send(&request.method, &request.target, &headers, &request.body);
    }
    let path = request.path();
    let (bucket, name) = path
        .strip_prefix('/')
        .and_then(|path| path.split_once('/'))
        .ok_or_else(|| std::io::Error::other("an upload names a bucket and an object"))?;
    let condition = match request.header("x-goog-if-generation-match") {
        None => String::new(),
        Some(generation) => format!("&ifGenerationMatch={}", encoded(generation)),
    };
    let target = format!(
        "/upload/storage/v1/b/{}/o?uploadType=media&name={}{condition}",
        encoded(bucket),
        encoded(name)
    );
    let answer = send("POST", &target, &[], &request.body)?;
    // GCS's XML API names the new object's generation in a header; the JSON API does in the body.
    Ok(match generation(&answer.body) {
        Some(generation) => answer.header("x-goog-generation", &generation),
        None => answer,
    })
}

/// `text` percent-encoded, every byte that is not a letter or a digit.
fn encoded(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() {
            out.push(char::from(byte));
        } else {
            write!(out, "%{byte:02X}").unwrap();
        }
    }
    out
}

/// The `"generation": "<digits>"` of an object resource.
fn generation(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    let (_, rest) = text.split_once("\"generation\"")?;
    let digits = rest.trim_start_matches([':', ' ', '"']);
    let (digits, _) = digits.split_once(|c: char| !c.is_ascii_digit())?;
    (!digits.is_empty()).then(|| digits.to_owned())
}

/// One request on a connection of its own, and its answer.
fn send(
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<Response> {
    let mut head = format!(
        "{method} {target} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        write!(head, "{name}: {value}\r\n").unwrap();
    }
    head.push_str("\r\n");
    let mut stream = TcpStream::connect(UPSTREAM)?;
    stream.set_nodelay(true)?;
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    read_answer(&mut BufReader::new(stream), method == "HEAD")
}

fn read_answer(reader: &mut impl BufRead, head: bool) -> std::io::Result<Response> {
    let bad = || std::io::Error::other("not an HTTP answer");
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .ok_or_else(bad)?;
    let mut response = Response::new(status);
    let (mut length, mut chunked) = (None, false);
    loop {
        line.clear();
        reader.read_line(&mut line)?;
        let Some((name, value)) = line.trim_end().split_once(':') else {
            break;
        };
        let value = value.trim();
        match name.to_lowercase().as_str() {
            "content-length" => length = Some(value.parse::<usize>().map_err(|_| bad())?),
            "transfer-encoding" => chunked = value.eq_ignore_ascii_case("chunked"),
            "connection" | "date" => {}
            _ => response = response.header(name, value),
        }
    }
    let mut body = Vec::new();
    if head {
        // Its length is the object's; no body follows, and none is sent on.
        response.head = true;
        body.resize(length.unwrap_or(0), 0);
    } else if chunked {
        loop {
            line.clear();
            reader.read_line(&mut line)?;
            let size = usize::from_str_radix(line.trim(), 16).map_err(|_| bad())?;
            if size == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + size, 0);
            reader.read_exact(&mut body[start..])?;
            reader.read_exact(&mut [0; 2])?;
        }
    } else if let Some(length) = length {
        body.resize(length, 0);
        reader.read_exact(&mut body)?;
    } else {
        reader.read_to_end(&mut body)?;
    }
    Ok(response.body(body))
}
