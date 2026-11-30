//! Read-only Google metadata lookup. No generation probes or application model catalog.
use crate::{AiError, CredentialVault, Result};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModel {
    pub id: String,
    pub display_name: String,
    pub launch_stage: Option<String>,
    pub version: Option<String>,
}

pub struct VertexDiscovery {
    vault: CredentialVault,
    client: reqwest::Client,
}

impl VertexDiscovery {
    pub fn new(vault: CredentialVault) -> Result<Self> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .tcp_keepalive(Duration::from_secs(30))
            .pool_idle_timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| AiError::Invalid("Unable to initialize Google metadata client".into()))?;
        Ok(Self { vault, client })
    }

    async fn token(&self, credential_id: &str) -> Result<Zeroizing<String>> {
        self.vault.google_access_token(credential_id, None).await
    }

    async fn get(&self, url: &str, token: &str, query: &[(&str, &str)]) -> Result<Value> {
        let mut target = reqwest::Url::parse(url)
            .map_err(|_| AiError::Invalid("Invalid Google metadata endpoint".into()))?;
        target.query_pairs_mut().extend_pairs(query.iter().copied());
        let mut response = self
            .client
            .get(target)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| AiError::Invalid("Google metadata lookup failed".into()))?;
        if !response.status().is_success() {
            return Err(AiError::Invalid(format!("Google metadata request returned HTTP {}. Check API enablement and service-account permissions.", response.status().as_u16())));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| AiError::Invalid("Google metadata response was interrupted".into()))?
        {
            if chunk.len() > 8 * 1024 * 1024 - bytes.len() {
                return Err(AiError::Invalid(
                    "Google metadata response exceeded its size limit".into(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| AiError::Invalid("Invalid Google metadata response".into()))
    }

    pub async fn list_models(
        &self,
        credential_id: &str,
        location: &str,
    ) -> Result<Vec<DiscoveredModel>> {
        let host = endpoint(location)?;
        let token = self.token(credential_id).await?;
        let url = format!("https://{host}/v1beta1/publishers/google/models");
        let mut page = String::new();
        let mut models = std::collections::BTreeMap::new();
        for _ in 0..50 {
            let value = self
                .get(
                    &url,
                    &token,
                    &[
                        ("pageSize", "100"),
                        ("pageToken", &page),
                        ("listAllVersions", "true"),
                    ],
                )
                .await?;
            let items = value["publisherModels"]
                .as_array()
                .ok_or_else(|| AiError::Invalid("Google did not return a model list".into()))?;
            for item in items {
                if let Some(model) = parse_model(item) {
                    models.insert(model.id.clone(), model);
                }
            }
            let next = value["nextPageToken"].as_str().unwrap_or("");
            if next.is_empty() {
                return Ok(models.into_values().collect());
            }
            if next == page {
                break;
            }
            page = next.to_owned();
        }
        Err(AiError::Invalid(
            "Google model list exceeded its page limit; enter a model ID directly".into(),
        ))
    }
}

fn endpoint(location: &str) -> Result<String> {
    if location.is_empty()
        || location.len() > 63
        || !location
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(AiError::Invalid("Invalid Vertex location".into()));
    }
    Ok(if location == "global" {
        "aiplatform.googleapis.com".into()
    } else {
        format!("{location}-aiplatform.googleapis.com")
    })
}

fn valid_model_id(id: &str) -> bool {
    id.starts_with("gemini-")
        && id.len() <= 200
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'@'))
}

fn parse_model(value: &Value) -> Option<DiscoveredModel> {
    let id = value["name"]
        .as_str()?
        .strip_prefix("publishers/google/models/")?;
    if !valid_model_id(id) {
        return None;
    }
    Some(DiscoveredModel {
        id: id.into(),
        display_name: value["displayName"].as_str().unwrap_or(id).into(),
        launch_stage: value["launchStage"].as_str().map(str::to_owned),
        version: value["versionId"].as_str().map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn metadata_cannot_supply_an_endpoint_or_non_google_model() {
        assert!(endpoint("global").unwrap().starts_with("aiplatform"));
        assert!(endpoint("us-central1").unwrap().starts_with("us-central1-"));
        assert!(endpoint("a/b?token=x").is_err());
        assert!(parse_model(&json!({"name":"publishers/google/models/gemini-99-flash"})).is_some());
        assert!(parse_model(&json!({"name":"publishers/other/models/gemini-99-flash"})).is_none());
        assert!(!valid_model_id("gemini-99/../../anything"));
    }
}

/// Read-only discovery from the credential's accessible OpenAI model inventory.
/// No generation probe, inferred capabilities or application allowlist.
pub async fn list_openai_models(
    vault: &CredentialVault,
    credential_id: &str,
) -> Result<Vec<DiscoveredModel>> {
    let key = vault.load_openai_key(credential_id)?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| AiError::Invalid("Unable to initialize OpenAI metadata client".into()))?;
    let mut response = client
        .get("https://api.openai.com/v1/models")
        .bearer_auth(&*key)
        .send()
        .await
        .map_err(|_| AiError::Invalid("OpenAI model lookup failed".into()))?;
    drop(key);
    if !response.status().is_success() {
        return Err(AiError::Invalid(format!(
            "OpenAI model lookup returned HTTP {}",
            response.status().as_u16()
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| AiError::Invalid("OpenAI model lookup was interrupted".into()))?
    {
        if chunk.len() > 8 * 1024 * 1024 - bytes.len() {
            return Err(AiError::Invalid(
                "OpenAI model inventory exceeded its size limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| AiError::Invalid("Invalid OpenAI model inventory".into()))?;
    parse_openai_models(&value)
}
fn parse_openai_models(value: &Value) -> Result<Vec<DiscoveredModel>> {
    let data = value["data"]
        .as_array()
        .ok_or_else(|| AiError::Invalid("Invalid OpenAI model inventory".into()))?;
    let mut models = std::collections::BTreeMap::new();
    for model in data {
        if let Some(id) = model["id"]
            .as_str()
            .filter(|id| crate::execution::valid_provider_model_id(crate::AiProvider::Openai, id))
        {
            models.insert(
                id.to_owned(),
                DiscoveredModel {
                    id: id.into(),
                    display_name: id.into(),
                    launch_stage: None,
                    version: None,
                },
            );
        }
    }
    Ok(models.into_values().collect())
}
#[cfg(test)]
mod openai_discovery_tests {
    use super::*;
    #[test]
    fn inventory_is_not_a_gpt_allowlist_and_cannot_supply_an_endpoint() {
        let models=parse_openai_models(&serde_json::json!({"data":[{"id":"future-model"},{"id":"gpt-transcribe"},{"id":"ft:gpt-4.1-2025-04-14:org:suffix:id"},{"id":"https://evil.invalid"},{"id":"future-model"}]})).unwrap();
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec![
                "ft:gpt-4.1-2025-04-14:org:suffix:id",
                "future-model",
                "gpt-transcribe"
            ]
        );
        assert!(parse_openai_models(&serde_json::json!({"error":{"message":"secret"}})).is_err());
    }
}
