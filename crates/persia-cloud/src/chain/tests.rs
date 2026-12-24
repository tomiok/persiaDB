//! The chains of SPEC §10.3, step by step and refusal by refusal: environments built here, never the process's, and
//! fake values only.

use super::*;

fn env(vars: &[(&str, &str)]) -> Environment {
    vars.iter().fold(Environment::empty(), |e, (name, value)| {
        e.with_var(name, value)
    })
}

fn s3(environment: &Environment) -> Result<S3Plan, Refusal> {
    S3Plan::resolve(environment, None, None)
}

/// The refusal of `environment`, checked to name `name` and to quote no value (every test value starts `FAKE`).
fn refused(result: Result<impl Sized, Refusal>, name: &str) -> String {
    let Err(refusal) = result else {
        panic!("not refused; expected a refusal naming {name}")
    };
    let reason = refusal.into_reason();
    assert!(reason.contains(name), "{reason}");
    assert!(!reason.contains("FAKE"), "{reason}");
    reason
}

// ---------------------------------------------------------------------------------------------------------------- S3

#[test]
fn the_s3_region_is_the_option_then_aws_region_then_aws_default_region_then_us_east_1() {
    let both = env(&[
        ("AWS_REGION", "eu-west-1"),
        ("AWS_DEFAULT_REGION", "eu-west-2"),
    ]);
    assert_eq!(
        S3Plan::resolve(&both, None, Some("ap-south-1"))
            .unwrap()
            .region,
        "ap-south-1"
    );
    assert_eq!(s3(&both).unwrap().region, "eu-west-1");
    assert_eq!(
        s3(&env(&[("AWS_DEFAULT_REGION", "eu-west-2")]))
            .unwrap()
            .region,
        "eu-west-2"
    );
    assert_eq!(
        s3(&env(&[
            ("AWS_REGION", ""),
            ("AWS_DEFAULT_REGION", "eu-west-2")
        ]))
        .unwrap()
        .region,
        "eu-west-2"
    );
    assert_eq!(s3(&env(&[])).unwrap().region, "us-east-1");
}

#[test]
fn explicit_aws_keys_replace_the_chain() {
    // Every variable that would refuse or pick another step is set: none is read.
    let environment = env(&[
        ("AWS_ACCESS_KEY_ID", "FAKE-ENV-AKID"),
        ("AWS_PROFILE", "FAKE-PROFILE"),
        ("AWS_EC2_METADATA_DISABLED", "true"),
        (
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
            "http://10.0.0.1/creds",
        ),
    ]);
    let credentials =
        Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET").aws_session_token("FAKE-TOKEN");
    let plan = S3Plan::resolve(&environment, Some(&credentials), None).unwrap();
    let S3Step::Keys {
        id, secret, token, ..
    } = &plan.step
    else {
        panic!("{}", plan.describe())
    };
    assert_eq!((id.expose(), secret.expose()), ("FAKE-AKID", "FAKE-SECRET"));
    assert_eq!(token.as_ref().map(Secret::expose), Some("FAKE-TOKEN"));
    assert_eq!(plan.hosts(), Vec::<String>::new());
    // Another provider's credentials are a backstop refusal (the open refuses them first, by provider).
    assert!(S3Plan::resolve(&environment, Some(&Credentials::azure_sas("sv=1")), None).is_err());
}

#[test]
fn keys_in_the_environment_come_first() {
    let environment = env(&[
        ("AWS_ACCESS_KEY_ID", "FAKE-AKID"),
        ("AWS_SECRET_ACCESS_KEY", "FAKE-SECRET"),
        ("AWS_SESSION_TOKEN", "FAKE-TOKEN"),
        ("AWS_WEB_IDENTITY_TOKEN_FILE", "/FAKE/token"),
        ("AWS_ROLE_ARN", "arn:aws:iam::0:role/FAKE"),
        // Refusals of later steps never fire once an earlier step applies.
        ("AWS_EC2_METADATA_DISABLED", "true"),
        ("AWS_PROFILE", "FAKE"),
    ]);
    let plan = s3(&environment).unwrap();
    let S3Step::Keys {
        id, token, from, ..
    } = &plan.step
    else {
        panic!("{}", plan.describe())
    };
    assert_eq!(id.expose(), "FAKE-AKID");
    assert_eq!(token.as_ref().map(Secret::expose), Some("FAKE-TOKEN"));
    assert_eq!(*from, "AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY");
}

#[test]
fn one_key_without_the_other_names_the_missing_one() {
    let reason = refused(
        s3(&env(&[("AWS_ACCESS_KEY_ID", "FAKE-AKID")])),
        "AWS_SECRET_ACCESS_KEY",
    );
    assert!(reason.contains("without AWS_SECRET_ACCESS_KEY"), "{reason}");
    let reason = refused(
        s3(&env(&[("AWS_SECRET_ACCESS_KEY", "FAKE-SECRET")])),
        "AWS_ACCESS_KEY_ID",
    );
    assert!(reason.contains("without AWS_ACCESS_KEY_ID"), "{reason}");
    // An empty one is unset: the pair is simply absent.
    assert!(
        s3(&env(&[
            ("AWS_ACCESS_KEY_ID", ""),
            ("AWS_SECRET_ACCESS_KEY", "")
        ]))
        .is_ok()
    );
}

