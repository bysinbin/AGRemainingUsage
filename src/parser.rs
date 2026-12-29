use crate::model::{
    BucketRemaining, CreditsInfo, DataSource, FetchErrorKind, ModelGroup, QuotaBucket,
    UsageSnapshot,
};
use chrono::{DateTime, Datelike, Duration, Utc};
use serde_json::{Map, Value};

/// Classify non-JSON or failing CLI output into a structured error kind.
pub fn classify_cli_error(
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    installed_version: Option<String>,
) -> FetchErrorKind {
    let combined = format!("{stderr}\n{stdout}");
    let lower = combined.to_ascii_lowercase();
    let trimmed = combined.trim().to_string();

    if lower.contains("unexpected argument \"usage\"")
        || lower.contains("unexpected argument 'usage'")
        || lower.contains("unknown command \"usage\"")
        || lower.contains("unknown subcommand")
    {
        return FetchErrorKind::CliOutdated {
            installed_version,
            details: trimmed,
        };
    }

    if lower.contains("gemini_api_key")
        || lower.contains("api key")
        || lower.contains("aistudio.google.com/usage")
        || lower.contains("not available when you sign in with a gemini api key")
    {
        return FetchErrorKind::ApiKeyUnsupported { details: trimmed };
    }

    if lower.contains("please sign in")
        || lower.contains("authentication required")
        || lower.contains("not authenticated")
        || lower.contains("not signed in")
        || lower.contains("login required")
        || lower.contains("unauthenticated")
    {
        return FetchErrorKind::NotAuthenticated { details: trimmed };
    }

    FetchErrorKind::CommandFailed {
        exit_code,
        details: if trimmed.is_empty() {
            "Boş çıktı döndü.".to_string()
        } else {
            trimmed
        },
    }
}

/// Parse raw JSON text returned by `agy usage --json` (or mock file) into a `UsageSnapshot`.
pub fn parse_usage_json(
    raw: &str,
    source: DataSource,
    now: DateTime<Utc>,
) -> Result<UsageSnapshot, FetchErrorKind> {
    let trimmed = raw.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err(FetchErrorKind::ParseFailed {
            details: "Boş JSON yanıtı.".to_string(),
        });
    }

    let value: Value = serde_json::from_str(trimmed).map_err(|e| FetchErrorKind::ParseFailed {
        details: format!("Geçersiz JSON: {e}"),
    })?;

    // Check top-level CLI error envelopes.
    if let Some(status) = value.get("status").and_then(Value::as_str)
        && status.eq_ignore_ascii_case("ERROR")
    {
        let err_msg = value
            .get("error")
            .and_then(Value::as_str)
            .or_else(|| value.get("response").and_then(Value::as_str))
            .unwrap_or("CLI ERROR döndürdü");
        return Err(classify_cli_error("", err_msg, None, None));
    }

    if let Some(err_str) = value.get("error").and_then(Value::as_str)
        && !err_str.is_empty()
        && value.get("command").is_none()
        && value.get("groups").is_none()
        && value.get("quota").is_none()
    {
        return Err(classify_cli_error("", err_str, None, None));
    }

    // Locate the payload object containing `groups` or `quota`.
    let data_obj = value
        .pointer("/command/data")
        .and_then(Value::as_object)
        .or_else(|| value.get("data").and_then(Value::as_object))
        .or_else(|| value.as_object());

    let root_obj = value.as_object();

    let plan_tier = extract_string(data_obj, &["plan_tier", "planTier", "plan", "tier"])
        .or_else(|| extract_string(root_obj, &["plan_tier", "planTier", "plan", "tier"]));
    let email = extract_string(data_obj, &["email"])
        .or_else(|| extract_string(root_obj, &["email"]));
    let credits = extract_credits(data_obj).or_else(|| extract_credits(root_obj));

    let mut groups = Vec::new();

    if let Some(groups_val) = data_obj
        .and_then(|o| o.get("groups"))
        .or_else(|| root_obj.and_then(|o| o.get("groups")))
        .and_then(Value::as_array)
    {
        for g in groups_val {
            if let Some(group) = parse_group(g, now) {
                groups.push(group);
            }
        }
    } else if let Some(quota_map) = data_obj
        .and_then(|o| o.get("quota"))
        .or_else(|| root_obj.and_then(|o| o.get("quota")))
        .and_then(Value::as_object)
    {
        groups = parse_statusline_quota_map(quota_map, now);
    } else {
        return Err(FetchErrorKind::ParseFailed {
            details: "JSON içinde 'groups' veya 'quota' alanı bulunamadı.".to_string(),
        });
    }

    let pretty_raw = serde_json::to_string_pretty(&value).ok().or_else(|| Some(trimmed.to_string()));

    Ok(UsageSnapshot {
        fetched_at: now,
        source,
        plan_tier,
        email,
        credits,
        groups,
        raw_json: pretty_raw,
    })
}

