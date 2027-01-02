//! An in-memory store behind a network that loses answers, delivers requests late and lets other writers run while one
//! of this writer's requests is under way (ADR-0081).

use core::ops::Range;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use persia_engine::manifest::Manifest;
use persia_engine::wal::{LogHeader, LogKind};
use persia_format::ByteSource;
use persia_storage::memory::MemoryStorage;
use persia_storage::retry::ManualClock;
use persia_storage::{
    Capabilities, Error, Key, KeyPrefix, ObjectMeta, ObjectVersion, Op, PutOutcome, Result, Storage,
};

/// What becomes of one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// It never arrives.
    Dropped,
    /// It arrives, and its answer does not.
    AnswerLost,
    /// No answer comes, and it arrives later: at [`Net::land`]. A read is dropped.
    Late,
    /// The store refuses it for good.
    Denied,
    /// It fails in a way that is not worth repeating, as with a missing bucket.
    Broken,
    /// The store's own code panics.
    Panics,
}

type Hook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    calls: u64,
    /// By the call's number, counted from 0.
    fates: BTreeMap<u64, Fate>,
    /// From this call on, every one has this fate.
    down: Option<(u64, Fate)>,
    /// Runs before the call of this number is sent, as if its writer had stalled there.
    hook: Option<(u64, Hook)>,
    late: Vec<Late>,
    /// Each object of the log that ever was in the store.
    logged: Vec<(Key, Bytes)>,
    log: Vec<(Op, String)>,
    no_strong_list: bool,
}

/// A write under way: a create, or a swap of the version given.
type Late = (Key, Bytes, Option<ObjectVersion>);

/// The fates of the requests from call `.0` on.
pub struct Held(u64, BTreeMap<u64, Fate>);

pub struct Net {
    pub store: Arc<MemoryStorage>,
    pub clock: Arc<ManualClock>,
    state: Mutex<State>,
}