#[test]
fn web_identity_at_the_regions_sts_or_an_https_one() {
    let base = env(&[
        ("AWS_REGION", "eu-west-1"),
        ("AWS_WEB_IDENTITY_TOKEN_FILE", "/var/run/FAKE/token"),
        ("AWS_ROLE_ARN", "arn:aws:iam::0:role/FAKE"),
        ("AWS_ROLE_SESSION_NAME", "FAKE-session"),
    ]);
    let plan = s3(&base).unwrap();
    let S3Step::WebIdentity {
        token_file,
        session_name,
        sts,
        ..
    } = &plan.step
    else {
        panic!("{}", plan.describe())
    };
    assert_eq!(token_file, "/var/run/FAKE/token");
    assert_eq!(session_name.as_deref(), Some("FAKE-session"));
    assert!(sts.is_none());
    // STS goes through the proxy (SPEC §10.3): no host of its own is excluded.
    assert_eq!(plan.hosts(), Vec::<String>::new());
    let plan = s3(&base
        .clone()
        .with_var("AWS_ENDPOINT_URL_STS", "https://sts.internal:8443"))
    .unwrap();
    assert_eq!(plan.hosts(), Vec::<String>::new());
    refused(
        s3(&base
            .clone()
            .with_var("AWS_ENDPOINT_URL_STS", "http://sts.internal")),
        "AWS_ENDPOINT_URL_STS",
    );
    refused(
        s3(&base
            .clone()
            .with_var("AWS_ENDPOINT_URL_STS", "https://u:FAKE-PW@sts.internal")),
        "AWS_ENDPOINT_URL_STS",
    );
    refused(
        s3(&base.with_var("AWS_ENDPOINT_URL_STS", "https://sts.internal/?FAKE=1")),
        "AWS_ENDPOINT_URL_STS",
    );
    // Half of the pair is no step: the chain goes on.
    let half = env(&[("AWS_WEB_IDENTITY_TOKEN_FILE", "/FAKE/token")]);
    assert!(matches!(s3(&half).unwrap().step, S3Step::Instance { .. }));
}

#[test]
fn an_ecs_task_role_then_a_container_endpoint() {
    let plan = s3(&env(&[
        (
            "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
            "/v2/credentials/FAKE",
        ),
        (
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
            "http://10.0.0.1/never",
        ),
    ]))
    .unwrap();
    let S3Step::Task { relative_uri } = &plan.step else {
        panic!("{}", plan.describe())
    };
    assert_eq!(relative_uri, "/v2/credentials/FAKE");
    assert_eq!(plan.hosts(), ["169.254.170.2"]);
    // Appended to the task endpoint's address, so nothing in it may move the host.
    for uri in [
        "@evil.example/x",
        "/x@evil.example",
        "v2/credentials",
        "/\\x",
    ] {
        refused(
            s3(&env(&[("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI", uri)])),
            "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
        );
    }
}

#[test]
fn a_container_endpoint_needs_its_token_file() {
    let uri = (
        "AWS_CONTAINER_CREDENTIALS_FULL_URI",
        "http://169.254.170.23/v1/credentials",
    );
    let reason = refused(s3(&env(&[uri])), "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE");
    assert!(!reason.contains("by value"), "{reason}");
    let reason = refused(
        s3(&env(&[
            uri,
            ("AWS_CONTAINER_AUTHORIZATION_TOKEN", "FAKE-TOKEN"),
        ])),
        "AWS_CONTAINER_AUTHORIZATION_TOKEN",
    );
    assert!(reason.contains("by value"), "{reason}");
    // Both set: the file wins, as in the AWS SDKs.
    let plan = s3(&env(&[
        uri,
        ("AWS_CONTAINER_AUTHORIZATION_TOKEN", "FAKE-TOKEN"),
        (
            "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
            "/var/run/FAKE/token",
        ),
    ]))
    .unwrap();
    let S3Step::Container {
        full_uri,
        token_file,
        ..
    } = &plan.step
    else {
        panic!("{}", plan.describe())
    };
    assert_eq!(
        (full_uri.as_str(), token_file.as_str()),
        (uri.1, "/var/run/FAKE/token")
    );
    assert_eq!(plan.hosts(), ["169.254.170.23"]);
}

#[test]
fn a_plain_http_container_endpoint_only_reaches_a_local_or_link_local_host() {
    let with = |uri: &str| {
        s3(&env(&[
            ("AWS_CONTAINER_CREDENTIALS_FULL_URI", uri),
            ("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE", "/FAKE/token"),
        ]))
    };
    for uri in [
        "http://127.0.0.1:8080/creds",
        "http://127.5.6.7/creds",
        "http://[::1]/creds",
        "http://169.254.170.2/creds",
        "http://169.254.170.23/v1/credentials",
        "http://[fd00:ec2::23]/v1/credentials",
        "http://localhost:1234/creds",
        "http://LOCALHOST/creds",
        "https://creds.example.com/x",
        "https://10.0.0.1/x",
    ] {
        assert!(
            matches!(with(uri).unwrap().step, S3Step::Container { .. }),
            "{uri}"
        );
    }
    for uri in [
        "http://10.0.0.1/creds",
        "http://169.254.170.3/creds",
        "http://creds.example.com/creds",
        "http://localhost.example.com/creds",
        "http://[fd00:ec2::24]/creds",
    ] {
        refused(with(uri), "AWS_CONTAINER_CREDENTIALS_FULL_URI");
    }
    for uri in [
        "http://u:FAKE@127.0.0.1/c",
        "http://127.0.0.1/c?FAKE",
        "file:///FAKE",
    ] {
        refused(with(uri), "AWS_CONTAINER_CREDENTIALS_FULL_URI");
    }
}

