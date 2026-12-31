//! The provider's error code in the body of a failed response (SPEC §10.1.2, Errors): the text of its `<Code>` element,
//! as S3, GCS (its XML API) and Azure Blob Storage write one. Only a code of [`KNOWN`] comes out, as Persia's own
//! `'static` text, so no byte of a body reaches an error whatever a server puts there.

/// What a 404 with a code says does not exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missing {
    /// The bucket, or Azure's container.
    Bucket,
    /// The object, in a bucket that exists.
    Object,
    /// Neither: the code is about something else.
    Neither,
}

/// Every code this crate shows, sorted. A code that is not here is not shown: the error then has its HTTP status only.
pub(crate) const KNOWN: &[&str] = &[
    "AccessDenied",
    "AccountIsDisabled",
    "AccountProblem",
    "AllAccessDisabled",
    "AuthenticationFailed",
    "AuthenticationRequired",
    "AuthorizationFailure",
    "AuthorizationHeaderMalformed",
    "AuthorizationPermissionMismatch",
    "AuthorizationProtocolMismatch",
    "AuthorizationServiceMismatch",
    "AuthorizationSourceIPMismatch",
    "BlobAlreadyExists",
    "BlobArchived",
    "BlobNotFound",
    "ConditionNotMet",
    "ConditionalRequestConflict",
    "ContainerBeingDeleted",
    "ContainerDisabled",
    "ContainerNotFound",
    "EntityTooLarge",
    "ExpiredToken",
    "InsufficientAccountPermissions",
    "InternalError",
    "InvalidAccessKeyId",
    "InvalidArgument",
    "InvalidAuthenticationInfo",
    "InvalidBucketName",
    "InvalidObjectState",
    "InvalidRange",
    "InvalidRequest",
    "InvalidResourceName",
    "InvalidSecurity",
    "InvalidToken",
    "KeyBasedAuthenticationNotPermitted",
    "KeyTooLongError",
    "LeaseIdMissing",
    "MethodNotAllowed",
    "NoAuthenticationInformation",
    "NoSuchBucket",
    "NoSuchKey",
    "NotImplemented",
    "OperationAborted",
    "OperationTimedOut",
    "PermanentRedirect",
    "PreconditionFailed",
    "PublicAccessNotPermitted",
    "RequestBodyTooLarge",
    "RequestTimeTooSkewed",
    "RequestTimeout",
    "ResourceNotFound",
    "ServerBusy",
    "ServiceUnavailable",
    "SignatureDoesNotMatch",
    "SlowDown",
    "TemporaryRedirect",
    "UserProjectAccountProblem",
    "UserProjectMissing",
];

/// The code in the body of an error response, when it is one of [`KNOWN`]: the first `<Code>` element's text, without
/// the white space around it. Anything else (no such element, one that does not end, another code) is `None`.
pub(crate) fn code(body: &str) -> Option<&'static str> {
    let (_, rest) = body.split_once("<Code>")?;
    let (text, _) = rest.split_once("</Code>")?;
    let text = text.trim();
    KNOWN.iter().copied().find(|known| *known == text)
}

/// What a 404 with this `code` says does not exist.
pub(crate) fn missing(code: &str) -> Missing {
    match code {
        "NoSuchBucket" | "ContainerNotFound" => Missing::Bucket,
        "NoSuchKey" | "BlobNotFound" => Missing::Object,
        _ => Missing::Neither,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_known_codes_are_sorted_and_distinct() {
        assert!(KNOWN.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn each_provider_writes_its_code() {
        // S3 and MinIO, GCS's XML API, Azure (indented, as Azurite writes it).
        let s3 = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Error><Code>NoSuchBucket</Code><Message>The specified \
                  bucket does not exist</Message><BucketName>b</BucketName></Error>";
        let gcs = "<?xml version='1.0' encoding='UTF-8'?><Error><Code>NoSuchBucket</Code><Message>The specified bucket \
                   does not exist.</Message></Error>";
        let azure = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Error>\n  <Code>\n ContainerNotFound </Code>\n  \
                     <Message>The specified container does not exist.\nRequestId:0</Message>\n</Error>";
        assert_eq!(code(s3), Some("NoSuchBucket"));
        assert_eq!(code(gcs), Some("NoSuchBucket"));
        assert_eq!(code(azure), Some("ContainerNotFound"));
        for known in KNOWN {
            assert_eq!(
                code(&format!("<Error><Code>{known}</Code></Error>")),
                Some(*known)
            );
        }
    }

    #[test]
    fn nothing_else_is_a_code() {
        for body in [
            "",
            "Not Found\n",
            "{\"error\":{\"code\":404,\"message\":\"NoSuchBucket\"}}",
            "<Error><Message>NoSuchBucket</Message></Error>",
            "<Error><Code></Code></Error>",
            "<Error><Code>NoSuchBucket",
            "<Error><Code>nosuchbucket</Code></Error>",
            "<Error><Code>NoSuchBucket FAKE-SECRET</Code></Error>",
            "<Error><Code>FAKE-SECRET</Code></Error>",
            // The first element decides: a code further on is not the error's.
            "<Error><Code>Other</Code><Detail><Code>NoSuchBucket</Code></Detail></Error>",
        ] {
            assert_eq!(code(body), None, "{body:?}");
        }
    }

    #[test]
    fn only_four_codes_say_what_is_missing() {
        let said: Vec<(&str, Missing)> = KNOWN
            .iter()
            .map(|code| (*code, missing(code)))
            .filter(|(_, missing)| *missing != Missing::Neither)
            .collect();
        assert_eq!(
            said,
            [
                ("BlobNotFound", Missing::Object),
                ("ContainerNotFound", Missing::Bucket),
                ("NoSuchBucket", Missing::Bucket),
                ("NoSuchKey", Missing::Object),
            ]
        );
    }
}
