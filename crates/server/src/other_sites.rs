//! Requests that another website makes the user's browser send.
//!
//! Any page on the internet can do that to a server on the same computer. It
//! never sees the answer, and what takes a JSON body is not sent at all (the
//! browser asks first and gets no yes here). But STOP and "clear all locks"
//! have no body: a website could end a solve and throw the locks away.
//! Browsers say where a request comes from. A script that uses the API does
//! not, and works as before.
//!
//! A website can also point its own name at this computer (DNS rebinding). The
//! browser then takes GTOpen for a part of that site and lets it read the
//! answers too. The name it asked for is still in `Host`, so only names that
//! cannot be such a site's are served: an IP address, `localhost`, a Microsoft
//! dev tunnel (README, "On your phone"), and those in `GTOPEN_ALLOWED_HOSTS`.

use axum::{
    extract::Request,
    http::{header::HOST, uri::Authority, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};

/// Whether GTOpen answers to this `Host`. `more`: other names, with commas between.
fn ours(host: &str, more: &str) -> bool {
    let Ok(address) = host.parse::<Authority>() else {
        return false;
    };
    let name = address.host().to_ascii_lowercase();
    let bare = name.trim_start_matches('[').trim_end_matches(']');
    bare.parse::<std::net::IpAddr>().is_ok()
        || name == "localhost"
        || name.ends_with(".devtunnels.ms")
        || more
            .split(',')
            .any(|m| m.trim().eq_ignore_ascii_case(&name))
}

pub(crate) async fn refuse(req: Request, next: Next) -> Response {
    // (every browser sends `Host`; a script that leaves it out is no website)
    if let Some(host) = req.headers().get(HOST) {
        let more = std::env::var("GTOPEN_ALLOWED_HOSTS").unwrap_or_default();
        if !host.to_str().is_ok_and(|h| ours(h, &more)) {
            let why = "GTOpen does not answer to this name. If it is yours, put it in \
                       GTOPEN_ALLOWED_HOSTS and start GTOpen again.";
            return (StatusCode::FORBIDDEN, why).into_response();
        }
    }
    let from = req.headers().get("sec-fetch-site");
    if req.method() != Method::GET && from.is_some_and(|v| v == "cross-site") {
        let why = "only GTOpen's own page and programs on your side may do this";
        return (StatusCode::FORBIDDEN, why).into_response();
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{stop_solve, AppState};
    use axum::{body::Body, routing::post, Router};
    use std::sync::Arc;
    use tower::ServiceExt;

    #[test]
    fn only_names_of_our_own_are_served() {
        for host in [
            "localhost",
            "LOCALHOST:3737",
            "127.0.0.1:3737",
            "[::1]:3737",
            "192.168.1.20:3737",
            "abc-3737.euw.devtunnels.ms",
        ] {
            assert!(ours(host, ""), "{host}");
        }
        for host in [
            "",
            "evil.example:3737",
            "localhost.evil.example",
            "127.0.0.1.evil.example",
            "devtunnels.ms.evil.example",
            "evildevtunnels.ms",
        ] {
            assert!(!ours(host, ""), "{host}");
        }
        assert!(ours("my-pc.example:3737", "other, My-PC.example"));
        assert!(!ours("evil.example", "other, my-pc.example"));
    }

    #[tokio::test]
    async fn a_site_that_points_its_name_here_reads_nothing() {
        let app = Router::new()
            .route("/api/status", axum::routing::get(|| async { "read" }))
            .layer(axum::middleware::from_fn(refuse));
        for (host, code) in [
            ("evil.example:3737", StatusCode::FORBIDDEN),
            ("127.0.0.1:3737", StatusCode::OK),
        ] {
            let req = Request::builder().uri("/api/status").header(HOST, host);
            let res = app.clone().oneshot(req.body(Body::empty()).unwrap());
            assert_eq!(res.await.unwrap().status(), code, "{host}");
        }
    }

    #[tokio::test]
    async fn another_website_cannot_stop_a_solve() {
        let app = Router::new()
            .route("/api/stop", post(stop_solve).get(|| async { "read" }))
            .layer(axum::middleware::from_fn(refuse))
            .with_state(Arc::new(AppState::default()));
        let ask = |method: Method, from: Option<&'static str>| {
            let app = app.clone();
            let mut req = Request::builder().method(method).uri("/api/stop");
            if let Some(from) = from {
                req = req.header("sec-fetch-site", from);
            }
            async move {
                let res = app.oneshot(req.body(Body::empty()).unwrap());
                res.await.unwrap().status()
            }
        };
        assert_eq!(
            ask(Method::POST, Some("cross-site")).await,
            StatusCode::FORBIDDEN
        );
        // the page itself, a page of the same computer, an address typed in, a script
        for from in [Some("same-origin"), Some("same-site"), Some("none"), None] {
            assert_eq!(ask(Method::POST, from).await, StatusCode::OK, "{from:?}");
        }
        assert_eq!(
            ask(Method::GET, Some("cross-site")).await,
            StatusCode::OK,
            "a link to GTOpen from somewhere else opens it"
        );
    }
}