#[test]
fn the_instance_metadata_is_last_unless_turned_off_or_a_shared_file_is_meant() {
    let plan = s3(&env(&[])).unwrap();
    assert!(matches!(plan.step, S3Step::Instance { endpoint: None }));
    assert_eq!(plan.hosts(), ["169.254.169.254"]);
    for value in ["true", "TRUE", "True"] {
        refused(
            s3(&env(&[("AWS_EC2_METADATA_DISABLED", value)])),
            "AWS_EC2_METADATA_DISABLED",
        );
    }
    assert!(s3(&env(&[("AWS_EC2_METADATA_DISABLED", "false")])).is_ok());
    for name in [
        "AWS_PROFILE",
        "AWS_CONFIG_FILE",
        "AWS_SHARED_CREDENTIALS_FILE",
    ] {
        let reason = refused(s3(&env(&[(name, "FAKE-value")])), name);
        assert!(reason.contains("12.1.8"), "{reason}");
    }
    let plan = s3(&env(&[(
        "AWS_EC2_METADATA_SERVICE_ENDPOINT",
        "http://[fd00:ec2::254]",
    )]))
    .unwrap();
    assert_eq!(plan.hosts(), ["fd00:ec2::254"]);
    refused(
        s3(&env(&[(
            "AWS_EC2_METADATA_SERVICE_ENDPOINT",
            "http://u:FAKE@169.254.169.254",
        )])),
        "AWS_EC2_METADATA_SERVICE_ENDPOINT",
    );
}

#[test]
fn variables_the_s3_chain_does_not_list_change_nothing() {
    let plan = s3(&env(&[
        ("AWS_ALLOW_HTTP", "true"),
        ("AWS_ENDPOINT_URL", "http://FAKE-endpoint"),
        ("AWS_ENDPOINT_URL_S3", "http://FAKE-endpoint"),
        ("aws_access_key_id", "FAKE-lowercase"),
        ("AWS_SKIP_SIGNATURE", "true"),
    ]));
    if cfg!(windows) {
        // Names have no case there: the lowercase key is the key, without its secret.
        refused(plan, "AWS_SECRET_ACCESS_KEY");
    } else {
        assert!(matches!(
            plan.unwrap().step,
            S3Step::Instance { endpoint: None }
        ));
    }
}

#[cfg(unix)]
#[test]
fn a_value_that_is_not_utf8_is_refused_by_name_where_the_chain_reads_it() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let bad = OsString::from_vec(b"FAKE\xff".to_vec());
    let environment = Environment::empty().with_var("AWS_ACCESS_KEY_ID", bad.clone());
    refused(s3(&environment), "AWS_ACCESS_KEY_ID");
    // Not read when an explicit credential replaces the chain.
    let credentials = Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET");
    assert!(S3Plan::resolve(&environment, Some(&credentials), None).is_ok());
    // The region is read whatever the step.
    let environment = Environment::empty().with_var("AWS_REGION", bad);
    refused(
        S3Plan::resolve(&environment, Some(&credentials), None),
        "AWS_REGION",
    );
}

// --------------------------------------------------------------------------------------------------------------- GCS

const SERVICE_ACCOUNT: &str = r#"{"type": "service_account", "client_email": "x@FAKE.iam", "private_key_id": "FAKE", "private_key": "FAKE"}"#;
const AUTHORIZED_USER: &str = r#"{"type": "authorized_user", "client_id": "FAKE", "client_secret": "FAKE", "refresh_token": "FAKE"}"#;

fn gcs(environment: &Environment, credentials: Option<&Credentials>) -> Result<GcsPlan, Refusal> {
    GcsPlan::resolve(environment, credentials, &[])
}

/// A file of `content` in a new temporary directory, and its path as text.
fn write(dir: &tempfile::TempDir, name: &str, content: &str) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, content).unwrap();
    path.to_str().unwrap().to_owned()
}

