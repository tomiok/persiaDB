//! The providers' credential chains of SPEC §10.3: which step applies, decided from the store's [`Environment`] and
//! the explicit [`Credentials`] alone, then handed to the provider's library as explicit settings for that step only.
//! The library's own readers of the environment (`from_env`) are never used, and no variable is forwarded by its name,
//! so a variable SPEC §10.3 does not list (the Azure CLI's, one allowing plain HTTP) changes nothing.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey};
use object_store::azure::MicrosoftAzureBuilder;
use object_store::gcp::GoogleCloudStorageBuilder;

use crate::credentials::{Credentials, Kind};
use crate::credentials_file::{FileType, file_type};
use crate::endpoint::{Endpoint, Scheme};
use crate::environment::Environment;
use crate::secret::{Secret, scrub};

/// Why a store cannot be opened, in Persia's words: it names a variable, an option or a file's source, never a value
/// (SPEC §10.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal(String);

impl Refusal {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self(reason.into())
    }

    #[cfg(test)]
    pub(crate) fn reason(&self) -> &str {
        &self.0
    }

    pub(crate) fn into_reason(self) -> String {
        self.0
    }
}

/// The hosts of the metadata and container endpoints the libraries use by default: never through a proxy (SPEC §10.3).
pub(crate) const METADATA_HOSTS: [&str; 5] = [
    "169.254.169.254",
    "169.254.170.2",
    "169.254.170.23",
    "fd00:ec2::23",
    "metadata.google.internal",
];

/// An endpoint from the environment, checked (SPEC §10.3, Endpoints).
fn endpoint(environment: &Environment, name: &str) -> Result<Option<(String, Endpoint)>, Refusal> {
    environment
        .text(name)?
        .map(|text| {
            Endpoint::parse(text)
                .map(|parsed| (text.to_owned(), parsed))
                .map_err(|why| Refusal::new(format!("{name}: {why}")))
        })
        .transpose()
}

/// An endpoint a secret is sent to (STS, an OAuth authority): `https://` only, whatever `allow_http` says, so a token
/// or a client secret never crosses plain HTTP (SPEC §10.3).
fn https_endpoint(
    environment: &Environment,
    name: &str,
) -> Result<Option<(String, Endpoint)>, Refusal> {
    let found = endpoint(environment, name)?;
    if found
        .as_ref()
        .is_some_and(|(_, found)| found.scheme != Scheme::Https)
    {
        return Err(Refusal::new(format!(
            "{name}: the endpoint is https:// only"
        )));
    }
    Ok(found)
}

/// A text variable that must be there once its step is chosen.
fn required<'e>(environment: &'e Environment, name: &str) -> Result<&'e str, Refusal> {
    environment
        .text(name)?
        .ok_or_else(|| Refusal::new(format!("{name} is not set")))
}

/// The explicit credentials did not match the provider: the caller refused them first, so this is a backstop.
fn mismatch() -> Refusal {
    Refusal::new("the credentials are for another provider")
}

// ---------------------------------------------------------------------------------------------------------------- S3

/// The S3 step that applies (SPEC §10.3, S3).
pub(crate) enum S3Step {
    Keys {
        id: Secret,
        secret: Secret,
        token: Option<Secret>,
        from: &'static str,
    },
    WebIdentity {
        token_file: String,
        role_arn: String,
        session_name: Option<String>,
        sts: Option<(String, Endpoint)>,
    },
    Task {
        relative_uri: String,
    },
    Container {
        full_uri: String,
        host: String,
        token_file: String,
    },
    Instance {
        endpoint: Option<(String, Endpoint)>,
    },
}

/// The S3 store's region and credential step.
pub(crate) struct S3Plan {
    pub(crate) region: String,
    pub(crate) step: S3Step,
}

