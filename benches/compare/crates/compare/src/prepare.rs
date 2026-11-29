//! MS MARCO passages to the canonical tiers (BENCHMARKS.md §6.6), deterministically.
//!
//! A tier of `n` documents is: every passage judged in `qrels.dev.small.tsv` (so the relevance qrels stay valid),
//! then the other passages in ascending order of a stable hash of `(seed, pid)` until `n - planted` passages,
//! written in pid order, with the planted documents spread evenly through the file. The tiers nest: the 200k tier
//! is a subset of the 500k tier, which is a subset of the 1M tier. Same inputs and seed, same bytes.
//!
//! Including every judged passage makes nDCG on a tier higher than on the full 8.8M collection (the distractors
//! are subsampled). It is the same for every engine, so the comparison stands; the absolute value is not an
//! MS MARCO leaderboard number and is never reported as one.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use compare_core::corpus::{CATEGORIES, Doc, planted_docs, sha256_file};
use compare_core::query::{Kind, Qrel, Query, clean_query_text, write_queries};
use compare_core::rng::mix;
use compare_core::schema::plain_words;
use serde::Serialize;

/// The tiers: name and document count (planted documents included).
pub const TIERS: [(&str, usize); 3] = [("200k", 200_000), ("500k", 500_000), ("1m", 1_000_000)];

/// Planted documents per tier.
pub const PLANTED: usize = 64;

/// What `prepare` wrote for one tier; also `prepare.json` beside the files.
#[derive(Debug, Serialize)]
pub struct TierOut {
    /// Tier name.
    pub tier: String,
    /// Documents written (planted included).
    pub docs: u64,
    /// Judged passages included.
    pub judged: usize,
    /// Planted documents.
    pub planted: usize,
    /// Passages whose bytes were not valid UTF-8 (replaced with U+FFFD, the same text for every engine).
    pub lossy_lines: u64,
    /// Fraction of documents per category: the selectivity of the `filtered` row (BENCHMARKS.md §7.3).
    pub category_selectivity: BTreeMap<String, f64>,
    /// File name -> SHA-256.
    pub sha256: BTreeMap<String, String>,
}

/// Prepares the named tiers of [`TIERS`] under `out/<tier>/` from the extracted MS MARCO files in `source`.
pub fn prepare(source: &Path, out: &Path, tiers: &[String], seed: u64) -> Result<Vec<TierOut>> {
    let wanted: Vec<(String, usize)> = TIERS
        .iter()
        .filter(|(t, _)| tiers.iter().any(|w| w == t))
        .map(|(t, n)| ((*t).to_owned(), *n))
        .collect();
    if wanted.is_empty() {
        bail!("no known tier in {tiers:?} (known: 200k, 500k, 1m)");
    }
    prepare_tiers(source, out, &wanted, PLANTED, seed)
}