/// The variable that roots gcloud's file, and the file's place under it.
fn home() -> (&'static str, &'static [&'static str]) {
    if cfg!(windows) {
        ("APPDATA", &["gcloud"])
    } else {
        ("HOME", &[".config", "gcloud"])
    }
}

#[test]
fn an_explicit_gcs_key_is_checked_for_its_type_only() {
    let plan = gcs(
        &env(&[]),
        Some(&Credentials::gcs_service_account_key(SERVICE_ACCOUNT)),
    )
    .unwrap();
    assert!(matches!(plan.step, GcsStep::Key(_)));
    assert_eq!(plan.describe(), "explicit GCS service-account key");
    // No type: the library checks the fields.
    assert!(
        gcs(
            &env(&[]),
            Some(&Credentials::gcs_service_account_key(
                r#"{"private_key": "FAKE"}"#
            ))
        )
        .is_ok()
    );
    let reason = refused(
        gcs(
            &env(&[]),
            Some(&Credentials::gcs_service_account_key(AUTHORIZED_USER)),
        ),
        "Credentials::gcs_service_account_key",
    );
    assert!(
        reason.contains("of type authorized_user") && reason.contains("only service_account"),
        "{reason}"
    );
    refused(
        gcs(
            &env(&[]),
            Some(&Credentials::gcs_service_account_key("FAKE not json")),
        ),
        "Credentials::gcs_service_account_key",
    );
}

#[test]
fn google_application_credentials_names_a_file_that_must_exist() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("FAKE-missing.json");
    let reason = refused(
        gcs(
            &env(&[("GOOGLE_APPLICATION_CREDENTIALS", missing.to_str().unwrap())]),
            None,
        ),
        "GOOGLE_APPLICATION_CREDENTIALS",
    );
    assert!(reason.contains("does not exist"), "{reason}");
    let path = write(&dir, "sa.json", SERVICE_ACCOUNT);
    let plan = gcs(&env(&[("GOOGLE_APPLICATION_CREDENTIALS", &path)]), None).unwrap();
    let GcsStep::File {
        path: chosen,
        authorized_user,
        ..
    } = &plan.step
    else {
        panic!("{}", plan.describe())
    };
    assert_eq!((chosen.as_str(), *authorized_user), (path.as_str(), false));
    let path = write(&dir, "user.json", AUTHORIZED_USER);
    let plan = gcs(&env(&[("GOOGLE_APPLICATION_CREDENTIALS", &path)]), None).unwrap();
    assert!(matches!(
        plan.step,
        GcsStep::File {
            authorized_user: true,
            ..
        }
    ));
}

#[test]
fn a_credentials_file_is_a_regular_file_of_at_most_one_mib() {
    let dir = tempfile::tempdir().unwrap();
    let directory = dir.path().to_str().unwrap();
    let reason = refused(
        gcs(&env(&[("GOOGLE_APPLICATION_CREDENTIALS", directory)]), None),
        "GOOGLE_APPLICATION_CREDENTIALS",
    );
    assert!(reason.contains("not a regular file"), "{reason}");
    // A service account's key padded past the bound is refused before it is typed.
    let big = format!("{SERVICE_ACCOUNT}{}", " ".repeat(1 << 20));
    let path = write(&dir, "big.json", &big);
    let reason = refused(
        gcs(&env(&[("GOOGLE_APPLICATION_CREDENTIALS", &path)]), None),
        "GOOGLE_APPLICATION_CREDENTIALS",
    );
    assert!(reason.contains("larger than 1024 KiB"), "{reason}");
    // At the bound it is read.
    let padding = (1usize << 20) - SERVICE_ACCOUNT.len();
    let path = write(
        &dir,
        "edge.json",
        &format!("{SERVICE_ACCOUNT}{}", " ".repeat(padding)),
    );
    assert!(gcs(&env(&[("GOOGLE_APPLICATION_CREDENTIALS", &path)]), None).is_ok());
}

#[cfg(unix)]
#[test]
fn a_credentials_file_that_is_a_fifo_is_refused_without_waiting_for_a_writer() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("FAKE-fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    // On a thread, so a regression that opens the FIFO fails here instead of hanging the test binary.
    let path = fifo.to_str().unwrap().to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let plan = gcs(&env(&[("GOOGLE_APPLICATION_CREDENTIALS", &path)]), None);
        tx.send(plan.map(|plan| plan.describe()))
            .unwrap_or_default();
    });
    let plan = rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the open waited for a writer on the FIFO");
    let reason = refused(plan, "GOOGLE_APPLICATION_CREDENTIALS");
    assert!(reason.contains("not a regular file"), "{reason}");
}