impl S3Plan {
    /// SPEC §10.3, S3: the first step that applies; a refusal only where the chain reaches it.
    pub(crate) fn resolve(
        environment: &Environment,
        credentials: Option<&Credentials>,
        region: Option<&str>,
    ) -> Result<Self, Refusal> {
        let region = match region {
            Some(region) => region.to_owned(),
            None => environment
                .first_text(&["AWS_REGION", "AWS_DEFAULT_REGION"])?
                .map_or("us-east-1", |(_, region)| region)
                .to_owned(),
        };
        let step = match credentials {
            Some(credentials) => match &credentials.kind {
                Kind::AwsKeys { id, secret } => S3Step::Keys {
                    id: id.clone(),
                    secret: secret.clone(),
                    token: credentials.session_token.clone(),
                    from: "explicit AWS access key",
                },
                _ => return Err(mismatch()),
            },
            None => Self::chain(environment)?,
        };
        Ok(Self { region, step })
    }

    fn chain(environment: &Environment) -> Result<S3Step, Refusal> {
        match (
            environment.text("AWS_ACCESS_KEY_ID")?,
            environment.text("AWS_SECRET_ACCESS_KEY")?,
        ) {
            (Some(id), Some(secret)) => {
                return Ok(S3Step::Keys {
                    id: Secret::new(id),
                    secret: Secret::new(secret),
                    token: environment.text("AWS_SESSION_TOKEN")?.map(Secret::new),
                    from: "AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY",
                });
            }
            (Some(_), None) => {
                return Err(Refusal::new(
                    "AWS_ACCESS_KEY_ID is set without AWS_SECRET_ACCESS_KEY",
                ));
            }
            (None, Some(_)) => {
                return Err(Refusal::new(
                    "AWS_SECRET_ACCESS_KEY is set without AWS_ACCESS_KEY_ID",
                ));
            }
            (None, None) => {}
        }
        if let (Some(token_file), Some(role_arn)) = (
            environment.text("AWS_WEB_IDENTITY_TOKEN_FILE")?,
            environment.text("AWS_ROLE_ARN")?,
        ) {
            let sts = https_endpoint(environment, "AWS_ENDPOINT_URL_STS")?;
            return Ok(S3Step::WebIdentity {
                token_file: token_file.to_owned(),
                role_arn: role_arn.to_owned(),
                session_name: environment
                    .text("AWS_ROLE_SESSION_NAME")?
                    .map(str::to_owned),
                sts,
            });
        }
        if let Some(relative_uri) = environment.text("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI")? {
            // Appended to `http://169.254.170.2`: an `@` would make that address user information and send the
            // request to another host, past the proxy exclusion (SPEC §10.3).
            if !relative_uri.starts_with('/') || relative_uri.contains(['@', '\\']) {
                return Err(Refusal::new(
                    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI is a path that starts with `/`, without `@` or `\\`",
                ));
            }
            return Ok(S3Step::Task {
                relative_uri: relative_uri.to_owned(),
            });
        }
        if environment.is_set("AWS_CONTAINER_CREDENTIALS_FULL_URI") {
            return Self::container(environment);
        }
        Self::instance(environment)
    }

    /// SPEC §10.3, S3 step 5: a container endpoint with its token file, over plain HTTP only to a host that cannot be
    /// another machine's (no name is resolved).
    fn container(environment: &Environment) -> Result<S3Step, Refusal> {
        let Some(token_file) = environment.text("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE")? else {
            return Err(Refusal::new(
                if environment.is_set("AWS_CONTAINER_AUTHORIZATION_TOKEN") {
                    "AWS_CONTAINER_AUTHORIZATION_TOKEN (the token by value) is not supported: \
                     AWS_CONTAINER_CREDENTIALS_FULL_URI needs AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE"
                } else {
                    "AWS_CONTAINER_CREDENTIALS_FULL_URI is set without AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE"
                },
            ));
        };
        let Some((full_uri, parsed)) = endpoint(environment, "AWS_CONTAINER_CREDENTIALS_FULL_URI")?
        else {
            return Err(Refusal::new(
                "AWS_CONTAINER_CREDENTIALS_FULL_URI is not set",
            ));
        };
        if parsed.scheme == Scheme::Http && !container_host_allowed(&parsed.host) {
            return Err(Refusal::new(
                "AWS_CONTAINER_CREDENTIALS_FULL_URI: over http:// only to a loopback address, 169.254.170.2, \
                 169.254.170.23, fd00:ec2::23 or localhost (https:// to any host)",
            ));
        }
        Ok(S3Step::Container {
            full_uri,
            host: parsed.host,
            token_file: token_file.to_owned(),
        })
    }

