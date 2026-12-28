//! The health checks (SPEC §12.2 "Health"; ROADMAP 13.0.9 and 13.0.19): `/livez` and `/readyz`, plain HTTP on the
//! port of the gRPC service.
//!
//! No router and no other listener: the request-id service, which sees every request of every connection, answers
//! the two paths itself, before the gRPC service and before the limit on calls, so a server at that limit still
//! answers its probes. An answer has a status and no body.

use tonic::codegen::http::header::ALLOW;
use tonic::codegen::http::{HeaderValue, Method, Response, StatusCode};

/// The path that answers whether the process is alive.
pub(crate) const LIVEZ: &str = "/livez";

/// The path that answers whether the server serves calls.
pub(crate) const READYZ: &str = "/readyz";

/// The answer to a health check, or `None` for any other path, which is the gRPC service's to answer.
///
/// `/livez` is 200 whenever it is answered. `/readyz` is 200 when `ready` says so and 503 otherwise; `ready` is
/// asked only for that path. Either path with a method other than `GET` or `HEAD` is 405.
pub(crate) fn answer<B: Default>(
    method: &Method,
    path: &str,
    ready: impl FnOnce() -> bool,
) -> Option<Response<B>> {
    if path != LIVEZ && path != READYZ {
        return None;
    }
    let mut response = Response::new(B::default());
    if method != Method::GET && method != Method::HEAD {
        *response.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
        response
            .headers_mut()
            .insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
    } else if path == READYZ && !ready() {
        *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    }
    Some(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(method: &Method, path: &str, ready: bool) -> Option<StatusCode> {
        answer::<()>(method, path, || ready).map(|response| response.status())
    }

    /// SPEC §12.2 "Health": the whole table.
    #[test]
    fn the_two_paths_answer_by_status_and_no_other_path_is_answered() {
        for method in [Method::GET, Method::HEAD] {
            for ready in [true, false] {
                assert_eq!(status(&method, "/livez", ready), Some(StatusCode::OK));
            }
            assert_eq!(status(&method, "/readyz", true), Some(StatusCode::OK));
            assert_eq!(
                status(&method, "/readyz", false),
                Some(StatusCode::SERVICE_UNAVAILABLE)
            );
        }
        for method in [Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS] {
            for path in ["/livez", "/readyz"] {
                let refused = answer::<()>(&method, path, || true).unwrap();
                assert_eq!(
                    refused.status(),
                    StatusCode::METHOD_NOT_ALLOWED,
                    "{method} {path}"
                );
                assert_eq!(refused.headers().get(ALLOW).unwrap(), "GET, HEAD");
            }
        }
        for path in [
            "/",
            "",
            "/livez/",
            "/readyz/",
            "/LIVEZ",
            "/healthz",
            "/livez2",
            "livez",
            "/persia.v1.PersiaService/Stats",
        ] {
            assert_eq!(status(&Method::GET, path, true), None, "{path}");
        }
    }

    /// `/livez` never asks whether the server is ready: it answers while the database opens or is poisoned.
    #[test]
    fn liveness_does_not_ask_for_readiness() {
        let alive = answer::<()>(&Method::GET, "/livez", || panic!("asked")).unwrap();
        assert_eq!(alive.status(), StatusCode::OK);
        let refused = answer::<()>(&Method::POST, "/readyz", || panic!("asked")).unwrap();
        assert_eq!(refused.status(), StatusCode::METHOD_NOT_ALLOWED);
    }
}
