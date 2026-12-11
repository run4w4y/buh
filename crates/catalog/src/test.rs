use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use domain::{CatalogSourceKind, CatalogSourceSpec, FeedFormat, GeoTag, GeoTagKind};
use reqwest::Client;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::{CatalogClient, CatalogError, FetchCondition, FetchOutcome, GitHubCatalog};

#[tokio::test]
async fn github_catalog_indexes_metacubex_with_geo_alias_and_fetches_text() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.expect("read");
            let req = String::from_utf8_lossy(&buf[..n]);

            let (status, content_type, body) = if req.starts_with("GET /repos/") {
                (
                    "200 OK",
                    "application/json",
                    r#"{"tree":[{"path":"geo/geosite/youtube.list","type":"blob"},{"path":"geo/geoip/ru.yaml","type":"blob"}]}"#,
                )
            } else {
                ("200 OK", "text/plain", "+.youtube.com\nyoutu.be\n")
            };

            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.expect("write");
        }
    });

    let base = format!("http://{addr}");
    let http = Client::new();
    let github = GitHubCatalog::builder()
        .client(http.clone())
        .api_base(base.clone())
        .raw_base(base)
        .build();
    let source = CatalogSourceSpec::builder()
        .id("metacubex-geo")
        .name("MetaCubeX")
        .kind(CatalogSourceKind::Metacubex)
        .repo("MetaCubeX/meta-rules-dat")
        .branch("meta")
        .path_prefix("geo")
        .build();
    let catalog =
        CatalogClient::with_github(github, http, vec![source]).with_allow_insecure_http(true);

    let entries = catalog
        .search_entries(None, Some("youtube"), 10)
        .await
        .expect("search entries");

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].slug, "geosite-youtube");
    assert_eq!(entries[0].format, FeedFormat::PlainList);
    assert_eq!(
        entries[0].geo_alias,
        Some(GeoTag {
            kind: GeoTagKind::Geosite,
            tag: "youtube".to_owned(),
        })
    );

    let body = catalog
        .fetch_text(&entries[0].url)
        .await
        .expect("fetch text");
    assert!(body.contains("+.youtube.com"));

    server.await.expect("server done");
}

#[tokio::test]
async fn conditional_fetch_honors_etag_304_retries_503_and_does_not_retry_404() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let flaky_hits = Arc::new(AtomicUsize::new(0));
    let missing_hits = Arc::new(AtomicUsize::new(0));

    let flaky_hits_srv = Arc::clone(&flaky_hits);
    let missing_hits_srv = Arc::clone(&missing_hits);

    let server = tokio::spawn(async move {
        for _ in 0..5 {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.expect("read");
            let req = String::from_utf8_lossy(&buf[..n]);

            let response = if req.starts_with("GET /etag ") {
                if req.to_ascii_lowercase().contains("if-none-match: \"v1\"") {
                    "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_owned()
                } else {
                    let body = "+.example.com\n";
                    format!(
                        "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                }
            } else if req.starts_with("GET /flaky ") {
                let attempt = flaky_hits_srv.fetch_add(1, Ordering::SeqCst);

                if attempt == 0 {
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy"
                        .to_owned()
                } else {
                    let body = "+.recovered.example\n";
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                }
            } else {
                missing_hits_srv.fetch_add(1, Ordering::SeqCst);
                "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found"
                    .to_owned()
            };

            stream.write_all(response.as_bytes()).await.expect("write");
        }
    });

    let catalog = CatalogClient::new(None).with_allow_insecure_http(true);
    let base = format!("http://{addr}");

    let first = catalog
        .fetch_text_conditional(&format!("{base}/etag"), FetchCondition::default())
        .await
        .expect("initial fetch");
    let FetchOutcome::Modified { body, etag, .. } = first else {
        panic!("expected Modified");
    };
    assert!(body.contains("example.com"));
    assert_eq!(etag.as_deref(), Some("\"v1\""));

    let second = catalog
        .fetch_text_conditional(
            &format!("{base}/etag"),
            FetchCondition {
                etag: etag.as_deref(),
                last_modified: None,
            },
        )
        .await
        .expect("304 fetch");
    assert!(matches!(second, FetchOutcome::NotModified { .. }));

    let recovered = catalog
        .fetch_text(&format!("{base}/flaky"))
        .await
        .expect("flaky recovered");
    assert!(recovered.contains("recovered.example"));
    assert_eq!(flaky_hits.load(Ordering::SeqCst), 2);

    let err = catalog
        .fetch_text(&format!("{base}/missing"))
        .await
        .expect_err("404 must error");
    assert!(matches!(err, CatalogError::Http { status: 404, .. }));
    assert_eq!(missing_hits.load(Ordering::SeqCst), 1);

    server.await.expect("server done");
}

#[tokio::test]
async fn github_catalog_coalesces_concurrent_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&hits);

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).await.expect("read");
        hits_srv.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(50)).await;

        let body = r#"{"tree":[{"path":"geo/geosite/openai.list","type":"blob"}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.expect("write");
    });

    let base = format!("http://{addr}");
    let github = Arc::new(
        GitHubCatalog::builder()
            .client(Client::new())
            .api_base(base.clone())
            .raw_base(base)
            .build(),
    );
    let source = CatalogSourceSpec::builder()
        .id("metacubex-geo")
        .name("MetaCubeX")
        .kind(CatalogSourceKind::Metacubex)
        .repo("MetaCubeX/meta-rules-dat")
        .branch("meta")
        .path_prefix("geo")
        .build();

    let (a, b, c) = tokio::join!(
        github.list_entries(&source),
        github.list_entries(&source),
        github.list_entries(&source),
    );

    assert_eq!(a.expect("a").len(), 1);
    assert_eq!(b.expect("b").len(), 1);
    assert_eq!(c.expect("c").len(), 1);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    server.await.expect("server done");
}
