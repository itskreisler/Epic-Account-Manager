use crate::error::{Error, Result};
use crate::model::{CachedStwAsset, StwMission, StwMissions};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::time::Duration;
use ureq::{Body, ResponseExt, http::Response};

const API_URL: &str = "https://stw-daily.vercel.app/api/v7/online";
const ASSET_HOST_PREFIX: &str = "https://stw-daily.vercel.app/";
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TOTAL_IMAGE_BYTES: u64 = 12 * 1024 * 1024;
const MAX_MISSIONS: usize = 32;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiMission {
    power_level: u32,
    vbucks: u32,
    zone: String,
    biome: String,
    name: String,
    asset_id: String,
}

#[derive(Debug, Deserialize)]
struct ImageVariants {
    white: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiIcons {
    vbucks: ImageVariants,
    power_level: ImageVariants,
}

#[derive(Debug, Deserialize)]
struct ApiAssets {
    missions: BTreeMap<String, ImageVariants>,
    icons: ApiIcons,
}

#[derive(Debug, Deserialize)]
struct ApiResponse {
    #[serde(rename = "totalVbucks")]
    total_vbucks: u32,
    missions: Vec<ApiMission>,
    assets: ApiAssets,
}

fn request_error(error: impl std::fmt::Display) -> Error {
    Error::app_detail(
        "stw_fetch_failed",
        "Could not refresh Save the World missions.",
        error.to_string(),
    )
}

fn read_limited(body: Body, max_bytes: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    body.into_reader()
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(request_error)?;
    if bytes.len() as u64 > max_bytes {
        return Err(Error::app(
            "stw_response_too_large",
            "The Save the World response exceeded its size limit.",
        ));
    }
    Ok(bytes)
}

fn ensure_api_host(response: &Response<Body>) -> Result<()> {
    if response.get_uri().host() != Some("stw-daily.vercel.app") {
        return Err(Error::app(
            "stw_invalid_response",
            "The mission API redirected to an unexpected host.",
        ));
    }
    Ok(())
}

fn reusable_cached_asset<'a>(
    source_url: &str,
    previous: &'a BTreeMap<String, CachedStwAsset>,
    key: &str,
) -> Option<&'a CachedStwAsset> {
    previous.get(key).filter(|asset| {
        asset.source_url == source_url && asset.data_url.starts_with("data:image/png;base64,")
    })
}

fn cached_asset(
    agent: &ureq::Agent,
    source_url: &str,
    previous: &BTreeMap<String, CachedStwAsset>,
    key: &str,
    total_image_bytes: &mut u64,
) -> Result<CachedStwAsset> {
    if !source_url.starts_with(ASSET_HOST_PREFIX) {
        return Err(Error::app(
            "stw_invalid_response",
            "The mission API returned an untrusted image URL.",
        ));
    }
    if let Some(cached) = reusable_cached_asset(source_url, previous, key) {
        return Ok(cached.clone());
    }

    let response = agent.get(source_url).call().map_err(request_error)?;
    ensure_api_host(&response)?;
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !content_type.starts_with("image/png") {
        return Err(Error::app(
            "stw_invalid_response",
            "The mission API returned an unsupported image format.",
        ));
    }
    let bytes = read_limited(response.into_body(), MAX_IMAGE_BYTES)?;
    *total_image_bytes += bytes.len() as u64;
    if *total_image_bytes > MAX_TOTAL_IMAGE_BYTES {
        return Err(Error::app(
            "stw_response_too_large",
            "Mission images exceeded their combined size limit.",
        ));
    }

    Ok(CachedStwAsset {
        source_url: source_url.to_string(),
        data_url: format!("data:image/png;base64,{}", STANDARD.encode(bytes)),
    })
}

fn sort_missions(missions: &mut [StwMission]) {
    missions.sort_by_key(|mission| mission.power_level);
}

fn collect_missions(missions: Vec<ApiMission>) -> Vec<StwMission> {
    let mut missions: Vec<StwMission> = missions
        .into_iter()
        .map(|mission| StwMission {
            power_level: mission.power_level,
            vbucks: mission.vbucks,
            zone: mission.zone,
            biome: mission.biome,
            name: mission.name,
            asset_id: mission.asset_id,
        })
        .collect();
    sort_missions(&mut missions);
    missions
}

