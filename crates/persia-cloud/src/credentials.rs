//! [`Credentials`]: explicit credentials, which replace the provider's chain (SPEC §10.3).

use std::fmt;
use std::path::PathBuf;

use persia_storage::CloudProvider;

use crate::secret::Secret;

/// A provider's credentials, given explicitly with [`CloudOptions::credentials`](crate::CloudOptions::credentials):
/// they replace the provider's chain of SPEC §10.3. Credentials of another provider than the URL's fail the open
/// ([`OpenError::Credentials`](crate::OpenError::Credentials)).
///
/// Opaque: its `Debug` shows only its kind, never a value, and no error or event of this crate shows one (SPEC
/// §10.1.2, Secrets). They are not wiped from memory: the provider's library keeps its own copies.
///
/// ```
/// use persia_cloud::{CloudOptions, Credentials};
///
/// let credentials = Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET").aws_session_token("FAKE-TOKEN");
/// assert!(!format!("{credentials:?}").contains("FAKE-SECRET"));
/// let options = CloudOptions::new().credentials(credentials);
/// # drop(options);
/// ```
#[derive(Clone)]
pub struct Credentials {
    pub(crate) kind: Kind,
    /// Set by [`aws_session_token`](Credentials::aws_session_token); on another kind than AWS keys the open fails.
    pub(crate) session_token: Option<Secret>,
}

/// What the credentials are.
#[derive(Clone)]
pub(crate) enum Kind {
    AwsKeys {
        id: Secret,
        secret: Secret,
    },
    GcsServiceAccountKey(Secret),
    GcsCredentialsFile(PathBuf),
    AzureAccessKey(Secret),
    AzureSas(Secret),
    AzureClientSecret {
        tenant_id: String,
        client_id: String,
        secret: Secret,
    },
    AzureManagedIdentity {
        client_id: Option<String>,
    },
}

impl Credentials {
    fn of(kind: Kind) -> Self {
        Self {
            kind,
            session_token: None,
        }
    }

    /// An AWS access key: its id and its secret (S3). Add a session token with
    /// [`aws_session_token`](Self::aws_session_token) for temporary credentials.
    pub fn aws_keys(
        access_key_id: impl Into<String>,
        secret_access_key: impl Into<String>,
    ) -> Self {
        Self::of(Kind::AwsKeys {
            id: Secret::new(access_key_id),
            secret: Secret::new(secret_access_key),
        })
    }

    /// The session token of temporary AWS keys. Only [`aws_keys`](Self::aws_keys) take one: on other credentials the
    /// open fails ([`OpenError::InvalidOption`](crate::OpenError::InvalidOption)).
    #[must_use]
    pub fn aws_session_token(mut self, token: impl Into<String>) -> Self {
        self.session_token = Some(Secret::new(token));
        self
    }

    /// A GCS service account's key: the JSON text of its key file (`"type": "service_account"`). A key's own
    /// `gcs_base_url` never moves the store (SPEC §10.3), and its `disable_oauth: true` turns signing off.
    pub fn gcs_service_account_key(json: impl Into<String>) -> Self {
        Self::of(Kind::GcsServiceAccountKey(Secret::new(json)))
    }

    /// A GCS credentials file: a service account's key file or gcloud's authorized user file
    /// (`application_default_credentials.json`), read when the store is opened. Another type fails the open (SPEC
    /// §10.3).
    pub fn gcs_credentials_file(path: impl Into<PathBuf>) -> Self {
        Self::of(Kind::GcsCredentialsFile(path.into()))
    }

    /// An Azure storage account's access key (base64, as the portal shows it).
    pub fn azure_access_key(key: impl Into<String>) -> Self {
        Self::of(Kind::AzureAccessKey(Secret::new(key)))
    }

    /// An Azure SAS token: its query text (`sv=…&sig=…`, with or without the leading `?`).
    pub fn azure_sas(token: impl Into<String>) -> Self {
        Self::of(Kind::AzureSas(Secret::new(token)))
    }

    /// An Azure service principal's client secret, at the authority `AZURE_AUTHORITY_HOST` names in the store's
    /// environment, or Microsoft's.
    pub fn azure_client_secret(
        tenant_id: impl Into<String>,
        client_id: impl Into<String>,
        secret: impl Into<String>,
    ) -> Self {
        Self::of(Kind::AzureClientSecret {
            tenant_id: tenant_id.into(),
            client_id: client_id.into(),
            secret: Secret::new(secret),
        })
    }