impl Net {
    pub fn new() -> Arc<Self> {
        let start = std::time::UNIX_EPOCH + std::time::Duration::from_hours(500_000);
        let clock = Arc::new(ManualClock::new(start));
        Arc::new(Self {
            store: Arc::new(MemoryStorage::with_clock(clock.clone())),
            clock,
            state: Mutex::default(),
        })
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    /// How many requests were sent.
    pub fn calls(&self) -> u64 {
        self.with(|s| s.calls)
    }

    /// The fate of the `n`th request from now (0: the next).
    pub fn fate(&self, n: u64, fate: Fate) {
        self.with(|s| s.fates.insert(s.calls + n, fate));
    }

    /// From the `n`th request from now on, every one has `fate`, until [`Self::up`].
    pub fn down(&self, n: u64, fate: Fate) {
        self.with(|s| s.down = Some((s.calls + n, fate)));
    }

    pub fn up(&self) {
        self.with(|s| {
            s.down = None;
            s.fates.clear();
            s.hook = None;
        });
    }

    /// Takes the fates away while another writer runs in a hook: see [`Self::give_back`].
    pub fn hold(&self) -> Held {
        self.with(|s| Held(s.calls, std::mem::take(&mut s.fates)))
    }

    /// Gives a stalled writer its fates again: that of the request it stalled at, and those of its next ones.
    pub fn give_back(&self, Held(at, fates): Held) {
        self.with(|s| {
            let now = s.calls;
            let moved = |n| if n < at { n } else { n - at + now };
            s.fates = fates.into_iter().map(|(n, f)| (moved(n), f)).collect();
        });
    }

    /// Runs `hook` before the `n`th request from now is sent.
    pub fn stall(&self, n: u64, hook: impl FnOnce() + Send + 'static) {
        self.with(|s| s.hook = Some((s.calls + n, Box::new(hook))));
    }

    /// Delivers every late request.
    pub fn land(&self) {
        for (key, bytes, version) in self.with(|s| std::mem::take(&mut s.late)) {
            match version {
                None => drop(self.create(&key, bytes).unwrap()),
                Some(version) => match self.store.put_if_version(&key, bytes, &version) {
                    Ok(_) | Err(Error::Conflict { .. }) => {}
                    Err(e) => panic!("{e:?}"),
                },
            }
        }
    }

    fn create(&self, key: &Key, bytes: Bytes) -> Result<PutOutcome> {
        let made = self.store.put_if_absent(key, bytes.clone())?;
        if made == PutOutcome::Created && key.as_str().starts_with("wal/") {
            self.with(|s| s.logged.push((key.clone(), bytes)));
        }
        Ok(made)
    }

    /// Whether an object of the log that holds `word` was ever in the store, or is still on its way.
    pub fn may_be_logged(&self, word: &str) -> bool {
        let holds = |bytes: &Bytes| bytes.windows(word.len()).any(|w| w == word.as_bytes());
        self.with(|s| {
            let late = s.late.iter().map(|(key, bytes, _)| (key, bytes));
            let mut all = s.logged.iter().map(|(key, bytes)| (key, bytes)).chain(late);
            all.any(|(key, bytes)| key.as_str().starts_with("wal/") && holds(bytes))
        })
    }

    /// Deletes what the newest commit no longer needs of the log, as ADR-0082 lets a writer do: no fence, and not the
    /// newest object. ROADMAP 12.3.8 is to do it.
    pub fn sweep(&self) {
        let newest = self.keys("manifests/").pop().unwrap();
        let bytes = self.store.get(&Key::new(newest).unwrap()).unwrap();
        let wal_start = Manifest::decode(&bytes).unwrap().wal_start();
        let mut keys = self.keys("wal/");
        keys.pop();
        for key in keys {
            let key = Key::new(key).unwrap();
            let header = LogHeader::decode(&self.store.get(&key).unwrap()).unwrap();
            if header.n() < wal_start && header.kind() == LogKind::Records {
                self.store.delete(&key).unwrap();
            }
        }
    }

    pub fn log(&self) -> Vec<(Op, String)> {
        self.with(|s| s.log.clone())
    }

    pub fn without_strong_list(&self) {
        self.with(|s| s.no_strong_list = true);
    }

    pub fn keys(&self, prefix: &str) -> Vec<String> {
        let listed = self.store.list(&KeyPrefix::new(prefix).unwrap()).unwrap();
        listed.iter().map(|m| m.key.as_str().to_owned()).collect()
    }

    fn call<T>(
        &self,
        op: Op,
        target: &str,
        write: Option<Late>,
        send: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let (n, hook) = self.with(|s| {
            let n = s.calls;
            s.calls += 1;
            s.log.push((op, target.to_owned()));
            let due = s.hook.as_ref().is_some_and(|(at, _)| *at == n);
            (n, if due { s.hook.take() } else { None })
        });
        if let Some((_, hook)) = hook {
            hook();
        }
        let fate = self.with(|s| {
            let down = s.down.filter(|(from, _)| n >= *from).map(|(_, fate)| fate);
            s.fates.remove(&n).or(down)
        });
        let unanswered = || Error::Transient {
            op,
            target: target.to_owned(),
            source: "no answer".into(),
        };
        match fate {
            None => send(),
            Some(Fate::Panics) => panic!("the store's own bug"),
            Some(Fate::Dropped) => Err(unanswered()),
            Some(Fate::AnswerLost) => {
                let _ = send();
                Err(unanswered())
            }
            Some(Fate::Late) => {
                if let Some(write) = write {
                    self.with(|s| s.late.push(write));
                }
                Err(unanswered())
            }
            Some(Fate::Broken) => Err(Error::Io {
                op,
                target: target.to_owned(),
                source: std::io::Error::other("no bucket"),
            }),
            Some(Fate::Denied) => Err(Error::Denied {
                op,
                target: target.to_owned(),
                source: "no".into(),
            }),
        }
    }
}

impl Storage for Net {
    fn get_range(&self, key: &Key, range: Range<u64>) -> Result<ByteSource> {
        self.call(Op::GetRange, key.as_str(), None, || {
            self.store.get_range(key, range)
        })
    }

    fn get(&self, key: &Key) -> Result<Bytes> {
        self.call(Op::Get, key.as_str(), None, || self.store.get(key))
    }

    fn put(&self, key: &Key, _: Bytes) -> Result<()> {
        panic!("a plain put of {key}: it can land late (ADR-0081)");
    }

    fn put_if_absent(&self, key: &Key, data: Bytes) -> Result<PutOutcome> {
        let late = (key.clone(), data.clone(), None);
        self.call(Op::PutIfAbsent, key.as_str(), Some(late), || {
            self.create(key, data)
        })
    }

    fn get_versioned(&self, key: &Key) -> Result<(Bytes, ObjectVersion)> {
        self.call(Op::GetVersioned, key.as_str(), None, || {
            self.store.get_versioned(key)
        })
    }

    fn put_if_version(
        &self,
        key: &Key,
        data: Bytes,
        version: &ObjectVersion,
    ) -> Result<ObjectVersion> {
        let late = (key.clone(), data.clone(), Some(version.clone()));
        self.call(Op::PutIfVersion, key.as_str(), Some(late), || {
            self.store.put_if_version(key, data, version)
        })
    }

    fn list(&self, prefix: &KeyPrefix) -> Result<Vec<ObjectMeta>> {
        self.call(Op::List, prefix.as_str(), None, || self.store.list(prefix))
    }

    fn delete(&self, key: &Key) -> Result<()> {
        panic!("a delete of {key}: nothing is deleted yet (ROADMAP 12.3.8)");
    }

    fn capabilities(&self) -> Capabilities {
        let mut capabilities = self.store.capabilities();
        capabilities.strong_list &= !self.with(|s| s.no_strong_list);
        capabilities
    }
}
