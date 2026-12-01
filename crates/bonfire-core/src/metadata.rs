//! Online metadata beyond the Ludusavi manifest, cached in the database:
//! ProtonDB ratings (how well a Windows game runs on Linux).

use std::time::Duration;

use serde_json::{Value, json};

use crate::engine::Bonfire;

const WEEK: i64 = 7 * 24 * 3600;

fn fresh(fetched_at: &str, max_age: i64) -> bool {
    crate::util::parse_iso(fetched_at).is_some_and(|t| (time::OffsetDateTime::now_utc() - t).whole_seconds() < max_age)
}

/// ProtonDB's summary for a Steam app (`tier`, `score`, `total` reports...), cached a week.
/// `None` when offline or unknown; a miss is cached too, so it is not asked again.
pub async fn protondb(engine: &Bonfire, app_id: u64) -> Option<Value> {
    let key = format!("protondb:{app_id}");
    if let Ok(Some((v, at))) = engine.db.meta_cache(&key)
        && fresh(&at, WEEK)
    {
        return (!v.is_null()).then_some(v);
    }
    let client = reqwest::Client::builder()
        .user_agent(concat!("bonfire/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    let url = format!("https://www.protondb.com/api/v1/reports/summaries/{app_id}.json");
    let v = match client.get(url).send().await {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.ok().map(|v| {
            json!({
                "tier": v.get("tier"),
                "trending_tier": v.get("trendingTier"),
                "best_tier": v.get("bestReportedTier"),
                "score": v.get("score"),
                "confidence": v.get("confidence"),
                "total": v.get("total"),
            })
        }),
        Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => None,
        _ => return None, // offline: don't cache
    };
    let _ = engine.db.set_meta_cache(&key, v.as_ref().unwrap_or(&Value::Null));
    v
}
