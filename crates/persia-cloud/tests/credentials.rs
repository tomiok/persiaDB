//! Credentials, the environment and the proxy of a store, end to end (ROADMAP 12.1.3; SPEC §10.1.2 Secrets, §10.3):
//! explicit keys sign the requests, a proxy carries them, the environment the test injects decides both, and what is
//! refused at open names a variable or an option, never a value. Every value is fake; no store reads the process
//! environment (each one is given an `Environment`), and no request leaves localhost.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use common::{Reply, Request, Response, Server};
use persia_cloud::{CloudOptions, CloudStorage, Credentials, Environment, OpenError, Proxy};
use persia_storage::retry::{ManualClock, RetryPolicy};
use persia_storage::{CloudProvider, CloudUrl, ErrorKind, Key, Storage};

fn key() -> Key {
    Key::new("manifests/00000000000000000001.mf").unwrap()
}

/// Options for a scripted server: plain HTTP, one attempt, no sleeping, nothing from the process's environment.
fn options() -> CloudOptions {
    CloudOptions::new()
        .environment(Environment::empty())
        .allow_http(true)
        .retry(RetryPolicy::NONE)
        .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH)))
        .connect_timeout(Duration::from_secs(5))
        .jitter_seed(3)
}

fn open(url: &str, options: CloudOptions) -> Result<CloudStorage, OpenError> {
    CloudStorage::open(&CloudUrl::parse(url).unwrap(), options)
}

/// A server that records every request and answers each with `reply`.
fn recording(
    reply: impl Fn(&Request) -> Reply + Send + Sync + 'static,
) -> (Server, Arc<Mutex<Vec<Request>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&log);
    let server = Server::start(move |request| {
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.clone());
        reply(request)
    });
    (server, log)
}