    /// SPEC §10.3, S3 step 6: the instance metadata, unless it is turned off or a shared file was meant.
    fn instance(environment: &Environment) -> Result<S3Step, Refusal> {
        if environment
            .text("AWS_EC2_METADATA_DISABLED")?
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
        {
            return Err(Refusal::new(
                "AWS_EC2_METADATA_DISABLED is true, and no earlier step of the S3 credential chain applies",
            ));
        }
        for name in [
            "AWS_PROFILE",
            "AWS_CONFIG_FILE",
            "AWS_SHARED_CREDENTIALS_FILE",
        ] {
            if environment.is_set(name) {
                return Err(Refusal::new(format!(
                    "{name} is set: the AWS shared config and credentials files are not read yet (ROADMAP 12.1.8)"
                )));
            }
        }
        Ok(S3Step::Instance {
            endpoint: endpoint(environment, "AWS_EC2_METADATA_SERVICE_ENDPOINT")?,
        })
    }

    /// The builder with the region and this step's settings only.
    pub(crate) fn apply(&self, builder: AmazonS3Builder) -> AmazonS3Builder {
        let builder = builder.with_region(&self.region);
        match &self.step {
            S3Step::Keys {
                id, secret, token, ..
            } => {
                let builder = builder
                    .with_access_key_id(id.expose())
                    .with_secret_access_key(secret.expose());
                match token {
                    Some(token) => builder.with_token(token.expose()),
                    None => builder,
                }
            }
            S3Step::WebIdentity {
                token_file,
                role_arn,
                session_name,
                sts,
            } => {
                let mut builder = builder
                    .with_config(AmazonS3ConfigKey::WebIdentityTokenFile, token_file)
                    .with_config(AmazonS3ConfigKey::RoleArn, role_arn);
                if let Some(session_name) = session_name {
                    builder = builder.with_config(AmazonS3ConfigKey::RoleSessionName, session_name);
                }
                if let Some((sts, _)) = sts {
                    builder = builder.with_config(AmazonS3ConfigKey::StsEndpoint, sts);
                }
                builder
            }
            S3Step::Task { relative_uri } => builder.with_config(
                AmazonS3ConfigKey::ContainerCredentialsRelativeUri,
                relative_uri,
            ),
            S3Step::Container {
                full_uri,
                token_file,
                ..
            } => builder
                .with_config(AmazonS3ConfigKey::ContainerCredentialsFullUri, full_uri)
                .with_config(
                    AmazonS3ConfigKey::ContainerAuthorizationTokenFile,
                    token_file,
                ),
            S3Step::Instance { endpoint } => match endpoint {
                Some((endpoint, _)) => builder.with_metadata_endpoint(endpoint),
                None => builder,
            },
        }
    }

    /// The host-local credential endpoints this step reaches (instance metadata, container), which never go through a
    /// proxy (SPEC §10.3). STS is an internet host: it goes through the proxy as the store's own requests do.
    pub(crate) fn hosts(&self) -> Vec<String> {
        match &self.step {
            S3Step::Keys { .. } | S3Step::WebIdentity { .. } => Vec::new(),
            S3Step::Task { .. } => vec!["169.254.170.2".to_owned()],
            S3Step::Container { host, .. } => vec![host.clone()],
            S3Step::Instance { endpoint } => vec![
                endpoint
                    .as_ref()
                    .map_or_else(|| "169.254.169.254".to_owned(), |(_, e)| e.host.clone()),
            ],
        }
    }

    /// What the step is, for `Debug` and errors.
    pub(crate) fn describe(&self) -> &'static str {
        match &self.step {
            S3Step::Keys { from, .. } => from,
            S3Step::WebIdentity { .. } => {
                "web identity (AWS_WEB_IDENTITY_TOKEN_FILE and AWS_ROLE_ARN)"
            }
            S3Step::Task { .. } => "ECS task role (AWS_CONTAINER_CREDENTIALS_RELATIVE_URI)",
            S3Step::Container { .. } => "container endpoint (AWS_CONTAINER_CREDENTIALS_FULL_URI)",
            S3Step::Instance { .. } => "instance metadata (IMDSv2)",
        }
    }
}