fn parse_group(val: &Value, now: DateTime<Utc>) -> Option<ModelGroup> {
    let obj = val.as_object()?;
    let name = extract_string(Some(obj), &["name", "title", "label", "id"])
        .unwrap_or_else(|| "Modeller".to_string());
    let subtitle = extract_string(
        Some(obj),
        &["description", "message", "subtitle", "info", "summary"],
    );

    let mut buckets = Vec::new();
    if let Some(arr) = obj.get("buckets").and_then(Value::as_array) {
        for b in arr {
            if let Some(bucket) = parse_bucket(b, None, now) {
                buckets.push(bucket);
            }
        }
    }

    // Keep informational-only groups even when `buckets` is empty.
    if buckets.is_empty() && subtitle.is_none() {
        return Some(ModelGroup {
            name,
            subtitle: Some("Bu grup için ölçülebilir kota verisi yok.".to_string()),
            buckets,
        });
    }

    Some(ModelGroup {
        name,
        subtitle,
        buckets,
    })
}

fn parse_statusline_quota_map(map: &Map<String, Value>, now: DateTime<Utc>) -> Vec<ModelGroup> {
    let mut gemini = Vec::new();
    let mut third_party = Vec::new();
    let mut other = Vec::new();

    for (id, val) in map {
        if let Some(bucket) = parse_bucket(val, Some(id), now) {
            let lower = id.to_ascii_lowercase();
            if lower.starts_with("gemini") {
                gemini.push(bucket);
            } else if lower.starts_with("3p")
                || lower.starts_with("claude")
                || lower.starts_with("gpt")
            {
                third_party.push(bucket);
            } else {
                other.push(bucket);
            }
        }
    }

    let sort_buckets = |v: &mut Vec<QuotaBucket>| {
        v.sort_by_key(|b| match b.window.as_deref() {
            Some("5h") => 0,
            Some("daily") => 1,
            Some("weekly") => 2,
            _ => 3,
        });
    };
    sort_buckets(&mut gemini);
    sort_buckets(&mut third_party);
    sort_buckets(&mut other);

    let mut groups = Vec::new();
    if !gemini.is_empty() {
        groups.push(ModelGroup {
            name: "Gemini Models".to_string(),
            subtitle: None,
            buckets: gemini,
        });
    }
    if !third_party.is_empty() {
        groups.push(ModelGroup {
            name: "Claude & GPT Models".to_string(),
            subtitle: None,
            buckets: third_party,
        });
    }
    if !other.is_empty() {
        groups.push(ModelGroup {
            name: "Diğer Modeller".to_string(),
            subtitle: None,
            buckets: other,
        });
    }
    groups
}

fn parse_bucket(val: &Value, id_fallback: Option<&str>, now: DateTime<Utc>) -> Option<QuotaBucket> {
    let obj = val.as_object()?;
    let id = extract_string(Some(obj), &["id", "name", "bucket_id"])
        .or_else(|| id_fallback.map(ToOwned::to_owned))
        .unwrap_or_else(|| "quota".to_string());

    let window = extract_string(Some(obj), &["window", "period"]).or_else(|| infer_window(&id));
    let explicit_label = extract_string(Some(obj), &["label", "display_name"]);
    let label = explicit_label
        .map(|l| localize_window_label(&l))
        .or_else(|| window.as_deref().map(localize_window_label))
        .unwrap_or_else(|| id.clone());

    let remaining = parse_remaining(obj);
    let reset_time = parse_reset_time(obj, now);
    let disabled = obj
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    Some(QuotaBucket {
        id,
        label,
        window,
        remaining,
        reset_time,
        disabled,
    })
}