/// [`prepare`] for any tier sizes and planted count (tests use small ones).
pub fn prepare_tiers(
    source: &Path,
    out: &Path,
    wanted: &[(String, usize)],
    planted_n: usize,
    seed: u64,
) -> Result<Vec<TierOut>> {
    let collection = source.join("collection.tsv");
    let qrels_path = source.join("qrels.dev.small.tsv");
    let queries_path = source.join("queries.dev.tsv");
    for p in [&collection, &qrels_path, &queries_path] {
        if !p.exists() {
            bail!("missing {} (run datasets/fetch.sh first)", p.display());
        }
    }
    let qrels = read_qrels(&qrels_path)?;
    let judged: BTreeSet<u64> = qrels
        .values()
        .flatten()
        .filter_map(|q| q.id.parse().ok())
        .collect();

    eprintln!("ranking passages by hash (seed {seed})...");
    let all_pids = read_pids(&collection)?;
    let mut others: Vec<(u64, u64)> = all_pids
        .iter()
        .filter(|p| !judged.contains(p))
        .map(|&p| (mix(seed ^ mix(p)), p))
        .collect();
    others.sort_unstable();
    let mut members: Vec<(String, usize, BTreeSet<u64>)> = Vec::new();
    for (tier, n) in wanted {
        let fill = n
            .checked_sub(judged.len() + planted_n)
            .context("tier smaller than its judged passages")?;
        let set: BTreeSet<u64> = judged
            .iter()
            .copied()
            .chain(others.iter().take(fill).map(|(_, p)| *p))
            .collect();
        members.push((tier.clone(), *n, set));
    }

    let relevance = relevance_queries(&queries_path, &qrels)?;
    let planted = planted_docs(planted_n);
    let planted_tokens: BTreeSet<&str> = planted.iter().map(|(_, t)| t.as_str()).collect();

    struct Writer {
        tier: String,
        n: usize,
        set: BTreeSet<u64>,
        w: BufWriter<File>,
        dir: PathBuf,
        written: u64,
        passages: usize,
        next_planted: usize,
        lossy: u64,
        cats: BTreeMap<String, u64>,
    }
    let mut writers = Vec::new();
    for (tier, n, set) in members {
        let dir = out.join(&tier);
        std::fs::create_dir_all(&dir)?;
        let w = BufWriter::with_capacity(1 << 20, File::create(dir.join("corpus.jsonl"))?);
        writers.push(Writer {
            tier,
            n,
            set,
            w,
            dir,
            written: 0,
            passages: 0,
            next_planted: 0,
            lossy: 0,
            cats: BTreeMap::new(),
        });
    }

    eprintln!("writing tiers...");
    let mut reader = BufReader::with_capacity(1 << 20, File::open(&collection)?);
    let mut line = Vec::new();
    let emit = |w: &mut Writer, doc: &Doc| -> Result<()> {
        serde_json::to_writer(&mut w.w, doc)?;
        w.w.write_all(b"\n")?;
        w.written += 1;
        *w.cats.entry(doc.fields.category.clone()).or_default() += 1;
        Ok(())
    };
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&line);
        let lossy = matches!(text, std::borrow::Cow::Owned(_));
        let Some((pid, body)) = text.trim_end_matches(['\n', '\r']).split_once('\t') else {
            continue;
        };
        let Ok(pid_n) = pid.parse::<u64>() else {
            continue;
        };
        let mut doc: Option<Doc> = None;
        for w in &mut writers {
            if !w.set.contains(&pid_n) {
                continue;
            }
            let d = doc.get_or_insert_with(|| Doc::new(pid, body));
            if plain_words(&d.fields.body)
                .iter()
                .flatten()
                .any(|x| planted_tokens.contains(x.as_str()))
            {
                bail!("passage {pid} holds a planted token; change the planted token scheme");
            }
            emit(w, d)?;
            w.passages += 1;
            if lossy {
                w.lossy += 1;
            }
            // Planted document i goes after passage ⌊(i+1)·passages/(PLANTED+1)⌋.
            let real = w.n - planted_n;
            while w.next_planted < planted_n
                && w.passages >= (w.next_planted + 1) * real / (planted_n + 1)
            {
                let (p, _) = planted.get(w.next_planted).context("planted index")?;
                emit(w, p)?;
                w.next_planted += 1;
            }
        }
    }

    let mut outs = Vec::new();
    for mut w in writers {
        while w.next_planted < planted_n {
            let (p, _) = planted.get(w.next_planted).context("planted index")?;
            emit(&mut w, p)?;
            w.next_planted += 1;
        }
        w.w.flush()?;
        drop(w.w);
        if usize::try_from(w.written)? != w.n {
            bail!(
                "tier {}: wrote {} documents, expected {}",
                w.tier,
                w.written,
                w.n
            );
        }
        write_queries(&w.dir.join("relevance.jsonl"), &relevance)?;
        let mut sha256 = BTreeMap::new();
        for f in ["corpus.jsonl", "relevance.jsonl"] {
            sha256.insert(f.to_owned(), sha256_file(&w.dir.join(f))?);
        }
        let total = w.written as f64;
        let category_selectivity = CATEGORIES
            .iter()
            .map(|c| {
                (
                    (*c).to_owned(),
                    *w.cats.get(*c).unwrap_or(&0) as f64 / total,
                )
            })
            .collect();
        let o = TierOut {
            tier: w.tier.clone(),
            docs: w.written,
            judged: judged.len(),
            planted: planted_n,
            lossy_lines: w.lossy,
            category_selectivity,
            sha256,
        };
        std::fs::write(w.dir.join("prepare.json"), serde_json::to_vec_pretty(&o)?)?;
        outs.push(o);
    }
    Ok(outs)
}

fn read_pids(collection: &Path) -> Result<Vec<u64>> {
    let mut out = Vec::with_capacity(8_841_823);
    let mut r = BufReader::with_capacity(1 << 20, File::open(collection)?);
    let mut line = Vec::new();
    loop {
        line.clear();
        if r.read_until(b'\n', &mut line)? == 0 {
            return Ok(out);
        }
        let end = line.iter().position(|&b| b == b'\t').unwrap_or(0);
        if let Some(pid) = std::str::from_utf8(line.get(..end).unwrap_or_default())
            .ok()
            .and_then(|s| s.parse().ok())
        {
            out.push(pid);
        }
    }
}

