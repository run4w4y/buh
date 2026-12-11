use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use store_core::{StoreError, Versioned};

use crate::client::ConsulClient;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct KvEntry {
    key: String,
    #[serde(default)]
    value: Option<String>,
    modify_index: u64,
}

fn decode_value(key: &str, encoded: &str) -> Result<Vec<u8>, StoreError> {
    BASE64
        .decode(encoded)
        .map_err(|err| StoreError::Backend(format!("invalid base64 value for `{key}`: {err}")))
}

async fn check_status(
    response: reqwest::Response,
    op: &str,
) -> Result<reqwest::Response, StoreError> {
    let status = response.status();

    if status.is_success() {
        return Ok(response);
    }

    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(StoreError::Auth(format!("{op} returned {status}")));
    }

    let body = response.text().await.unwrap_or_default();

    Err(StoreError::Backend(format!(
        "{op} returned {status}: {}",
        body.trim()
    )))
}

pub(crate) async fn read_json<T: DeserializeOwned>(
    client: &ConsulClient,
    key: &str,
) -> Result<Option<Versioned<T>>, StoreError> {
    let path = format!("/v1/kv/{key}");
    let response = client
        .send_with_auth_retry(Method::GET, &path, |req| req)
        .await?;

    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }

    let response = check_status(response, &format!("GET {path}")).await?;
    let entries: Vec<KvEntry> = response
        .json()
        .await
        .map_err(|err| StoreError::Backend(format!("decode Consul KV `{key}`: {err}")))?;

    let Some(entry) = entries.into_iter().next() else {
        return Ok(None);
    };

    let Some(encoded) = entry.value else {
        return Ok(None);
    };

    let bytes = decode_value(key, &encoded)?;
    let value = serde_json::from_slice(&bytes).map_err(|source| StoreError::Json {
        key: key.to_owned(),
        source,
    })?;

    Ok(Some(Versioned {
        value,
        revision: entry.modify_index,
    }))
}

pub(crate) async fn list_prefix_json<T: DeserializeOwned>(
    client: &ConsulClient,
    prefix: &str,
) -> Result<Vec<T>, StoreError> {
    let path = format!("/v1/kv/{prefix}?recurse=true");
    let response = client
        .send_with_auth_retry(Method::GET, &path, |req| req)
        .await?;

    if response.status() == StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }

    let response = check_status(response, &format!("GET {path}")).await?;
    let entries: Vec<KvEntry> = response
        .json()
        .await
        .map_err(|err| StoreError::Backend(format!("decode Consul KV prefix `{prefix}`: {err}")))?;

    let mut items = Vec::with_capacity(entries.len());

    for entry in entries {
        let Some(encoded) = entry.value else {
            continue;
        };

        let bytes = decode_value(&entry.key, &encoded)?;

        if bytes.iter().all(u8::is_ascii_whitespace) {
            continue;
        }

        let parsed = serde_json::from_slice(&bytes).map_err(|source| StoreError::Json {
            key: entry.key,
            source,
        })?;
        items.push(parsed);
    }

    Ok(items)
}

pub(crate) async fn write_json<T: Serialize + ?Sized>(
    client: &ConsulClient,
    key: &str,
    value: &T,
    expected: Option<u64>,
) -> Result<(), StoreError> {
    let payload = serde_json::to_vec(value).map_err(|source| StoreError::Json {
        key: key.to_owned(),
        source,
    })?;
    let path = match expected {
        Some(cas) => format!("/v1/kv/{key}?cas={cas}"),
        None => format!("/v1/kv/{key}"),
    };

    let response = client
        .send_with_auth_retry(Method::PUT, &path, |req| req.body(payload.clone()))
        .await?;
    let response = check_status(response, &format!("PUT {path}")).await?;

    let written: bool = response
        .json()
        .await
        .map_err(|err| StoreError::Backend(format!("decode Consul PUT `{key}`: {err}")))?;

    if !written {
        return Err(StoreError::Conflict(key.to_owned()));
    }

    Ok(())
}

pub(crate) async fn delete_key(client: &ConsulClient, key: &str) -> Result<(), StoreError> {
    let path = format!("/v1/kv/{key}");
    let response = client
        .send_with_auth_retry(Method::DELETE, &path, |req| req)
        .await?;

    let _ = check_status(response, &format!("DELETE {path}")).await?;

    Ok(())
}