    /// An Azure managed identity: the system-assigned one, or the user-assigned one whose client id is given, at the
    /// endpoint `IDENTITY_ENDPOINT` names in the store's environment, or the instance metadata endpoint.
    pub fn azure_managed_identity(client_id: Option<String>) -> Self {
        Self::of(Kind::AzureManagedIdentity { client_id })
    }

    /// The provider these credentials are for.
    pub(crate) fn provider(&self) -> CloudProvider {
        match self.kind {
            Kind::AwsKeys { .. } => CloudProvider::S3,
            Kind::GcsServiceAccountKey(_) | Kind::GcsCredentialsFile(_) => CloudProvider::Gcs,
            Kind::AzureAccessKey(_)
            | Kind::AzureSas(_)
            | Kind::AzureClientSecret { .. }
            | Kind::AzureManagedIdentity { .. } => CloudProvider::Azure,
        }
    }

    /// What they are, in words: what `Debug` shows.
    pub(crate) fn kind_name(&self) -> &'static str {
        match self.kind {
            Kind::AwsKeys { .. } if self.session_token.is_some() => {
                "AWS access key with a session token"
            }
            Kind::AwsKeys { .. } => "AWS access key",
            Kind::GcsServiceAccountKey(_) => "GCS service-account key",
            Kind::GcsCredentialsFile(_) => "GCS credentials file",
            Kind::AzureAccessKey(_) => "Azure access key",
            Kind::AzureSas(_) => "Azure SAS token",
            Kind::AzureClientSecret { .. } => "Azure client secret",
            Kind::AzureManagedIdentity { .. } => "Azure managed identity",
        }
    }

    /// Every secret value they hold, for scrubbing (SPEC §10.1.2, Secrets).
    pub(crate) fn secrets(&self) -> Vec<&str> {
        let mut secrets: Vec<&str> = match &self.kind {
            Kind::AwsKeys { id, secret } => vec![id.expose(), secret.expose()],
            Kind::GcsServiceAccountKey(secret)
            | Kind::AzureAccessKey(secret)
            | Kind::AzureSas(secret)
            | Kind::AzureClientSecret { secret, .. } => vec![secret.expose()],
            Kind::GcsCredentialsFile(_) | Kind::AzureManagedIdentity { .. } => Vec::new(),
        };
        secrets.extend(self.session_token.as_ref().map(Secret::expose));
        secrets
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Credentials")
            .field(&self.kind_name())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_kind() -> Vec<Credentials> {
        vec![
            Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET-AWS"),
            Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET-AWS")
                .aws_session_token("FAKE-TOKEN-AWS"),
            Credentials::gcs_service_account_key(r#"{"private_key":"FAKE-SECRET-GCS"}"#),
            Credentials::gcs_credentials_file("/FAKE-SECRET-DIR/key.json"),
            Credentials::azure_access_key("FAKE-SECRET-AZKEY"),
            Credentials::azure_sas("sv=1&sig=FAKE-SECRET-SAS"),
            Credentials::azure_client_secret("FAKE-TENANT", "FAKE-CLIENT", "FAKE-SECRET-CS"),
            Credentials::azure_managed_identity(Some("FAKE-CLIENT-MI".to_owned())),
        ]
    }

    #[test]
    fn debug_shows_the_kind_only() {
        for credentials in every_kind() {
            let shown = format!("{credentials:?} {credentials:#?}");
            assert!(shown.contains(credentials.kind_name()), "{shown}");
            assert!(!shown.contains("FAKE"), "{shown}");
        }
    }

    #[test]
    fn each_kind_names_its_provider() {
        use CloudProvider::{Azure, Gcs, S3};
        let providers: Vec<CloudProvider> =
            every_kind().iter().map(Credentials::provider).collect();
        assert_eq!(providers, [S3, S3, Gcs, Gcs, Azure, Azure, Azure, Azure]);
    }

    #[test]
    fn the_secrets_are_listed_for_scrubbing() {
        let keys = Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET-AWS")
            .aws_session_token("FAKE-TOKEN-AWS");
        assert_eq!(
            keys.secrets(),
            ["FAKE-AKID", "FAKE-SECRET-AWS", "FAKE-TOKEN-AWS"]
        );
        let identity = Credentials::azure_managed_identity(None);
        assert_eq!(identity.secrets(), Vec::<&str>::new());
    }
}