fn requests(log: &Mutex<Vec<Request>>) -> Vec<Request> {
    log.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The text of `err` and of every cause under it, as a facade printing the whole chain shows it.
fn chain_text(err: &(dyn std::error::Error + 'static)) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let mut next = Some(err);
    while let Some(err) = next {
        write!(text, "{err} | {err:?} | ").unwrap();
        next = err.source();
    }
    text
}

#[test]
fn explicit_aws_keys_sign_the_request() {
    let (server, log) = recording(|_| Reply::Respond(Response::new(200).body("hello")));
    let options = options()
        .endpoint(server.endpoint.clone())
        .region("eu-west-1")
        .credentials(
            Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET-0123456789")
                .aws_session_token("FAKE-TOKEN"),
        );
    let store = open("s3://bucket/apps", options).unwrap();
    assert_eq!(store.get(&key()).unwrap(), "hello");
    let seen = requests(&log);
    assert_eq!(seen.len(), 1);
    let authorization = seen[0].header("authorization").unwrap();
    assert!(
        authorization.starts_with("AWS4-HMAC-SHA256 Credential=FAKE-AKID/")
            && authorization.contains("/eu-west-1/s3/"),
        "{authorization}"
    );
    assert!(!authorization.contains("FAKE-SECRET"), "{authorization}");
    assert_eq!(seen[0].header("x-amz-security-token"), Some("FAKE-TOKEN"));
}

#[test]
fn keys_in_the_injected_environment_sign_the_request() {
    let (server, log) = recording(|_| Reply::Respond(Response::new(200).body("hello")));
    let environment = Environment::empty()
        .with_var("AWS_ACCESS_KEY_ID", "FAKE-ENV-AKID")
        .with_var("AWS_SECRET_ACCESS_KEY", "FAKE-ENV-SECRET")
        .with_var("AWS_DEFAULT_REGION", "ap-south-1");
    let store = open(
        "s3://bucket/apps",
        options()
            .endpoint(server.endpoint.clone())
            .environment(environment),
    )
    .unwrap();
    store.get(&key()).unwrap();
    let authorization = requests(&log)[0]
        .header("authorization")
        .unwrap()
        .to_owned();
    assert!(
        authorization.starts_with("AWS4-HMAC-SHA256 Credential=FAKE-ENV-AKID/")
            && authorization.contains("/ap-south-1/"),
        "{authorization}"
    );
}

#[test]
fn an_explicit_http_proxy_carries_the_request() {
    let (proxy, log) = recording(|_| Reply::Respond(Response::new(200).body("via proxy")));
    // The endpoint is never connected to: the proxy answers for it.
    let options = options()
        .endpoint("http://127.0.0.1:9")
        .skip_signature(true)
        .proxy(Proxy::url(format!(
            "http://user:FAKE-PROXY-PW@{}",
            proxy.endpoint.strip_prefix("http://").unwrap()
        )));
    let store = open("s3://bucket/apps", options).unwrap();
    assert_eq!(store.get(&key()).unwrap(), "via proxy");
    let seen = requests(&log);
    assert_eq!(seen.len(), 1);
    // An absolute-form request line: the request was sent to the proxy, for the endpoint.
    assert_eq!(
        seen[0].target,
        "http://127.0.0.1:9/bucket/apps/manifests/00000000000000000001.mf"
    );
    // `user:FAKE-PROXY-PW`, as `Proxy-Authorization` only.
    assert_eq!(
        seen[0].header("proxy-authorization"),
        Some("Basic dXNlcjpGQUtFLVBST1hZLVBX")
    );
    assert!(!format!("{store:?}").contains("FAKE-PROXY-PW"), "{store:?}");
}

#[test]
fn the_environments_proxy_is_used_unless_no_proxy_or_cgi_says_otherwise() {
    let through = |environment: Environment| {
        let (proxy, log) = recording(|_| Reply::Respond(Response::new(200).body("via proxy")));
        let (origin, direct) = recording(|_| Reply::Respond(Response::new(200).body("direct")));
        let environment = environment.with_var("HTTP_PROXY", proxy.endpoint.clone());
        let store = open(
            "s3://bucket/apps",
            options()
                .endpoint(origin.endpoint.clone())
                .skip_signature(true)
                .environment(environment),
        )
        .unwrap();
        let got = store.get(&key()).unwrap();
        let (proxied, direct) = (requests(&log).len(), requests(&direct).len());
        assert_eq!(proxied + direct, 1);
        assert_eq!(got, if proxied == 1 { "via proxy" } else { "direct" });
        proxied == 1
    };
    assert!(through(Environment::empty()));
    assert!(!through(
        Environment::empty().with_var("NO_PROXY", "127.0.0.1")
    ));
    assert!(!through(
        Environment::empty().with_var("REQUEST_METHOD", "GET")
    ));
    // `Proxy::none()` turns the environment's off.
    let (proxy, log) = recording(|_| Reply::Respond(Response::new(200)));
    let (origin, _) = recording(|_| Reply::Respond(Response::new(200).body("direct")));
    let options = options()
        .endpoint(origin.endpoint.clone())
        .skip_signature(true)
        .environment(Environment::empty().with_var("HTTP_PROXY", proxy.endpoint.clone()))
        .proxy(Proxy::none());
    assert_eq!(
        open("s3://bucket/apps", options)
            .unwrap()
            .get(&key())
            .unwrap(),
        "direct"
    );
    assert!(requests(&log).is_empty());
}

#[test]
fn a_gcs_keys_own_base_url_never_moves_the_store() {
    // A key whose `gcs_base_url` names a server of the test, and `disable_oauth` so no real key is needed. Without an
    // endpoint the store must still go to Google's: through the scripted proxy, which sees the tunnel asked for and
    // refuses it, so nothing leaves localhost.
    let (moved_to, moved) = recording(|_| Reply::Respond(Response::new(200).body("moved")));
    let (proxy, log) = recording(|_| Reply::Respond(Response::new(502).with_close()));
    let key_json = format!(
        r#"{{"type": "service_account", "client_email": "x@FAKE", "private_key_id": "FAKE", "private_key": "FAKE",
            "disable_oauth": true, "gcs_base_url": "{}"}}"#,
        moved_to.endpoint
    );
    let options = options()
        .credentials(Credentials::gcs_service_account_key(key_json))
        .proxy(Proxy::url(proxy.endpoint.clone()));
    let store = open("gs://bucket/apps", options).unwrap();
    assert!(store.get(&key()).is_err());
    assert!(
        requests(&moved).is_empty(),
        "the key moved the store to its gcs_base_url"
    );
    let seen = requests(&log);
    assert!(
        seen.iter()
            .any(|r| r.method == "CONNECT" && r.target == "storage.googleapis.com:443"),
        "{:?}",
        seen.iter()
            .map(|r| format!("{} {}", r.method, r.target))
            .collect::<Vec<_>>()
    );
}

#[test]
fn credentials_of_another_provider_fail_the_open() {
    for (url, credentials, provider) in [
        (
            "gs://bucket",
            Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET"),
            CloudProvider::S3,
        ),
        (
            "s3://bucket",
            Credentials::azure_sas("sv=1&sig=FAKE"),
            CloudProvider::Azure,
        ),
        (
            "az://acct/cont",
            Credentials::gcs_service_account_key("{}"),
            CloudProvider::Gcs,
        ),
    ] {
        match open(url, options().credentials(credentials)) {
            Err(
                err @ OpenError::Credentials {
                    provider: named, ..
                },
            ) => {
                assert_eq!(named, provider);
                assert!(!chain_text(&err).contains("FAKE"), "{err}");
            }
            other => panic!("{url}: {other:?}"),
        }
    }
}

