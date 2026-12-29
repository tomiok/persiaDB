//! The health checks (SPEC §12.2 "Health"; ROADMAP 13.0.9, 13.0.19 and 13.0.43): `/livez` and `/readyz`, plain HTTP
//! on the port of the gRPC service.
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
/// `/livez` is 200 when `alive` says so and `/readyz` when `ready` does, and each is 503 otherwise; each is asked
/// only for its own path. Either path with a method other than `GET` or `HEAD` is 405.
pub(crate) fn answer<B: Default>(
    method: &Method,
    path: &str,
    alive: impl FnOnce() -> bool,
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
    } else if (path == LIVEZ && !alive()) || (path == READYZ && !ready()) {
        *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    }
    Some(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(method: &Method, path: &str, alive: bool, ready: bool) -> Option<StatusCode> {
        answer::<()>(method, path, || alive, || ready).map(|response| response.status())
    }

    /// SPEC §12.2 "Health": the whole table.
    #[test]
    fn the_two_paths_answer_by_status_and_no_other_path_is_answered() {
        for method in [Method::GET, Method::HEAD] {
            for (alive, ready) in [(true, true), (true, false), (false, true), (false, false)] {
                let (ok, unavailable) = (StatusCode::OK, StatusCode::SERVICE_UNAVAILABLE);
                let of = |passes: bool| Some(if passes { ok } else { unavailable });
                assert_eq!(status(&method, "/livez", alive, ready), of(alive));
                assert_eq!(status(&method, "/readyz", alive, ready), of(ready));
            }
        }
        for method in [Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS] {
            for path in ["/livez", "/readyz"] {
                let refused = answer::<()>(&method, path, || false, || false).unwrap();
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
            assert_eq!(status(&Method::GET, path, true, true), None, "{path}");
        }
    }

    /// Each check asks its own question and not the other's: `/livez` answers while the database opens, when the
    /// server is not ready. A refused method asks neither.
    #[test]
    fn each_check_asks_only_its_own_question() {
        let alive = answer::<()>(&Method::GET, "/livez", || true, || panic!("asked")).unwrap();
        assert_eq!(alive.status(), StatusCode::OK);
        let ready = answer::<()>(&Method::GET, "/readyz", || panic!("asked"), || true).unwrap();
        assert_eq!(ready.status(), StatusCode::OK);
        for path in ["/livez", "/readyz"] {
            let asked = || panic!("asked");
            let refused = answer::<()>(&Method::POST, path, asked, asked).unwrap();
            assert_eq!(refused.status(), StatusCode::METHOD_NOT_ALLOWED);
        }
    }
}