/// Whether a plain-HTTP container endpoint may be `host` (SPEC §10.3, S3 step 5): an IP address in loopback,
/// 169.254.170.2, 169.254.170.23, `fd00:ec2::23`, or `localhost`. A name is never resolved here.
fn container_host_allowed(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(ip) => {
            let ip = ip.to_canonical();
            ip.is_loopback()
                || ["169.254.170.2", "169.254.170.23", "fd00:ec2::23"]
                    .iter()
                    .any(|allowed| allowed.parse::<IpAddr>().is_ok_and(|allowed| allowed == ip))
        }
        Err(_) => false,
    }
}

// --------------------------------------------------------------------------------------------------------------- GCS

/// The GCS step that applies (SPEC §10.3, GCS).
pub(crate) enum GcsStep {
    /// A service-account key's JSON text.
    Key(Secret),
    /// A credentials file, checked to be of a type the library can use.
    File {
        path: String,
        source: String,
        authorized_user: bool,
    },
    /// The GCE metadata server.
    Metadata,
}

/// The GCS store's credential step.
pub(crate) struct GcsPlan {
    pub(crate) step: GcsStep,
}

impl GcsPlan {
    /// SPEC §10.3, GCS: the first step that applies. A credentials file is read now, so one of a type the library
    /// cannot use fails here, naming where it came from and its type; `secrets` are scrubbed from that type.
    pub(crate) fn resolve(
        environment: &Environment,
        credentials: Option<&Credentials>,
        secrets: &[&str],
    ) -> Result<Self, Refusal> {
        let step = match credentials.map(|credentials| &credentials.kind) {
            Some(Kind::GcsServiceAccountKey(json)) => {
                let source = "the key Credentials::gcs_service_account_key gives";
                match file_type(json.expose().as_bytes()) {
                    Err(()) => return Err(Refusal::new(format!("{source} is not a JSON object"))),
                    Ok(FileType::Absent) => {}
                    Ok(FileType::Plain(kind)) if kind == "service_account" => {}
                    Ok(other) => {
                        return Err(unusable(source, &other, &["service_account"], secrets));
                    }
                }
                GcsStep::Key(json.clone())
            }
            Some(Kind::GcsCredentialsFile(path)) => {
                let source = "the file Credentials::gcs_credentials_file names";
                let path = path
                    .to_str()
                    .ok_or_else(|| Refusal::new(format!("the path of {source} is not UTF-8")))?;
                file(path, source.to_owned(), secrets)?
            }
            Some(_) => return Err(mismatch()),
            None => Self::chain(environment, secrets)?,
        };
        Ok(Self { step })
    }

    fn chain(environment: &Environment, secrets: &[&str]) -> Result<GcsStep, Refusal> {
        if let Some(path) = environment.text("GOOGLE_APPLICATION_CREDENTIALS")? {
            return file(
                path,
                "the file GOOGLE_APPLICATION_CREDENTIALS names".to_owned(),
                secrets,
            );
        }
        let (home, relative) = if cfg!(windows) {
            (
                "APPDATA",
                ["gcloud", "application_default_credentials.json"]
                    .iter()
                    .collect::<PathBuf>(),
            )
        } else {
            (
                "HOME",
                [".config", "gcloud", "application_default_credentials.json"]
                    .iter()
                    .collect::<PathBuf>(),
            )
        };
        if let Some(root) = environment.text(home)? {
            let path = Path::new(root).join(relative);
            if path.exists() {
                let path = path.to_str().ok_or_else(|| {
                    Refusal::new(format!(
                        "the path of gcloud's file under ${home} is not UTF-8"
                    ))
                })?;
                return file(
                    path,
                    format!("gcloud's application default credentials file under ${home}"),
                    secrets,
                );
            }
        }
        Ok(GcsStep::Metadata)
    }

