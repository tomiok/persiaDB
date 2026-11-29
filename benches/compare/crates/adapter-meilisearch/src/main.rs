//! Meilisearch adapter: HTTP over loopback to the pinned container (docker-compose.meilisearch.yml). Its rows are
//! embedded-against-server (BENCHMARKS.md §4.3) and are only ever reported under that caption, never in the verdict.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use compare_core::corpus::Doc;
use compare_core::engine::{Engine, EngineInfo, EngineOptions, Knob, Outcome, Segments};
use compare_core::query::{Filter, Kind, Query, SortSpec};
use compare_core::schema::ANALYZER;
use serde_json::{Value, json};
use ureq::Agent;

/// The pin, as in docker-compose.meilisearch.yml (checked by a test).
const IMAGE: &str = "getmeili/meilisearch:v1.58.0@sha256:cee0d2e31191594ff8e1651eb144aabd95b389a0bc3532327ecfb9ed91dffe7e";
const CONTAINER: &str = "persia-compare-meili";
const INDEX: &str = "docs";
const DEFAULT_URL: &str = "http://127.0.0.1:7700";

struct Meili {
    agent: Agent,
    url: String,
    /// The last enqueued task of the current batch: `commit` waits for it.
    pending: Option<u64>,
    /// The typo tolerance the index is set to.
    typo: Option<bool>,
}

fn agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into()
}

impl Meili {
    fn new(opts: &EngineOptions) -> Self {
        Self {
            agent: agent(),
            url: opts
                .meili_url
                .clone()
                .unwrap_or_else(|| DEFAULT_URL.to_owned()),
            pending: None,
            typo: None,
        }
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value)> {
        let url = format!("{}{path}", self.url);
        let mut resp = match (method, body) {
            ("GET", _) => self.agent.get(&url).call()?,
            ("DELETE", _) => self.agent.delete(&url).call()?,
            ("POST", Some(b)) => self.agent.post(&url).send_json(b)?,
            ("PATCH", Some(b)) => self.agent.patch(&url).send_json(b)?,
            _ => bail!("unsupported call {method} {path}"),
        };
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string()?;
        let v = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        Ok((status, v))
    }

    fn ok(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let (status, v) = self.call(method, path, body)?;
        if !(200..300).contains(&status) {
            bail!("{method} {path}: HTTP {status}: {v}");
        }
        Ok(v)
    }

    fn task_of(v: &Value) -> Result<u64> {
        v["taskUid"]
            .as_u64()
            .with_context(|| format!("no taskUid in {v}"))
    }