fn parse_remaining(obj: &Map<String, Value>) -> BucketRemaining {
    if let Some(f) = obj
        .get("remaining_fraction")
        .or_else(|| obj.get("remainingFraction"))
        .and_then(Value::as_f64)
        && f.is_finite()
    {
        let normalized = if f > 1.0 && f <= 100.0 {
            f / 100.0
        } else {
            f
        };
        return BucketRemaining::Fraction(normalized.clamp(0.0, 1.0));
    }

    if let Some(rem) = obj
        .get("remaining_amount")
        .or_else(|| obj.get("remainingAmount"))
        .and_then(Value::as_f64)
        && rem.is_finite()
    {
        let limit = obj
            .get("limit")
            .or_else(|| obj.get("total_amount"))
            .or_else(|| obj.get("max_amount"))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0);
        let unit = extract_string(Some(obj), &["unit", "amount_unit"]);
        return BucketRemaining::Count {
            remaining: rem.max(0.0),
            limit,
            unit,
        };
    }

    BucketRemaining::Unavailable
}

fn parse_reset_time(obj: &Map<String, Value>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if let Some(raw) = obj
        .get("reset_time")
        .or_else(|| obj.get("resetTime"))
        .and_then(Value::as_str)
        && !raw.trim().is_empty()
        && let Ok(parsed) = DateTime::parse_from_rfc3339(raw.trim())
    {
        let utc = parsed.with_timezone(&Utc);
        // Untouched 100% buckets can report the Unix epoch placeholder (1970-01-01T00:00:00Z).
        if utc.year() > 1971 {
            return Some(utc);
        }
        return None;
    }

    if let Some(secs) = obj
        .get("reset_in_seconds")
        .or_else(|| obj.get("resetInSeconds"))
        .and_then(Value::as_i64)
        && secs > 0
    {
        return Some(now + Duration::seconds(secs));
    }

    None
}

fn infer_window(id: &str) -> Option<String> {
    let lower = id.to_ascii_lowercase();
    if lower.ends_with("5h") || lower.contains("-5h") || lower.contains("_5h") {
        Some("5h".to_string())
    } else if lower.ends_with("weekly") || lower.contains("week") || lower.ends_with("7d") {
        Some("weekly".to_string())
    } else if lower.ends_with("daily") || lower.contains("day") || lower.ends_with("1d") {
        Some("daily".to_string())
    } else {
        None
    }
}

fn localize_window_label(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "5h" | "5 hour" | "5-hour" | "five_hour" | "5hour" => "5 Saatlik".to_string(),
        "weekly" | "week" | "7d" | "7 day" => "Haftalık".to_string(),
        "daily" | "day" | "1d" | "24h" => "Günlük".to_string(),
        _ => raw.to_string(),
    }
}

fn extract_credits(obj: Option<&Map<String, Value>>) -> Option<CreditsInfo> {
    let obj = obj?;
    let val = obj
        .get("credits")
        .or_else(|| obj.get("ai_credits"))
        .or_else(|| obj.get("model_credits"))?;

    if let Some(num) = val.as_f64() {
        return Some(CreditsInfo {
            available: Some(num),
            overages_enabled: None,
            label: None,
        });
    }

    let cobj = val.as_object()?;
    let available = cobj
        .get("available")
        .or_else(|| cobj.get("balance"))
        .or_else(|| cobj.get("remaining"))
        .or_else(|| cobj.get("amount"))
        .and_then(Value::as_f64);
    let overages_enabled = cobj
        .get("overages_enabled")
        .or_else(|| cobj.get("overagesEnabled"))
        .or_else(|| cobj.get("enabled"))
        .or_else(|| cobj.get("use_g1_credits"))
        .and_then(Value::as_bool);
    let label = extract_string(Some(cobj), &["label", "name", "status"]);

    if available.is_some() || overages_enabled.is_some() || label.is_some() {
        Some(CreditsInfo {
            available,
            overages_enabled,
            label,
        })
    } else {
        None
    }
}