    /// The builder with this step's settings only, and the endpoint always named, so a service-account key's own
    /// `gcs_base_url` never moves the store (SPEC §10.3).
    pub(crate) fn apply(
        &self,
        builder: GoogleCloudStorageBuilder,
        endpoint: Option<&str>,
    ) -> GoogleCloudStorageBuilder {
        let builder = builder.with_base_url(endpoint.unwrap_or(GCS_BASE_URL));
        match &self.step {
            GcsStep::Key(json) => builder.with_service_account_key(json.expose()),
            GcsStep::File { path, .. } => builder.with_application_credentials(path),
            GcsStep::Metadata => builder,
        }
    }

    /// What the step is, for `Debug` and errors.
    pub(crate) fn describe(&self) -> String {
        match &self.step {
            GcsStep::Key(_) => "explicit GCS service-account key".to_owned(),
            GcsStep::File {
                source,
                authorized_user,
                ..
            } => format!(
                "{source}, {}",
                if *authorized_user {
                    "an authorized user's"
                } else {
                    "a service account's"
                }
            ),
            // The library reads gcloud's file under the process's home before the metadata server (SPEC §10.3, Read by
            // the libraries; ROADMAP 12.1.22), so this step can end up as that file.
            GcsStep::Metadata => {
                "GCE metadata server, or gcloud's file under the process's home".to_owned()
            }
        }
    }
}

/// Google's endpoint, named explicitly on every GCS store without `CloudOptions::endpoint` (SPEC §10.3).
pub(crate) const GCS_BASE_URL: &str = "https://storage.googleapis.com";

/// The most a credentials file is read: one is a few KiB, and a path to `/dev/zero` must not fill memory.
const MAX_CREDENTIALS_FILE: u64 = 1 << 20;

/// A credentials file, read and checked to be a type the library can use (SPEC §10.3, GCS).
fn file(path: &str, source: String, secrets: &[&str]) -> Result<GcsStep, Refusal> {
    let unreadable = |err: std::io::Error| {
        Refusal::new(if err.kind() == std::io::ErrorKind::NotFound {
            format!("{source} does not exist")
        } else {
            format!("{source} cannot be read ({})", err.kind())
        })
    };
    // A regular file only: opening a FIFO would wait for a writer, and the open with it.
    if !std::fs::metadata(path).map_err(unreadable)?.is_file() {
        return Err(Refusal::new(format!("{source} is not a regular file")));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            std::io::Read::read_to_end(
                &mut std::io::Read::take(file, MAX_CREDENTIALS_FILE + 1),
                &mut bytes,
            )
        })
        .map_err(unreadable)?;
    if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_CREDENTIALS_FILE) {
        return Err(Refusal::new(format!(
            "{source} is larger than {} KiB",
            MAX_CREDENTIALS_FILE >> 10
        )));
    }
    let authorized_user = match file_type(&bytes) {
        Ok(FileType::Plain(kind)) if kind == "service_account" => false,
        Ok(FileType::Plain(kind)) if kind == "authorized_user" => true,
        Err(()) => {
            return Err(Refusal::new(format!(
                "{source} is not a valid credentials file (not a JSON object)"
            )));
        }
        Ok(FileType::Absent) => {
            return Err(Refusal::new(format!(
                "{source} is not a valid credentials file (it has no \"type\")"
            )));
        }
        Ok(other) => {
            return Err(unusable(
                &source,
                &other,
                &["service_account", "authorized_user"],
                secrets,
            ));
        }
    };
    Ok(GcsStep::File {
        path: path.to_owned(),
        source,
        authorized_user,
    })
}

/// A credentials file or key of a type the library cannot use. Its type is shown only when it is a plain name of at
/// most 64 bytes, with any secret scrubbed from it: a file's content is never quoted (SPEC §10.3).
fn unusable(source: &str, kind: &FileType, accepted: &[&str], secrets: &[&str]) -> Refusal {
    let shown = match kind {
        FileType::Plain(kind)
            if kind.len() <= 64
                && !kind.is_empty()
                && kind
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) =>
        {
            format!("of type {}", scrub(kind, secrets.iter().copied()))
        }
        _ => "of a type that is not a name".to_owned(),
    };
    Refusal::new(format!(
        "{source} is {shown}, which this build cannot use: only {} (ROADMAP 12.1.9)",
        accepted.join(" and ")
    ))
}