#[test]
fn a_credentials_file_of_a_type_the_library_cannot_use_names_its_source_and_type() {
    let dir = tempfile::tempdir().unwrap();
    for (kind, file) in [
        (
            "external_account",
            r#"{"type": "external_account", "audience": "FAKE", "credential_source": {}}"#,
        ),
        (
            "impersonated_service_account",
            r#"{"type": "impersonated_service_account", "source_credentials": {}}"#,
        ),
    ] {
        let path = write(&dir, "adc.json", file);
        let reason = refused(
            gcs(&env(&[("GOOGLE_APPLICATION_CREDENTIALS", &path)]), None),
            "GOOGLE_APPLICATION_CREDENTIALS",
        );
        assert!(reason.contains(&format!("of type {kind}")), "{reason}");
        assert!(
            reason.contains("12.1.9") && !reason.contains(&path),
            "{reason}"
        );
    }
    for (file, expected) in [
        ("FAKE not json", "not a valid credentials file"),
        (r#"{"private_key": "FAKE"}"#, "has no \"type\""),
        (r#"{"type": "has spaces FAKE"}"#, "not a name"),
        (r#"{"type": "esc\"aped"}"#, "not a name"),
    ] {
        let path = write(&dir, "adc.json", file);
        let reason = refused(
            gcs(&env(&[("GOOGLE_APPLICATION_CREDENTIALS", &path)]), None),
            "GOOGLE_APPLICATION_CREDENTIALS",
        );
        assert!(reason.contains(expected), "{file}: {reason}");
    }
    // A type that is a configured secret is scrubbed.
    let path = write(&dir, "adc.json", r#"{"type": "FAKE_SECRET_TYPE"}"#);
    let environment = env(&[("GOOGLE_APPLICATION_CREDENTIALS", &path)]);
    let refusal = GcsPlan::resolve(&environment, None, &["FAKE_SECRET_TYPE"])
        .err()
        .unwrap();
    assert!(
        refusal.reason().contains("of type <redacted>"),
        "{}",
        refusal.reason()
    );
}

#[test]
fn gclouds_file_under_home_is_used_when_it_exists() {
    let dir = tempfile::tempdir().unwrap();
    let (var, parts) = home();
    let root = dir.path().to_str().unwrap();
    // No file there: the metadata server.
    let plan = gcs(&env(&[(var, root)]), None).unwrap();
    assert!(matches!(plan.step, GcsStep::Metadata));
    assert_eq!(
        plan.describe(),
        "GCE metadata server, or gcloud's file under the process's home"
    );
    let folder = parts
        .iter()
        .fold(dir.path().to_owned(), |path, part| path.join(part));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("application_default_credentials.json"),
        AUTHORIZED_USER,
    )
    .unwrap();
    let plan = gcs(&env(&[(var, root)]), None).unwrap();
    assert!(
        matches!(
            plan.step,
            GcsStep::File {
                authorized_user: true,
                ..
            }
        ),
        "{}",
        plan.describe()
    );
    assert!(plan.describe().contains(var));
    // One the library cannot use fails the open, naming the variable.
    std::fs::write(
        folder.join("application_default_credentials.json"),
        r#"{"type": "external_account"}"#,
    )
    .unwrap();
    refused(gcs(&env(&[(var, root)]), None), var);
    // GOOGLE_APPLICATION_CREDENTIALS comes first, and explicit credentials before both.
    let named = write(&dir, "sa.json", SERVICE_ACCOUNT);
    let both = env(&[(var, root), ("GOOGLE_APPLICATION_CREDENTIALS", &named)]);
    assert!(matches!(
        gcs(&both, None).unwrap().step,
        GcsStep::File {
            authorized_user: false,
            ..
        }
    ));
    let missing = env(&[
        (var, root),
        ("GOOGLE_APPLICATION_CREDENTIALS", "/FAKE/missing.json"),
    ]);
    let explicit = Credentials::gcs_service_account_key(SERVICE_ACCOUNT);
    assert!(matches!(
        gcs(&missing, Some(&explicit)).unwrap().step,
        GcsStep::Key(_)
    ));
    // No root at all: the metadata server.
    assert!(matches!(
        gcs(&env(&[]), None).unwrap().step,
        GcsStep::Metadata
    ));
}

#[test]
fn an_explicit_credentials_file_is_read_and_checked_like_the_chains() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "user.json", AUTHORIZED_USER);
    let plan = gcs(&env(&[]), Some(&Credentials::gcs_credentials_file(&path))).unwrap();
    assert!(matches!(
        plan.step,
        GcsStep::File {
            authorized_user: true,
            ..
        }
    ));
    let path = write(&dir, "x.json", r#"{"type": "external_account"}"#);
    refused(
        gcs(&env(&[]), Some(&Credentials::gcs_credentials_file(&path))),
        "Credentials::gcs_credentials_file",
    );
    let missing = dir.path().join("FAKE-missing.json");
    refused(
        gcs(&env(&[]), Some(&Credentials::gcs_credentials_file(missing))),
        "Credentials::gcs_credentials_file",
    );
}

#[cfg(unix)]
#[test]
fn a_home_that_is_not_utf8_is_refused_by_name() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let environment =
        Environment::empty().with_var("HOME", OsString::from_vec(b"/FAKE\xff".to_vec()));
    refused(gcs(&environment, None), "HOME");
}

// ------------------------------------------------------------------------------------------------------------- Azure

fn azure(environment: &Environment) -> Result<AzurePlan, Refusal> {
    AzurePlan::resolve(environment, None)
}

fn describe(plan: Result<AzurePlan, Refusal>) -> &'static str {
    plan.map_or("refused", |plan| plan.describe())
}