    /// Waits until the task is processed; `succeeded` is the acknowledgement (LMDB commit, EQUIVALENCE.md).
    fn wait(&self, task: u64) -> Result<()> {
        loop {
            let v = self.ok("GET", &format!("/tasks/{task}"), None)?;
            match v["status"].as_str() {
                Some("succeeded") => return Ok(()),
                Some("failed" | "canceled") => bail!("task {task}: {v}"),
                _ => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }

    fn settings(typo: bool) -> Value {
        json!({
            "searchableAttributes": ["body"],
            "displayedAttributes": ["id", "body"],
            "filterableAttributes": ["category", "year"],
            "sortableAttributes": ["popularity"],
            "stopWords": ANALYZER.stopwords,
            "typoTolerance": {"enabled": typo},
            "pagination": {"maxTotalHits": 1000},
        })
    }

    fn set_typo(&mut self, typo: bool) -> Result<()> {
        if self.typo == Some(typo) {
            return Ok(());
        }
        let t = Self::task_of(&self.ok(
            "PATCH",
            &format!("/indexes/{INDEX}/settings"),
            Some(&Self::settings(typo)),
        )?)?;
        self.wait(t)?;
        self.typo = Some(typo);
        Ok(())
    }

    fn wait_healthy(&self, deadline: Duration) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < deadline {
            if matches!(self.call("GET", "/health", None), Ok((200, _))) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        bail!("Meilisearch not healthy at {} after {deadline:?}", self.url)
    }
}

fn docker(args: &[&str]) -> Result<String> {
    let out = Command::new("docker")
        .args(args)
        .output()
        .context("run docker")?;
    if !out.status.success() {
        bail!(
            "docker {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

impl Engine for Meili {
    fn info(_opts: &EngineOptions) -> Result<EngineInfo> {
        Ok(EngineInfo {
            name: "meilisearch".to_owned(),
            version: IMAGE.to_owned(),
            category: "server (reported only under the BENCHMARKS.md §4.3 caption)".to_owned(),
            knobs: vec![
                Knob::new("image", IMAGE, "pinned by digest (BENCHMARKS.md §3.6)"),
                Knob::new(
                    "container memory",
                    "--memory 8g (mem_limit in the compose file)",
                    "explicit limit; CPUs not limited",
                ),
                Knob::new(
                    "MEILI_ENV / MEILI_NO_ANALYTICS",
                    "development / true",
                    "loopback only, no master key",
                ),
                Knob::new(
                    "durability",
                    "a document batch is acknowledged when its task is `succeeded`",
                    "LMDB commits the task's write transaction before that; not verified by this harness \
                     (re-read the pinned version's docs, BENCHMARKS.md §3.9)",
                ),
                Knob::new("searchableAttributes", "[body]", "the analyzed field"),
                Knob::new("stopWords", "persia en list", "the shared list"),
                Knob::new(
                    "stemming",
                    "none",
                    "Meilisearch has no stemmer: not equivalent to the shared analyzer",
                ),
                Knob::new(
                    "tokenizer",
                    "charabia (default)",
                    "not UAX#29 word for word",
                ),
                Knob::new(
                    "typoTolerance.enabled",
                    "false on exact rows, true on the typo variant",
                    "BENCHMARKS.md §5",
                ),
                Knob::new(
                    "matchingStrategy",
                    "all",
                    "every word required, as the AND rows",
                ),
                Knob::new(
                    "rankingRules",
                    "defaults",
                    "words, typo, proximity, attribute, sort, exactness; not BM25",
                ),
                Knob::new(
                    "filterable / sortable",
                    "category, year / popularity",
                    "filter, sort and facet rows",
                ),
                Knob::new(
                    "attributesToRetrieve",
                    "[id]",
                    "id only, as on every engine",
                ),
            ],
        })
    }

    fn create(_dir: &Path, opts: &EngineOptions) -> Result<Self> {
        let mut m = Self::new(opts);
        m.wait_healthy(Duration::from_secs(60))?;
        let (status, v) = m.call("DELETE", &format!("/indexes/{INDEX}"), None)?;
        if status == 202 {
            // Deleting an index that does not exist is accepted, then fails as `index_not_found`: nothing to clean.
            if let Err(e) = m.wait(Self::task_of(&v)?) {
                if !format!("{e:#}").contains("index_not_found") {
                    return Err(e);
                }
            }
        }
        m.wait(Self::task_of(&m.ok(
            "POST",
            "/indexes",
            Some(&json!({"uid": INDEX, "primaryKey": "id"})),
        )?)?)?;
        m.set_typo(false)?;
        Ok(m)
    }

    fn index(&mut self, docs: &[Doc]) -> Result<()> {
        let body: Vec<Value> = docs
            .iter()
            .map(|d| {
                json!({"id": d.id, "body": d.fields.body, "category": d.fields.category,
                       "year": d.fields.year, "popularity": d.fields.popularity})
            })
            .collect();
        let v = self.ok(
            "POST",
            &format!("/indexes/{INDEX}/documents"),
            Some(&Value::Array(body)),
        )?;
        self.pending = Some(Self::task_of(&v)?);
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        if let Some(t) = self.pending.take() {
            self.wait(t)?;
        }
        Ok(())
    }

    fn prepare_queries(&mut self, _opts: &EngineOptions) -> Result<Segments> {
        Ok(Segments::default())
    }

    fn variants() -> &'static [&'static str] {
        &["exact", "typo"]
    }

    fn relevance_variants() -> &'static [&'static str] {
        &["default"]
    }

    fn unsupported(kind: Kind) -> Option<&'static str> {
        (kind == Kind::Or)
            .then_some("no disjunction: matchingStrategy `last`/`frequency` drop words, not OR")
    }

    fn select_variant(&mut self, variant: &str) -> Result<()> {
        self.set_typo(matches!(variant, "typo" | "default"))
    }

    fn search(&mut self, q: &Query, variant: &str, k: usize) -> Result<Outcome> {
        let text = if q.kind == Kind::Phrase {
            format!("\"{}\"", q.text())
        } else {
            q.text()
        };
        let mut body = json!({"q": text, "limit": k, "attributesToRetrieve": ["id"], "matchingStrategy": "all"});
        if q.kind == Kind::Relevance {
            // Meilisearch's own default for natural-language questions.
            body["matchingStrategy"] = json!("last");
        }
        if let Some(Filter::Category(c)) = &q.filter {
            body["filter"] = json!(format!("category = {}", serde_json::to_string(c)?));
        }
        if let Some(SortSpec::PopularityDesc) = q.sort {
            body["sort"] = json!(["popularity:desc"]);
        }
        if let Some(f) = &q.facet {
            body["facets"] = json!([f]);
        }
        let v = self.ok("POST", &format!("/indexes/{INDEX}/search"), Some(&body))?;
        let ids = v["hits"]
            .as_array()
            .context("no hits array")?
            .iter()
            .map(|h| {
                h["id"]
                    .as_str()
                    .map(str::to_owned)
                    .context("hit without id")
            })
            .collect::<Result<Vec<_>>>()?;
        let facet_values = q.facet.as_ref().map_or(0, |f| {
            v["facetDistribution"][f]
                .as_object()
                .map_or(0, serde_json::Map::len)
        });
        Ok(Outcome {
            ids,
            level: (variant != "exact").then(|| variant.to_owned()),
            truncated: false,
            facet_values,
        })
    }

    fn doc_count(&mut self) -> Result<u64> {
        self.ok("GET", &format!("/indexes/{INDEX}/stats"), None)?["numberOfDocuments"]
            .as_u64()
            .context("no count")
    }

    fn fetch_body(&mut self, id: &str) -> Result<Option<String>> {
        let (status, v) = self.call(
            "GET",
            &format!("/indexes/{INDEX}/documents/{id}?fields=body"),
            None,
        )?;
        match status {
            404 => Ok(None),
            200 => Ok(v["body"].as_str().map(str::to_owned)),
            s => bail!("fetch {id}: HTTP {s}: {v}"),
        }
    }

    fn size_on_disk(_dir: &Path, opts: &EngineOptions) -> Result<u64> {
        let data = opts
            .meili_data
            .as_ref()
            .context("EngineOptions::meili_data (the container's data dir)")?;
        compare_core::sys::dir_size(data)
    }

    fn close(self) -> Result<()> {
        Ok(())
    }

    fn open_cold(_dir: &Path, opts: &EngineOptions) -> Result<Self> {
        // New process: restart the container (its caches start empty), then wait until it serves.
        docker(&["restart", CONTAINER])?;
        let mut m = Self::new(opts);
        m.wait_healthy(Duration::from_secs(600))?;
        m.typo = Some(false);
        Ok(m)
    }

    fn index_files(_dir: &Path) -> Vec<PathBuf> {
        std::env::var_os("PERSIA_COMPARE_MEILI_DATA")
            .map(|d| compare_core::sys::files_under(Path::new(&d)))
            .unwrap_or_default()
    }

    fn server_peak_kb(&self) -> Option<u64> {
        let id = docker(&["inspect", "-f", "{{.Id}}", CONTAINER]).ok()?;
        let peak = std::fs::read_to_string(format!(
            "/sys/fs/cgroup/system.slice/docker-{id}.scope/memory.peak"
        ))
        .ok()?;
        peak.trim().parse::<u64>().ok().map(|b| b / 1024)
    }
}

fn main() -> ExitCode {
    compare_core::adapter_main::main::<Meili>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_matches_the_compose_file() {
        let compose = include_str!("../../../docker-compose.meilisearch.yml");
        assert!(compose.contains(&format!("image: {IMAGE}")));
        assert!(compose.contains(&format!("container_name: {CONTAINER}")));
        assert!(compose.contains("mem_limit:"));
    }
}