// ------------------------------------------------------------------------------------------------------------- Azure

/// The Azure step that applies (SPEC §10.3, Azure).
pub(crate) enum AzureStep {
    AccessKey {
        key: Secret,
        from: &'static str,
    },
    Workload {
        client_id: String,
        tenant_id: String,
        token_file: String,
        authority: Option<(String, Endpoint)>,
    },
    ClientSecret {
        client_id: String,
        tenant_id: String,
        secret: Secret,
        authority: Option<(String, Endpoint)>,
        from: &'static str,
    },
    Sas {
        pairs: Vec<(String, Secret)>,
        from: &'static str,
    },
    Managed {
        client_id: Option<String>,
        endpoint: Option<(String, Endpoint)>,
        from: &'static str,
    },
}

/// The Azure store's credential step.
pub(crate) struct AzurePlan {
    pub(crate) step: AzureStep,
}

impl AzurePlan {
    /// SPEC §10.3, Azure: the first step that applies, in the library's order (workload identity before a client
    /// secret). The Azure CLI is never a step.
    pub(crate) fn resolve(
        environment: &Environment,
        credentials: Option<&Credentials>,
    ) -> Result<Self, Refusal> {
        let step = match credentials.map(|credentials| &credentials.kind) {
            Some(Kind::AzureAccessKey(key)) => AzureStep::AccessKey {
                key: key.clone(),
                from: "explicit Azure access key",
            },
            Some(Kind::AzureSas(token)) => AzureStep::Sas {
                pairs: sas(token.expose(), "the SAS token Credentials::azure_sas gives")?,
                from: "explicit Azure SAS token",
            },
            Some(Kind::AzureClientSecret {
                tenant_id,
                client_id,
                secret,
            }) => AzureStep::ClientSecret {
                client_id: client_id.clone(),
                tenant_id: tenant_id.clone(),
                secret: secret.clone(),
                authority: https_endpoint(environment, "AZURE_AUTHORITY_HOST")?,
                from: "explicit Azure client secret",
            },
            Some(Kind::AzureManagedIdentity { client_id }) => AzureStep::Managed {
                client_id: client_id.clone(),
                endpoint: endpoint(environment, "IDENTITY_ENDPOINT")?,
                from: "explicit Azure managed identity",
            },
            Some(_) => return Err(mismatch()),
            None => Self::chain(environment)?,
        };
        Ok(Self { step })
    }

    fn chain(environment: &Environment) -> Result<AzureStep, Refusal> {
        if let Some(key) = environment.text("AZURE_STORAGE_KEY")? {
            return Ok(AzureStep::AccessKey {
                key: Secret::new(key),
                from: "AZURE_STORAGE_KEY",
            });
        }
        let identity =
            environment.is_set("AZURE_CLIENT_ID") && environment.is_set("AZURE_TENANT_ID");
        if identity && environment.is_set("AZURE_FEDERATED_TOKEN_FILE") {
            return Ok(AzureStep::Workload {
                client_id: required(environment, "AZURE_CLIENT_ID")?.to_owned(),
                tenant_id: required(environment, "AZURE_TENANT_ID")?.to_owned(),
                token_file: required(environment, "AZURE_FEDERATED_TOKEN_FILE")?.to_owned(),
                authority: https_endpoint(environment, "AZURE_AUTHORITY_HOST")?,
            });
        }
        if identity && environment.is_set("AZURE_CLIENT_SECRET") {
            return Ok(AzureStep::ClientSecret {
                client_id: required(environment, "AZURE_CLIENT_ID")?.to_owned(),
                tenant_id: required(environment, "AZURE_TENANT_ID")?.to_owned(),
                secret: Secret::new(required(environment, "AZURE_CLIENT_SECRET")?),
                authority: https_endpoint(environment, "AZURE_AUTHORITY_HOST")?,
                from: "AZURE_CLIENT_ID, AZURE_TENANT_ID and AZURE_CLIENT_SECRET",
            });
        }
        if let Some(token) = environment.text("AZURE_STORAGE_SAS_TOKEN")? {
            return Ok(AzureStep::Sas {
                pairs: sas(token, "AZURE_STORAGE_SAS_TOKEN")?,
                from: "AZURE_STORAGE_SAS_TOKEN",
            });
        }
        Ok(AzureStep::Managed {
            client_id: environment.text("AZURE_CLIENT_ID")?.map(str::to_owned),
            endpoint: endpoint(environment, "IDENTITY_ENDPOINT")?,
            from: "managed identity",
        })
    }