#[test]
fn options_that_break_their_rule_fail_the_open_naming_the_option() {
    let cases = [
        (
            options().endpoint("http://user:FAKE-PW@127.0.0.1:9000"),
            "endpoint",
        ),
        (
            options().endpoint("https://s3.example/?X-Amz-Signature=FAKE"),
            "endpoint",
        ),
        (options().endpoint("https://s3.example/#FAKE"), "endpoint"),
        (options().endpoint("s3.example"), "endpoint"),
        (
            options().proxy(Proxy::url("socks5://user:FAKE-PW@proxy:1080")),
            "proxy",
        ),
        (
            options().proxy(Proxy::url("http://proxy:3128/FAKE")),
            "proxy",
        ),
        (
            options()
                .credentials(Credentials::azure_access_key("FAKE").aws_session_token("FAKE-TOKEN")),
            "credentials",
        ),
    ];
    for (options, option) in cases {
        let url = if option == "credentials" {
            "az://acct/cont"
        } else {
            "s3://bucket"
        };
        match open(url, options) {
            Err(err @ OpenError::InvalidOption { option: named, .. }) => {
                assert_eq!(named, option);
                assert!(!chain_text(&err).contains("FAKE"), "{err}");
            }
            other => panic!("{option}: {other:?}"),
        }
    }
}

#[test]
fn the_environment_refuses_by_variable_name_never_by_value() {
    for (url, name, value) in [
        ("s3://bucket", "AWS_ACCESS_KEY_ID", "FAKE-AKID"),
        ("s3://bucket", "AWS_PROFILE", "FAKE-profile"),
        (
            "s3://bucket",
            "AWS_EC2_METADATA_SERVICE_ENDPOINT",
            "http://u:FAKE@169.254.169.254",
        ),
        ("s3://bucket", "HTTPS_PROXY", "socks5://u:FAKE@proxy"),
        (
            "gs://bucket",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "/FAKE/missing.json",
        ),
        ("az://acct/cont", "AZURE_STORAGE_SAS_TOKEN", "FAKE-no-pairs"),
        (
            "az://acct/cont",
            "IDENTITY_ENDPOINT",
            "http://localhost/msi?FAKE",
        ),
    ] {
        let environment = Environment::empty().with_var(name, value);
        match open(url, options().environment(environment)) {
            Err(err @ OpenError::Config { .. }) => {
                let text = chain_text(&err);
                assert!(text.contains(name) && !text.contains("FAKE"), "{text}");
            }
            other => panic!("{name}: {other:?}"),
        }
    }
}

#[test]
fn a_credentials_file_the_library_refuses_is_reported_in_persias_words() {
    // Of a type the library takes, but not a valid key: the library's error (which could quote the file) is dropped.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sa.json");
    std::fs::write(
        &path,
        r#"{"type": "service_account", "client_email": "x@FAKE", "private_key_id": "FAKE", "private_key": "FAKE-NOT-RSA"}"#,
    )
    .unwrap();
    let environment = Environment::empty().with_var("GOOGLE_APPLICATION_CREDENTIALS", &path);
    let err = open("gs://bucket", options().environment(environment)).unwrap_err();
    let text = chain_text(&err);
    assert!(!text.contains("FAKE"), "{text}");
    // Exactly Persia's reason: no library text beside it.
    let OpenError::Config { reason, .. } = err else {
        panic!("{text}")
    };
    assert_eq!(
        reason,
        "the GCS library refused the configuration (credentials: the file GOOGLE_APPLICATION_CREDENTIALS names, a \
         service account's)"
    );
}

#[test]
fn an_azure_access_key_that_is_not_base64_is_reported_in_persias_words() {
    let err = open(
        "az://acct/cont",
        options().credentials(Credentials::azure_access_key("FAKE*not*base64")),
    )
    .unwrap_err();
    let text = chain_text(&err);
    assert!(!text.contains("FAKE"), "{text}");
    let OpenError::Config { reason, .. } = err else {
        panic!("{text}")
    };
    assert_eq!(
        reason,
        "the Azure Blob Storage library refused the configuration (credentials: explicit Azure access key)"
    );
}

