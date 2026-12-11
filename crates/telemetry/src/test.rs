use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::runtime::Handle;

use crate::{
    LogFormat, OtlpProtocol, SignalExport, TelemetryConfig, build_telemetry, resolve_telemetry,
};

fn env_pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn resolves_otel_env_precedence_and_disable_flags() {
    let config = TelemetryConfig {
        log_format: LogFormat::Json,
        service_name: Some("buh-cfg".into()),
        otlp_endpoint: Some("http://otel:4317".into()),
        otlp_protocol: OtlpProtocol::Grpc,
    };

    let from_env = resolve_telemetry(
        &config,
        "buh",
        env_pairs(&[
            ("OTEL_SERVICE_NAME", "buh-env"),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318/"),
            ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
            ("OTEL_LOGS_EXPORTER", "none"),
        ]),
    )
    .unwrap();

    assert_eq!(from_env.service_name, "buh-env");
    assert_eq!(
        from_env.traces,
        Some(SignalExport {
            endpoint: "http://collector:4318/v1/traces".into(),
            protocol: OtlpProtocol::HttpProtobuf,
        })
    );
    assert_eq!(from_env.logs, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_otlp_exports_spans_and_logs_on_shutdown() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let received = Arc::new(Mutex::new(Vec::<(String, usize)>::new()));
    let recorded = Arc::clone(&received);

    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let recorded = Arc::clone(&recorded);

            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];

                let header_end = loop {
                    let Ok(n) = stream.read(&mut chunk).await else {
                        return;
                    };

                    if n == 0 {
                        return;
                    }

                    buffer.extend_from_slice(&chunk[..n]);

                    if let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };

                let headers = String::from_utf8_lossy(&buffer[..header_end]);
                let path = headers
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or_default()
                    .to_owned();
                let content_len = headers
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);

                while buffer.len() < header_end + content_len {
                    let Ok(n) = stream.read(&mut chunk).await else {
                        break;
                    };

                    if n == 0 {
                        break;
                    }

                    buffer.extend_from_slice(&chunk[..n]);
                }

                let body_len = buffer.len().saturating_sub(header_end);
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await;

                recorded.lock().unwrap().push((path, body_len));
            });
        }
    });

    let config = TelemetryConfig {
        otlp_endpoint: Some(format!("http://{address}")),
        otlp_protocol: OtlpProtocol::HttpProtobuf,
        ..TelemetryConfig::default()
    };

    let (subscriber, guard) = build_telemetry(&config, "buh-test", &Handle::current(), []).unwrap();

    tracing::subscriber::with_default(subscriber, || {
        let _span = tracing::info_span!("buh.smoke").entered();
        tracing::info!("smoke log event");
    });

    guard.shutdown();
    server.abort();

    let requests = received.lock().unwrap();
    assert!(
        requests
            .iter()
            .any(|(path, bytes)| path == "/v1/traces" && *bytes > 0),
        "expected /v1/traces export, got {requests:?}"
    );
    assert!(
        requests
            .iter()
            .any(|(path, bytes)| path == "/v1/logs" && *bytes > 0),
        "expected /v1/logs export, got {requests:?}"
    );
}