fn extract_string(obj: Option<&Map<String, Value>>, keys: &[&str]) -> Option<String> {
    let obj = obj?;
    for k in keys {
        if let Some(s) = obj.get(*k).and_then(Value::as_str) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-29T18:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn parses_official_command_envelope_with_credits_and_plan() {
        let json = r#"{
            "conversation_id": "",
            "status": "SUCCESS",
            "duration_seconds": 0,
            "num_turns": 0,
            "command": {
                "name": "usage",
                "data": {
                    "plan_tier": "Google AI Pro",
                    "email": "dev@example.com",
                    "credits": { "available": 1250, "overages_enabled": true },
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                {
                                    "id": "gemini-5h",
                                    "window": "5h",
                                    "remaining_fraction": 0.43,
                                    "reset_time": "2026-12-29T21:30:00Z"
                                },
                                {
                                    "id": "gemini-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": 0.70,
                                    "reset_time": "2027-01-04T12:00:00Z"
                                }
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {
                                    "id": "3p-5h",
                                    "window": "5h",
                                    "remaining_fraction": 1.0,
                                    "reset_time": "1970-01-01T00:00:00Z"
                                }
                            ]
                        }
                    ]
                }
            }
        }"#;

        let snap = parse_usage_json(json, DataSource::LiveCli, fixed_now()).unwrap();
        assert_eq!(snap.plan_tier.as_deref(), Some("Google AI Pro"));
        assert_eq!(snap.email.as_deref(), Some("dev@example.com"));
        assert_eq!(snap.credits.as_ref().unwrap().available, Some(1250.0));
        assert_eq!(snap.credits.as_ref().unwrap().overages_enabled, Some(true));
        assert_eq!(snap.groups.len(), 2);

        let g0 = &snap.groups[0];
        assert_eq!(g0.buckets[0].label, "5 Saatlik");
        assert!((g0.buckets[0].percent().unwrap() - 43.0).abs() < 0.01);
        assert!(g0.buckets[0].reset_time.is_some());

        // Epoch placeholder must normalize to None.
        let g1 = &snap.groups[1];
        assert!(g1.buckets[0].reset_time.is_none());
        assert_eq!(g1.buckets[0].format_countdown_tr(fixed_now()), "Henüz başlamadı");
    }

    #[test]
    fn parses_unwrapped_groups_and_informational_group() {
        let json = r#"{
            "groups": [
                {
                    "name": "Gemini Teams Quota",
                    "description": "Shared organization quota pool.",
                    "buckets": []
                }
            ]
        }"#;

        let snap = parse_usage_json(json, DataSource::LiveCli, fixed_now()).unwrap();
        assert_eq!(snap.groups.len(), 1);
        assert_eq!(snap.groups[0].name, "Gemini Teams Quota");
        assert_eq!(
            snap.groups[0].subtitle.as_deref(),
            Some("Shared organization quota pool.")
        );
        assert!(snap.groups[0].buckets.is_empty());
    }

    #[test]
    fn parses_statusline_quota_map() {
        let json = r#"{
            "plan_tier": "Pro",
            "quota": {
                "gemini-weekly": {
                    "remaining_fraction": 0.9378,
                    "reset_in_seconds": 3600
                },
                "3p-5h": {
                    "remaining_amount": 12,
                    "limit": 50,
                    "unit": "istek"
                },
                "custom-bucket": {
                    "disabled": true
                }
            }
        }"#;

        let snap = parse_usage_json(json, DataSource::LiveCli, fixed_now()).unwrap();
        assert_eq!(snap.groups.len(), 3);
        assert_eq!(snap.groups[0].name, "Gemini Models");
        assert!(snap.groups[0].buckets[0].reset_time.is_some());

        assert_eq!(snap.groups[1].name, "Claude & GPT Models");
        assert_eq!(
            snap.groups[1].buckets[0].format_remaining_value(),
            "12 / 50 istek"
        );

        assert_eq!(snap.groups[2].name, "Diğer Modeller");
        assert_eq!(snap.groups[2].buckets[0].remaining, BucketRemaining::Unavailable);
        assert!(snap.groups[2].buckets[0].disabled);
    }

    #[test]
    fn classifies_cli_errors() {
        let outdated = classify_cli_error(
            "",
            "Error: unexpected argument \"usage\".",
            Some(2),
            Some("1.3.6".to_string()),
        );
        assert!(matches!(
            outdated,
            FetchErrorKind::CliOutdated { installed_version: Some(ref v), .. } if v == "1.3.6"
        ));

        let auth = classify_cli_error(
            "",
            "Error: Please sign in to view available models.",
            Some(1),
            None,
        );
        assert!(matches!(auth, FetchErrorKind::NotAuthenticated { .. }));

        let api_key = classify_cli_error(
            "",
            "The agy usage command isn't available when you sign in with a Gemini API key.",
            Some(1),
            None,
        );
        assert!(matches!(api_key, FetchErrorKind::ApiKeyUnsupported { .. }));
    }

    #[test]
    fn strips_utf8_bom_before_parsing() {
        let json = "\u{feff}{\"groups\":[{\"name\":\"Gemini Models\",\"buckets\":[{\"id\":\"gemini-5h\",\"window\":\"5h\",\"remaining_fraction\":0.5}]}]}";
        let snap = parse_usage_json(json, DataSource::LiveCli, fixed_now()).unwrap();
        assert_eq!(snap.groups.len(), 1);
        assert!((snap.groups[0].buckets[0].percent().unwrap() - 50.0).abs() < 0.01);
    }
}
