use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{
    model::reference::{yandex_track_id, yandex_valid_track_id},
    providers::{
        ErrorKind, ProviderError,
        catalog::invalid_id,
        transport::{Idempotency, agent, check_cancelled, decode, invalid_response, request_until},
    },
};

use super::{PROVIDER, api_endpoint};

const TITLE: &str = "Использование ИИ";
const FULL: &str = "Трек полностью создан с использованием ИИ";
const PARTIAL: &str = "Трек частично создан с использованием ИИ";

pub(crate) fn confirmed_ai_generation(
    id: &str,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<bool, ProviderError> {
    check_cancelled(cancelled)?;
    if !yandex_valid_track_id(id) {
        return Err(invalid_id(PROVIDER));
    }
    let id = yandex_track_id(id);
    let credits_url = api_endpoint(&format!("/tracks/{id}/credits"));
    let client = agent();
    let response = request_until(
        PROVIDER,
        Some(cancelled),
        Idempotency::Idempotent,
        deadline,
        || {
            let time_left = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            client
                .get(&credits_url)
                .header("Accept-Language", "ru")
                .config()
                .timeout_global(Some(time_left))
                .build()
                .call()
        },
    )?;
    let body: Value = decode(PROVIDER, Ok(response))?;
    check_cancelled(cancelled)?;
    if Instant::now() >= deadline {
        return Err(ProviderError::new(
            ErrorKind::Network,
            crate::tr!("provider.response-timeout"),
        ));
    }
    parse_credits(&body)
}

fn parse_credits(body: &Value) -> Result<bool, ProviderError> {
    let credits = body["result"]["credits"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let mut disclosures = credits
        .iter()
        .filter(|credit| credit["title"].as_str() == Some(TITLE));
    Ok(disclosures.next().is_some_and(|credit| {
        matches!(credit["value"].as_str(), Some(FULL | PARTIAL))
            && disclosures.all(|other| other["value"] == credit["value"])
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn exact_yandex_ai_credits_distinguish_disclosure_from_speculation() {
        let credits = |title, value| json!({"result":{"credits":[{"title":title,"value":value}]}});
        for label in [FULL, PARTIAL] {
            assert!(parse_credits(&credits(TITLE, label)).unwrap());
        }
        for label in [
            "Возможно, трек создан с использованием ИИ",
            "Создан с ИИ",
            "",
        ] {
            assert!(!parse_credits(&credits(TITLE, label)).unwrap());
        }
        assert!(!parse_credits(&credits("Автор", FULL)).unwrap());
        assert!(!parse_credits(&json!({"result":{"credits":[]}})).unwrap());
        assert!(
            !parse_credits(&json!({"result":{"credits":[
                {"title":TITLE,"value":FULL},
                {"title":TITLE,"value":"Возможно, трек создан с использованием ИИ"}
            ]}}))
            .unwrap()
        );
        assert_eq!(
            parse_credits(&json!({"result":{"credits":{}}}))
                .unwrap_err()
                .kind,
            ErrorKind::InvalidResponse
        );
    }
}