    /// The builder with this step's settings only. `use_azure_cli` and `credential_type` stay unset, so the library
    /// takes exactly this step.
    pub(crate) fn apply(&self, builder: MicrosoftAzureBuilder) -> MicrosoftAzureBuilder {
        let with_authority = |builder: MicrosoftAzureBuilder,
                              authority: &Option<(String, Endpoint)>| {
            match authority {
                Some((authority, _)) => builder.with_authority_host(authority),
                None => builder,
            }
        };
        match &self.step {
            AzureStep::AccessKey { key, .. } => builder.with_access_key(key.expose()),
            AzureStep::Workload {
                client_id,
                tenant_id,
                token_file,
                authority,
            } => with_authority(
                builder
                    .with_client_id(client_id)
                    .with_tenant_id(tenant_id)
                    .with_federated_token_file(token_file),
                authority,
            ),
            AzureStep::ClientSecret {
                client_id,
                tenant_id,
                secret,
                authority,
                ..
            } => with_authority(
                builder.with_client_secret_authorization(client_id, secret.expose(), tenant_id),
                authority,
            ),
            AzureStep::Sas { pairs, .. } => builder.with_sas_authorization(
                pairs
                    .iter()
                    .map(|(name, value)| (name.clone(), value.expose().to_owned()))
                    .collect::<Vec<_>>(),
            ),
            AzureStep::Managed {
                client_id,
                endpoint,
                ..
            } => {
                let builder = match client_id {
                    Some(client_id) => builder.with_client_id(client_id),
                    None => builder,
                };
                match endpoint {
                    Some((endpoint, _)) => builder.with_msi_endpoint(endpoint),
                    None => builder,
                }
            }
        }
    }

    /// The host-local credential endpoint this step reaches (the identity or instance metadata endpoint), which never
    /// goes through a proxy (SPEC §10.3). The authority (Microsoft Entra ID) is an internet host: it goes through the
    /// proxy as the store's own requests do.
    pub(crate) fn hosts(&self) -> Vec<String> {
        match &self.step {
            AzureStep::AccessKey { .. }
            | AzureStep::Sas { .. }
            | AzureStep::Workload { .. }
            | AzureStep::ClientSecret { .. } => Vec::new(),
            AzureStep::Managed { endpoint, .. } => vec![
                endpoint
                    .as_ref()
                    .map_or_else(|| "169.254.169.254".to_owned(), |(_, e)| e.host.clone()),
            ],
        }
    }

    /// What the step is, for `Debug` and errors.
    pub(crate) fn describe(&self) -> &'static str {
        match &self.step {
            AzureStep::AccessKey { from, .. }
            | AzureStep::ClientSecret { from, .. }
            | AzureStep::Sas { from, .. }
            | AzureStep::Managed { from, .. } => from,
            AzureStep::Workload { .. } => {
                "workload identity (AZURE_CLIENT_ID, AZURE_TENANT_ID and AZURE_FEDERATED_TOKEN_FILE)"
            }
        }
    }
}

/// A SAS token's query pairs, split as the library splits one; the error names `source`, never the token.
fn sas(token: &str, source: &str) -> Result<Vec<(String, Secret)>, Refusal> {
    object_store::azure::split_sas(token)
        .map(|pairs| {
            pairs
                .into_iter()
                .map(|(name, value)| (name, Secret::new(value)))
                .collect()
        })
        .map_err(|_| {
            Refusal::new(format!(
                "{source} is not a SAS token (name=value pairs joined by '&')"
            ))
        })
}

#[cfg(test)]
mod tests;