#[test]
fn the_azure_chain_in_its_order() {
    let all = env(&[
        ("AZURE_STORAGE_KEY", "FAKE-KEY"),
        ("AZURE_CLIENT_ID", "FAKE-CLIENT"),
        ("AZURE_TENANT_ID", "FAKE-TENANT"),
        ("AZURE_FEDERATED_TOKEN_FILE", "/FAKE/token"),
        ("AZURE_CLIENT_SECRET", "FAKE-SECRET"),
        ("AZURE_STORAGE_SAS_TOKEN", "sv=1&sig=FAKE"),
    ]);
    assert_eq!(describe(azure(&all)), "AZURE_STORAGE_KEY");
    let all = all.without_var("AZURE_STORAGE_KEY");
    assert!(describe(azure(&all)).starts_with("workload identity"));
    let all = all.without_var("AZURE_FEDERATED_TOKEN_FILE");
    assert_eq!(
        describe(azure(&all)),
        "AZURE_CLIENT_ID, AZURE_TENANT_ID and AZURE_CLIENT_SECRET"
    );
    let all = all.without_var("AZURE_CLIENT_SECRET");
    assert_eq!(describe(azure(&all)), "AZURE_STORAGE_SAS_TOKEN");
    let all = all.without_var("AZURE_STORAGE_SAS_TOKEN");
    let plan = azure(&all).unwrap();
    let AzureStep::Managed {
        client_id,
        endpoint,
        ..
    } = &plan.step
    else {
        panic!("{}", plan.describe())
    };
    // A user-assigned identity when AZURE_CLIENT_ID is set.
    assert_eq!(
        (client_id.as_deref(), endpoint.is_none()),
        (Some("FAKE-CLIENT"), true)
    );
    assert_eq!(plan.hosts(), ["169.254.169.254"]);
}

#[test]
fn azure_identity_steps_need_both_ids() {
    let without_tenant = env(&[
        ("AZURE_CLIENT_ID", "FAKE-CLIENT"),
        ("AZURE_CLIENT_SECRET", "FAKE-SECRET"),
    ]);
    assert_eq!(describe(azure(&without_tenant)), "managed identity");
}

#[test]
fn the_authority_and_identity_endpoints_are_checked_where_used() {
    let secret = env(&[
        ("AZURE_CLIENT_ID", "FAKE-CLIENT"),
        ("AZURE_TENANT_ID", "FAKE-TENANT"),
        ("AZURE_CLIENT_SECRET", "FAKE-SECRET"),
    ]);
    assert_eq!(
        azure(&secret).unwrap().hosts(),
        Vec::<String>::new(),
        "the authority goes through the proxy (SPEC §10.3)"
    );
    let plan = azure(
        &secret
            .clone()
            .with_var("AZURE_AUTHORITY_HOST", "https://login.microsoftonline.us"),
    )
    .unwrap();
    assert_eq!(plan.hosts(), Vec::<String>::new());
    // A client secret or a federated token never crosses plain HTTP, whatever `allow_http` says.
    refused(
        azure(
            &secret
                .clone()
                .with_var("AZURE_AUTHORITY_HOST", "http://login.example"),
        ),
        "AZURE_AUTHORITY_HOST",
    );
    refused(
        azure(
            &secret
                .clone()
                .with_var("AZURE_FEDERATED_TOKEN_FILE", "/FAKE/token")
                .with_var("AZURE_AUTHORITY_HOST", "http://login.example"),
        ),
        "AZURE_AUTHORITY_HOST",
    );
    refused(
        azure(&secret.with_var("AZURE_AUTHORITY_HOST", "https://login.example/?FAKE=1")),
        "AZURE_AUTHORITY_HOST",
    );
    // Not read where no step uses it.
    let key = env(&[
        ("AZURE_STORAGE_KEY", "FAKE-KEY"),
        ("AZURE_AUTHORITY_HOST", "https://u:FAKE@x"),
    ]);
    assert_eq!(describe(azure(&key)), "AZURE_STORAGE_KEY");
    let plan = azure(&env(&[(
        "IDENTITY_ENDPOINT",
        "http://localhost:42356/msi/token",
    )]))
    .unwrap();
    assert_eq!(plan.hosts(), ["localhost"]);
    refused(
        azure(&env(&[("IDENTITY_ENDPOINT", "http://localhost/msi?FAKE")])),
        "IDENTITY_ENDPOINT",
    );
}

#[test]
fn a_sas_token_is_split_or_refused_by_name() {
    let plan = azure(&env(&[(
        "AZURE_STORAGE_SAS_TOKEN",
        "?sv=2021&sig=FAKE%2Bsig",
    )]))
    .unwrap();
    let AzureStep::Sas { pairs, .. } = &plan.step else {
        panic!("{}", plan.describe())
    };
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(n, v)| (n.as_str(), v.expose()))
        .collect();
    assert_eq!(pairs, [("sv", "2021"), ("sig", "FAKE+sig")]);
    refused(
        azure(&env(&[("AZURE_STORAGE_SAS_TOKEN", "FAKE-no-pairs")])),
        "AZURE_STORAGE_SAS_TOKEN",
    );
    refused(
        AzurePlan::resolve(&env(&[]), Some(&Credentials::azure_sas("FAKE-no-pairs"))),
        "Credentials::azure_sas",
    );
}