/// `qid -> judgments` from a TREC qrels file (`qid 0 pid grade`).
pub fn read_qrels(path: &Path) -> Result<BTreeMap<String, Vec<Qrel>>> {
    let mut out: BTreeMap<String, Vec<Qrel>> = BTreeMap::new();
    for (i, line) in BufReader::new(File::open(path)?).lines().enumerate() {
        let line = line?;
        let f: Vec<&str> = line.split_whitespace().collect();
        let [qid, _, pid, grade] = f.as_slice() else {
            bail!("qrels line {}: {line:?}", i + 1)
        };
        out.entry((*qid).to_owned()).or_default().push(Qrel {
            id: (*pid).to_owned(),
            grade: grade.parse().with_context(|| format!("grade {grade}"))?,
        });
    }
    Ok(out)
}

fn relevance_queries(path: &Path, qrels: &BTreeMap<String, Vec<Qrel>>) -> Result<Vec<Query>> {
    let mut out = Vec::new();
    for line in BufReader::new(File::open(path)?).lines() {
        let line = line?;
        let Some((qid, text)) = line.split_once('\t') else {
            continue;
        };
        let Some(judgments) = qrels.get(qid) else {
            continue;
        };
        out.push(Query {
            id: qid.to_owned(),
            kind: Kind::Relevance,
            words: clean_query_text(text),
            filter: None,
            sort: None,
            facet: None,
            source_doc: None,
            typo: None,
            qrels: judgments.clone(),
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    if out.len() != qrels.len() {
        bail!(
            "{} judged queries but {} found in {}",
            qrels.len(),
            out.len(),
            path.display()
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn fixture(dir: &Path, passages: usize) {
        let mut c = String::new();
        for i in 0..passages {
            writeln!(c, "{i}\tpassage number {i} about topic{}", i % 7).unwrap();
        }
        std::fs::write(dir.join("collection.tsv"), c).unwrap();
        std::fs::write(
            dir.join("qrels.dev.small.tsv"),
            "1\t0\t5\t1\n1\t0\t9\t1\n2\t0\t300\t1\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("queries.dev.tsv"),
            "1\twhat is topic5?\n2\tTopic-3 \"x\"\n3\tunjudged\n",
        )
        .unwrap();
    }

    #[test]
    fn tiers_are_deterministic_nested_and_hold_the_judged_passages() {
        // Shrunken tiers through the same code path: 200 judged-including documents over 1000 passages.
        let src = tempfile::tempdir().unwrap();
        fixture(src.path(), 1000);
        let qrels = read_qrels(&src.path().join("qrels.dev.small.tsv")).unwrap();
        assert_eq!(qrels["1"].len(), 2);
        let rel = relevance_queries(&src.path().join("queries.dev.tsv"), &qrels).unwrap();
        assert_eq!(rel.len(), 2);
        assert_eq!(rel[0].words, ["what", "is", "topic5"]);
        assert_eq!(rel[1].words, ["topic", "3", "x"]);
        assert!(prepare(src.path(), src.path(), &["nope".into()], 1).is_err());

        let tiers = [("small".to_owned(), 100), ("big".to_owned(), 300)];
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let oa = prepare_tiers(src.path(), a.path(), &tiers, 4, 7).unwrap();
        let ob = prepare_tiers(src.path(), b.path(), &tiers, 4, 7).unwrap();
        assert_eq!(oa[0].sha256, ob[0].sha256, "same seed, same bytes");
        assert_eq!(oa[1].sha256, ob[1].sha256);
        let read = |d: &Path, t: &str| {
            compare_core::corpus::CorpusReader::read_all(&d.join(t).join("corpus.jsonl")).unwrap()
        };
        let small = read(a.path(), "small");
        let big = read(a.path(), "big");
        assert_eq!((small.len(), big.len()), (100, 300));
        let ids = |v: &[Doc]| v.iter().map(|d| d.id.clone()).collect::<BTreeSet<_>>();
        assert!(ids(&small).is_subset(&ids(&big)), "tiers nest");
        for judged in ["5", "9", "300"] {
            assert!(ids(&small).contains(judged), "judged passage {judged} kept");
        }
        let planted: Vec<usize> = small
            .iter()
            .enumerate()
            .filter(|(_, d)| d.id.starts_with("planted-"))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(planted.len(), 4);
        assert!(
            planted[0] > 0 && planted[3] < 99,
            "spread, not bunched at an end: {planted:?}"
        );
        let other = tempfile::tempdir().unwrap();
        let oc = prepare_tiers(src.path(), other.path(), &tiers, 4, 8).unwrap();
        assert_ne!(
            oa[0].sha256["corpus.jsonl"], oc[0].sha256["corpus.jsonl"],
            "the seed matters"
        );
    }
}
