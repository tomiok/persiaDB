//! A TCP relay in front of a real server, for these tests only: it passes the bytes of each connection on as they are
//! and breaks the connection where a test says. So the server is real and applies what it was sent, while the client
//! sees the cut. No container is stopped for it, so the other tests of this binary run beside it.

// A helper of these tests fails them by panicking.
#![allow(clippy::panic)]

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

/// What happens to one connection. Bytes are counted over the connection, HTTP heads included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Break {
    None,
    /// Closed on both sides once the server has been sent this many bytes: it saw a part of a request.
    Request(usize),
    /// Closed on both sides once the client has been sent this many bytes: with 0, the server has answered and the
    /// client never learns it.
    Answer(usize),
    /// The client is sent this many bytes and then nothing, on an open connection.
    Stall(usize),
}

pub struct Relay {
    pub endpoint: String,
    addr: SocketAddr,
    conns: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Relay {
    /// Relays to `upstream`; the n-th connection (from 0) breaks as `plan(n)` says.
    pub fn start(
        upstream: SocketAddr,
        plan: impl Fn(usize) -> Break + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (conns, stop) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (counted, stopped) = (Arc::clone(&conns), Arc::clone(&stop));
        thread::spawn(move || {
            for client in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(client) = client else { continue };
                let plan = plan(counted.fetch_add(1, Ordering::SeqCst));
                let Ok(server) = TcpStream::connect(upstream) else {
                    continue;
                };
                join(client, server, plan);
            }
        });
        Self {
            endpoint: format!("http://{addr}"),
            addr,
            conns,
            stop,
        }
    }

    /// Connections accepted so far.
    pub fn connections(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        // Unblocks the accept loop; a connection's threads end when either side closes it.
        self.stop.store(true, Ordering::SeqCst);
        drop(TcpStream::connect(self.addr));
    }
}

fn join(client: TcpStream, server: TcpStream, plan: Break) {
    client.set_nodelay(true).unwrap();
    server.set_nodelay(true).unwrap();
    let (client2, server2) = (client.try_clone().unwrap(), server.try_clone().unwrap());
    let (request, answer, stall) = match plan {
        Break::None => (usize::MAX, usize::MAX, false),
        Break::Request(bytes) => (bytes, usize::MAX, false),
        Break::Answer(bytes) => (usize::MAX, bytes, false),
        Break::Stall(bytes) => (usize::MAX, bytes, true),
    };
    thread::spawn(move || copy(client, server, request, false));
    thread::spawn(move || copy(server2, client2, answer, stall));
}

/// Copies at most `limit` bytes; at the first byte past them, closes both (or, with `stall`, drops what follows).
fn copy(mut from: TcpStream, mut to: TcpStream, limit: usize, stall: bool) {
    let mut left = limit;
    let mut buffer = vec![0; 64 * 1024];
    while let Ok(read @ 1..) = from.read(&mut buffer) {
        let passed = read.min(left);
        if to.write_all(&buffer[..passed]).is_err() {
            break;
        }
        left -= passed;
        if passed < read && !stall {
            break;
        }
    }
    // Either may be closed already.
    drop(from.shutdown(Shutdown::Both));
    drop(to.shutdown(Shutdown::Both));
}

/// A relay that keeps its first connection's bytes instead of passing them on, until [`Held::deliver`]: a request its
/// client gave up on that is still on its way. Every other connection passes unbroken.
pub struct Held {
    pub endpoint: String,
    upstream: SocketAddr,
    request: Receiver<Vec<u8>>,
}

impl Held {
    pub fn start(upstream: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let (sender, request) = mpsc::channel();
        // Ends with the test's process: a thread waiting for a connection holds nothing else.
        thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();
            thread::spawn(move || {
                let mut bytes = Vec::new();
                // Until the client closes it. A reset instead of a close is an error after the same bytes.
                drop(first.read_to_end(&mut bytes));
                drop(sender.send(bytes));
            });
            for client in listener.incoming().flatten() {
                if let Ok(server) = TcpStream::connect(upstream) {
                    join(client, server, Break::None);
                }
            }
        });
        Self {
            endpoint,
            upstream,
            request,
        }
    }

    /// Sends the kept request to the server and returns the HTTP status of its answer.
    pub fn deliver(&self, context: &str) -> u16 {
        let request = self
            .request
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("{context}: the client never gave up on its first request"));
        let mut server = TcpStream::connect(self.upstream).unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        server.write_all(&request).unwrap();
        let mut answer = Vec::new();
        let mut byte = [0];
        while !answer.ends_with(b"\r\n") {
            let read = server.read(&mut byte).unwrap();
            assert_eq!(read, 1, "{context}: closed after {answer:?}");
            answer.push(byte[0]);
        }
        let line = String::from_utf8(answer).unwrap();
        let status = line
            .split(' ')
            .nth(1)
            .and_then(|status| status.parse().ok());
        status.unwrap_or_else(|| panic!("{context}: {line:?}"))
    }
}