#[test]
fn explicit_azure_credentials_replace_the_chain() {
    let environment = env(&[
        ("AZURE_STORAGE_KEY", "FAKE-ENV-KEY"),
        ("IDENTITY_ENDPOINT", "http://localhost:1/msi"),
        ("AZURE_AUTHORITY_HOST", "https://login.microsoftonline.de"),
    ]);
    let resolve =
        |credentials: Credentials| AzurePlan::resolve(&environment, Some(&credentials)).unwrap();
    let plan = resolve(Credentials::azure_access_key("FAKE-KEY"));
    assert!(matches!(&plan.step, AzureStep::AccessKey { key, .. } if key.expose() == "FAKE-KEY"));
    let plan = resolve(Credentials::azure_sas("sv=1&sig=FAKE"));
    assert!(matches!(plan.step, AzureStep::Sas { .. }));
    // The locations the environment names still apply: they are not credentials.
    let plan = resolve(Credentials::azure_client_secret(
        "FAKE-T", "FAKE-C", "FAKE-S",
    ));
    assert_eq!(plan.hosts(), Vec::<String>::new());
    let plan = resolve(Credentials::azure_managed_identity(None));
    assert!(matches!(
        &plan.step,
        AzureStep::Managed {
            client_id: None,
            ..
        }
    ));
    assert_eq!(plan.hosts(), ["localhost"]);
    // An explicit client secret is held to an https:// authority as the chain's is.
    let over_http = env(&[("AZURE_AUTHORITY_HOST", "http://login.example")]);
    refused(
        AzurePlan::resolve(
            &over_http,
            Some(&Credentials::azure_client_secret(
                "FAKE-T", "FAKE-C", "FAKE-S",
            )),
        ),
        "AZURE_AUTHORITY_HOST",
    );
}

#[test]
fn the_azure_cli_and_the_librarys_own_names_are_never_read() {
    let plan = azure(&env(&[
        ("AZURE_USE_AZURE_CLI", "true"),
        ("AZURE_CREDENTIAL_TYPE", "azure_cli"),
        ("AZURE_STORAGE_ACCOUNT_KEY", "FAKE-object-store-alias"),
        ("AZURE_STORAGE_USE_EMULATOR", "true"),
        ("AZURE_ALLOW_HTTP", "true"),
    ]))
    .unwrap();
    assert!(matches!(
        plan.step,
        AzureStep::Managed {
            client_id: None,
            endpoint: None,
            ..
        }
    ));
}

// ------------------------------------------------------------------------------------------- what reaches the library

#[test]
fn the_s3_builder_gets_the_chosen_steps_settings_only() {
    use AmazonS3ConfigKey as K;
    let keys = s3(&env(&[
        ("AWS_REGION", "eu-west-1"),
        ("AWS_ACCESS_KEY_ID", "FAKE-AKID"),
        ("AWS_SECRET_ACCESS_KEY", "FAKE-SECRET"),
        ("AWS_SESSION_TOKEN", "FAKE-TOKEN"),
    ]))
    .unwrap()
    .apply(AmazonS3Builder::new());
    assert_eq!(
        keys.get_config_value(&K::Region).as_deref(),
        Some("eu-west-1")
    );
    assert_eq!(
        keys.get_config_value(&K::AccessKeyId).as_deref(),
        Some("FAKE-AKID")
    );
    assert_eq!(
        keys.get_config_value(&K::SecretAccessKey).as_deref(),
        Some("FAKE-SECRET")
    );
    assert_eq!(
        keys.get_config_value(&K::Token).as_deref(),
        Some("FAKE-TOKEN")
    );
    assert_eq!(keys.get_config_value(&K::WebIdentityTokenFile), None);

    let web = s3(&env(&[
        ("AWS_WEB_IDENTITY_TOKEN_FILE", "/FAKE/token"),
        ("AWS_ROLE_ARN", "arn:FAKE"),
        ("AWS_ENDPOINT_URL_STS", "https://sts.internal"),
    ]))
    .unwrap()
    .apply(AmazonS3Builder::new());
    assert_eq!(
        web.get_config_value(&K::Region).as_deref(),
        Some("us-east-1")
    );
    assert_eq!(
        web.get_config_value(&K::WebIdentityTokenFile).as_deref(),
        Some("/FAKE/token")
    );
    assert_eq!(
        web.get_config_value(&K::RoleArn).as_deref(),
        Some("arn:FAKE")
    );
    assert_eq!(
        web.get_config_value(&K::StsEndpoint).as_deref(),
        Some("https://sts.internal")
    );
    assert_eq!(web.get_config_value(&K::RoleSessionName), None);
    assert_eq!(web.get_config_value(&K::AccessKeyId), None);

    let task = s3(&env(&[(
        "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
        "/v2/FAKE",
    )]))
    .unwrap();
    let task = task.apply(AmazonS3Builder::new());
    assert_eq!(
        task.get_config_value(&K::ContainerCredentialsRelativeUri)
            .as_deref(),
        Some("/v2/FAKE")
    );

    let container = s3(&env(&[
        (
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
            "http://127.0.0.1:9/creds",
        ),
        ("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE", "/FAKE/token"),
    ]))
    .unwrap()
    .apply(AmazonS3Builder::new());
    assert_eq!(
        container
            .get_config_value(&K::ContainerCredentialsFullUri)
            .as_deref(),
        Some("http://127.0.0.1:9/creds")
    );
    assert_eq!(
        container
            .get_config_value(&K::ContainerAuthorizationTokenFile)
            .as_deref(),
        Some("/FAKE/token")
    );

    let instance = s3(&env(&[(
        "AWS_EC2_METADATA_SERVICE_ENDPOINT",
        "http://169.254.169.254:80",
    )]))
    .unwrap();
    let instance = instance.apply(AmazonS3Builder::new());
    assert_eq!(
        instance.get_config_value(&K::MetadataEndpoint).as_deref(),
        Some("http://169.254.169.254:80")
    );
    assert_eq!(
        instance.get_config_value(&K::ContainerCredentialsRelativeUri),
        None
    );
}