pub fn fetch_missions(locale: &str, previous: Option<&StwMissions>) -> Result<StwMissions> {
    let api_locale = match locale {
        "en" => "en",
        "es" => "es",
        "pl" => "en",
        _ => {
            return Err(Error::app(
                "stw_locale_invalid",
                "Unsupported Save the World language.",
            ));
        }
    };
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let response = agent
        .get(&format!("{API_URL}/{api_locale}.json"))
        .call()
        .map_err(request_error)?;
    ensure_api_host(&response)?;
    let payload: ApiResponse =
        serde_json::from_slice(&read_limited(response.into_body(), MAX_RESPONSE_BYTES)?)
            .map_err(request_error)?;
    if payload.missions.len() > MAX_MISSIONS {
        return Err(Error::app(
            "stw_invalid_response",
            "The mission API returned too many missions.",
        ));
    }

    let missions = collect_missions(payload.missions);

    let mut required_assets = BTreeMap::new();
    required_assets.insert("icons.vbucks".to_string(), payload.assets.icons.vbucks.white);
    required_assets.insert(
        "icons.powerLevel".to_string(),
        payload.assets.icons.power_level.white,
    );
    for mission in &missions {
        let image = payload
            .assets
            .missions
            .get(&mission.asset_id)
            .ok_or_else(|| {
                Error::app(
                    "stw_invalid_response",
                    "The mission API did not include an image for a mission.",
                )
            })?;
        required_assets.insert(format!("missions.{}", mission.asset_id), image.white.clone());
    }

    let previous_assets = previous.map(|cached| &cached.assets);
    let empty_assets = BTreeMap::new();
    let previous_assets = previous_assets.unwrap_or(&empty_assets);
    let mut total_image_bytes = 0;
    let assets = required_assets
        .iter()
        .map(|(key, url)| {
            cached_asset(&agent, url, previous_assets, key, &mut total_image_bytes)
                .map(|asset| (key.clone(), asset))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;

    Ok(StwMissions {
        total_vbucks: payload.total_vbucks,
        missions,
        assets,
        updated_at: chrono::Utc::now().to_rfc3339(),
        locale: locale.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_missions_by_power_level() {
        let payload = br#"{
          "totalVbucks": 50,
          "missions": [
            {"powerLevel": 40, "vbucks": 30, "zone": "Canny Valley", "biome": "Desert", "name": "Ride the Lightning", "assetId": "ride-the-lightning"},
            {"powerLevel": 9, "vbucks": 20, "zone": "Stonewood", "biome": "Suburbs", "name": "Fight the Storm", "assetId": "fight-the-storm"}
          ],
          "assets": {
            "missions": {
              "ride-the-lightning": {"white": "https://stw-daily.vercel.app/stw/white/Ride.png"},
              "fight-the-storm": {"white": "https://stw-daily.vercel.app/stw/white/Fight.png"}
            },
            "icons": {
              "vbucks": {"white": "https://stw-daily.vercel.app/stw/white/V_Bucks.png"},
              "powerLevel": {"white": "https://stw-daily.vercel.app/stw/white/bolt.png"}
            }
          }
        }"#;
        let response: ApiResponse = serde_json::from_slice(payload).unwrap();
        let missions = collect_missions(response.missions);
        assert_eq!(
            missions
                .iter()
                .map(|mission| mission.power_level)
                .collect::<Vec<_>>(),
            [9, 40]
        );
    }

    #[test]
    fn a_day_without_missions_is_a_valid_answer() {
        // What the service answers when no daily mission carries V-Bucks: `assets.icons` is always
        // sent, `assets.missions` is empty, and the unknown `reason` field documents why.
        let payload = br#"{
          "totalVbucks": 0,
          "missions": [],
          "assets": {
            "missions": {},
            "icons": {
              "vbucks": {"white": "https://stw-daily.vercel.app/stw/white/V_Bucks.png"},
              "powerLevel": {"white": "https://stw-daily.vercel.app/stw/white/bolt.png"}
            }
          },
          "reason": "error"
        }"#;
        let response: ApiResponse = serde_json::from_slice(payload).unwrap();
        assert_eq!(response.total_vbucks, 0);
        assert!(collect_missions(response.missions).is_empty());
        assert!(response.assets.missions.is_empty());
        assert!(response.assets.icons.vbucks.white.starts_with(ASSET_HOST_PREFIX));
        assert!(
            response
                .assets
                .icons
                .power_level
                .white
                .starts_with(ASSET_HOST_PREFIX)
        );
    }

    #[test]
    fn reuses_an_image_only_when_its_url_and_data_url_are_valid() {
        let cached = CachedStwAsset {
            source_url: "https://stw-daily.vercel.app/stw/dark/fight.png".to_string(),
            data_url: "data:image/png;base64,aGVsbG8=".to_string(),
        };
        let mut previous = BTreeMap::new();
        previous.insert("missions.fight".to_string(), cached.clone());

        assert_eq!(
            reusable_cached_asset(&cached.source_url, &previous, "missions.fight")
                .map(|asset| asset.data_url.as_str()),
            Some(cached.data_url.as_str())
        );
        assert!(
            reusable_cached_asset(
                "https://stw-daily.vercel.app/stw/dark/new.png",
                &previous,
                "missions.fight"
            )
            .is_none()
        );
        previous.get_mut("missions.fight").unwrap().data_url =
            "https://example.com/image.png".to_string();
        assert!(reusable_cached_asset(&cached.source_url, &previous, "missions.fight").is_none());
    }

    #[test]
    fn rejects_unsupported_locale_before_network_access() {
        let error = fetch_missions("fr", None).unwrap_err();
        assert_eq!(error.code(), "stw_locale_invalid");
    }
}