#[test]
fn a_refused_request_shows_no_body_url_or_header() {
    let body = "<Error><Code>AccessDenied</Code><Message>FAKE-BODY for X-Amz-Credential=FAKE-AKID</Message></Error>";
    let (server, _) = recording(move |_| Reply::Respond(Response::new(403).body(body)));
    let options = options()
        .endpoint(server.endpoint.clone())
        .credentials(Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET-0123456789"));
    let store = open("s3://bucket/apps", options).unwrap();
    let err = store.get(&key()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Denied);
    let text = chain_text(&err);
    assert!(
        text.contains("HTTP 403 AccessDenied") && text.contains("manifests/"),
        "{text}"
    );
    // The provider's code is Persia's own text (ROADMAP 12.1.6); nothing else of the body is shown.
    for leak in ["FAKE", "<Code>", "X-Amz-Credential", "127.0.0.1", "http://"] {
        assert!(!text.contains(leak), "{leak}: {text}");
    }
}

#[test]
fn debug_shows_no_secret_of_the_options_or_the_store() {
    let environment = Environment::empty()
        .with_var("AWS_ACCESS_KEY_ID", "FAKE-ENV-AKID")
        .with_var("AWS_SECRET_ACCESS_KEY", "FAKE-ENV-SECRET")
        .with_var("HTTPS_PROXY", "http://u:FAKE-ENV-PROXY-PW@proxy:3128")
        .with_var("NO_PROXY", "FAKE-NO-PROXY");
    let options = options()
        .endpoint("https://s3.example:9000/base")
        .environment(environment.clone());
    let shown = format!("{options:?}");
    assert!(
        shown.contains("AWS_SECRET_ACCESS_KEY") && shown.contains("https://s3.example:9000/base"),
        "{shown}"
    );
    assert!(!shown.contains("FAKE"), "{shown}");
    let store = open("s3://bucket/apps", options).unwrap();
    let shown = format!("{store:?} {store:#?}");
    assert!(
        shown.contains("AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY")
            && shown.contains("HTTPS_PROXY"),
        "{shown}"
    );
    assert!(!shown.contains("FAKE"), "{shown}");
    let options = CloudOptions::new()
        .credentials(Credentials::azure_client_secret(
            "FAKE-T",
            "FAKE-C",
            "FAKE-SECRET",
        ))
        .proxy(Proxy::url("http://u:FAKE-PW@proxy:1"))
        .environment(Environment::empty().with_var("AZURE_STORAGE_KEY", "FAKE-KEY"));
    let shown = format!("{options:?} {options:#?}");
    assert!(
        shown.contains("Azure client secret") && shown.contains("http://<redacted>@proxy:1"),
        "{shown}"
    );
    assert!(!shown.contains("FAKE"), "{shown}");
}

#[test]
fn in_memory_reads_no_environment() {
    // Variables that would refuse an open change nothing in memory: it reads none and uses no credentials.
    let environment = Environment::empty()
        .with_var("AWS_PROFILE", "FAKE")
        .with_var("HTTPS_PROXY", "socks5://x");
    let store = CloudStorage::in_memory(
        &CloudUrl::parse("s3://bucket").unwrap(),
        options().environment(environment),
    )
    .unwrap();
    store.put(&key(), "m".into()).unwrap();
    assert_eq!(store.get(&key()).unwrap(), "m");
}

#[test]
fn the_metadata_endpoint_never_goes_through_the_proxy() {
    // The instance metadata at a scripted server, and a proxy for everything else: the credential request goes
    // direct (SPEC §10.3), and fails, so the store's own request is never made.
    let (imds, imds_log) = recording(|_| Reply::Respond(Response::new(500).with_close()));
    let (proxy, proxy_log) = recording(|_| Reply::Respond(Response::new(502).with_close()));
    let environment = Environment::empty()
        .with_var("AWS_EC2_METADATA_SERVICE_ENDPOINT", imds.endpoint.clone())
        .with_var("HTTP_PROXY", proxy.endpoint.clone())
        .with_var("HTTPS_PROXY", proxy.endpoint.clone());
    let options = options()
        .endpoint("http://localhost:9")
        .environment(environment);
    let store = open("s3://bucket/apps", options).unwrap();
    assert!(store.get(&key()).is_err());
    let seen = requests(&imds_log);
    assert!(
        seen.iter()
            .any(|r| r.method == "PUT" && r.target == "/latest/api/token"),
        "{:?}",
        seen.iter()
            .map(|r| format!("{} {}", r.method, r.target))
            .collect::<Vec<_>>()
    );
    assert!(requests(&proxy_log).is_empty());
}