#[test]
fn the_gcs_builder_always_names_its_endpoint() {
    use object_store::gcp::GoogleConfigKey as K;
    let metadata = gcs(&env(&[]), None).unwrap();
    let builder = metadata.apply(GoogleCloudStorageBuilder::new(), None);
    // Google's endpoint, named: a key's own `gcs_base_url` cannot move the store (SPEC §10.3).
    assert_eq!(
        builder.get_config_value(&K::BaseUrl).as_deref(),
        Some("https://storage.googleapis.com")
    );
    let builder = metadata.apply(
        GoogleCloudStorageBuilder::new(),
        Some("http://127.0.0.1:4443"),
    );
    assert_eq!(
        builder.get_config_value(&K::BaseUrl).as_deref(),
        Some("http://127.0.0.1:4443")
    );
    assert_eq!(builder.get_config_value(&K::ApplicationCredentials), None);

    let key = gcs(
        &env(&[]),
        Some(&Credentials::gcs_service_account_key(SERVICE_ACCOUNT)),
    )
    .unwrap();
    let builder = key.apply(GoogleCloudStorageBuilder::new(), None);
    assert_eq!(
        builder.get_config_value(&K::ServiceAccountKey).as_deref(),
        Some(SERVICE_ACCOUNT)
    );

    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "user.json", AUTHORIZED_USER);
    let file = gcs(&env(&[("GOOGLE_APPLICATION_CREDENTIALS", &path)]), None).unwrap();
    let builder = file.apply(GoogleCloudStorageBuilder::new(), None);
    assert_eq!(
        builder
            .get_config_value(&K::ApplicationCredentials)
            .as_deref(),
        Some(path.as_str())
    );
    assert_eq!(builder.get_config_value(&K::ServiceAccountKey), None);
}

#[test]
fn the_azure_builder_never_gets_the_cli_or_a_credential_type() {
    use object_store::azure::AzureConfigKey as K;
    let check_no_cli = |builder: &MicrosoftAzureBuilder| {
        assert_eq!(
            builder.get_config_value(&K::UseAzureCli).as_deref(),
            Some("false")
        );
        assert_eq!(builder.get_config_value(&K::CredentialType), None);
    };
    let key = azure(&env(&[("AZURE_STORAGE_KEY", "FAKE-KEY")]))
        .unwrap()
        .apply(MicrosoftAzureBuilder::new());
    assert_eq!(
        key.get_config_value(&K::AccessKey).as_deref(),
        Some("FAKE-KEY")
    );
    check_no_cli(&key);

    let secret = azure(&env(&[
        ("AZURE_CLIENT_ID", "FAKE-C"),
        ("AZURE_TENANT_ID", "FAKE-T"),
        ("AZURE_CLIENT_SECRET", "FAKE-S"),
        ("AZURE_AUTHORITY_HOST", "https://login.microsoftonline.us"),
        ("AZURE_USE_AZURE_CLI", "true"),
    ]))
    .unwrap()
    .apply(MicrosoftAzureBuilder::new());
    assert_eq!(
        secret.get_config_value(&K::ClientId).as_deref(),
        Some("FAKE-C")
    );
    assert_eq!(
        secret.get_config_value(&K::AuthorityId).as_deref(),
        Some("FAKE-T")
    );
    assert_eq!(
        secret.get_config_value(&K::ClientSecret).as_deref(),
        Some("FAKE-S")
    );
    assert_eq!(
        secret.get_config_value(&K::AuthorityHost).as_deref(),
        Some("https://login.microsoftonline.us")
    );
    assert_eq!(secret.get_config_value(&K::AccessKey), None);
    check_no_cli(&secret);

    let workload = azure(&env(&[
        ("AZURE_CLIENT_ID", "FAKE-C"),
        ("AZURE_TENANT_ID", "FAKE-T"),
        ("AZURE_FEDERATED_TOKEN_FILE", "/FAKE/token"),
        ("AZURE_CLIENT_SECRET", "FAKE-S"),
    ]))
    .unwrap()
    .apply(MicrosoftAzureBuilder::new());
    assert_eq!(
        workload.get_config_value(&K::FederatedTokenFile).as_deref(),
        Some("/FAKE/token")
    );
    // Only the step picked: the client secret is not handed over beside it.
    assert_eq!(workload.get_config_value(&K::ClientSecret), None);

    let managed = azure(&env(&[
        ("AZURE_CLIENT_ID", "FAKE-C"),
        ("IDENTITY_ENDPOINT", "http://localhost:1/msi"),
    ]))
    .unwrap()
    .apply(MicrosoftAzureBuilder::new());
    assert_eq!(
        managed.get_config_value(&K::ClientId).as_deref(),
        Some("FAKE-C")
    );
    assert_eq!(
        managed.get_config_value(&K::MsiEndpoint).as_deref(),
        Some("http://localhost:1/msi")
    );
    check_no_cli(&managed);
}
