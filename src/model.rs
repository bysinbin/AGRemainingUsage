use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataSource {
    LiveCli,
    MockFile(String),
    Demo,
}

impl DataSource {
    pub fn badge_label(&self) -> &'static str {
        match self {
            DataSource::LiveCli => "CANLI",
            DataSource::MockFile(_) => "DOSYA",
            DataSource::Demo => "DEMO",
        }
    }

    pub fn is_demo(&self) -> bool {
        matches!(self, DataSource::Demo)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BucketRemaining {
    /// Remaining fraction clamped to `0.0..=1.0`.
    Fraction(f64),
    /// Discrete remaining amount with optional limit and unit.
    Count {
        remaining: f64,
        limit: Option<f64>,
        unit: Option<String>,
    },
    /// Quota remaining info was omitted/unavailable.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaBucket {
    pub id: String,
    pub label: String,
    pub window: Option<String>,
    pub remaining: BucketRemaining,
    pub reset_time: Option<DateTime<Utc>>,
    pub disabled: bool,
}

impl QuotaBucket {
    /// Remaining fraction in `0.0..=1.0`, if calculable.
    pub fn fraction(&self) -> Option<f32> {
        match &self.remaining {
            BucketRemaining::Fraction(f) => Some((*f as f32).clamp(0.0, 1.0)),
            BucketRemaining::Count {
                remaining,
                limit: Some(limit),
                ..
            } if *limit > 0.0 => Some((*remaining / *limit).clamp(0.0, 1.0) as f32),
            _ => None,
        }
    }

    /// Remaining percentage in `0.0..=100.0`, if calculable.
    #[cfg(test)]
    pub fn percent(&self) -> Option<f32> {
        self.fraction().map(|f| f * 100.0)
    }

    pub fn format_remaining_value(&self) -> String {
        match &self.remaining {
            BucketRemaining::Fraction(f) => {
                let pct = (f * 100.0).clamp(0.0, 100.0);
                if (pct - pct.round()).abs() < 0.05 {
                    format!("%{:.0}", pct.round())
                } else {
                    format!("%{pct:.1}")
                }
            }
            BucketRemaining::Count {
                remaining,
                limit,
                unit,
            } => {
                let rem_str = format_number(*remaining);
                let unit_suffix = unit
                    .as_deref()
                    .filter(|u| !u.is_empty())
                    .map(|u| format!(" {u}"))
                    .unwrap_or_default();
                if let Some(lim) = limit {
                    format!("{rem_str} / {}{unit_suffix}", format_number(*lim))
                } else {
                    format!("{rem_str}{unit_suffix}")
                }
            }
            BucketRemaining::Unavailable => "Bilinmiyor".to_string(),
        }
    }

    pub fn remaining_duration(&self, now: DateTime<Utc>) -> Option<Duration> {
        self.reset_time.map(|t| t.signed_duration_since(now))
    }

    pub fn format_countdown_tr(&self, now: DateTime<Utc>) -> String {
        let Some(dur) = self.remaining_duration(now) else {
            return "Henüz başlamadı".to_string();
        };

        let secs = dur.num_seconds();
        if secs <= 0 {
            return "Sıfırlandı".to_string();
        }
        if secs < 60 {
            return "< 1dk".to_string();
        }

        let days = secs / 86_400;
        let hours = (secs % 86_400) / 3_600;
        let mins = (secs % 3_600) / 60;

        if days > 0 {
            if hours > 0 {
                format!("{days}g {hours}sa")
            } else {
                format!("{days}g")
            }
        } else if hours > 0 {
            if mins > 0 {
                format!("{hours}sa {mins}dk")
            } else {
                format!("{hours}sa")
            }
        } else {
            format!("{mins}dk")
        }
    }

    /// Compact label for dense HUD rows, e.g. `"5s"`, `"Hf"`, `"Gn"`.
    pub fn short_label(&self) -> &str {
        if let Some(w) = self.window.as_deref() {
            match w.to_ascii_lowercase().as_str() {
                "5h" | "five_hour" | "5hour" => return "5sa",
                "weekly" | "7d" | "week" => return "Hft",
                "daily" | "1d" | "day" => return "Gün",
                _ => {}
            }
        }
        let lower = self.id.to_ascii_lowercase();
        if lower.ends_with("5h") {
            "5sa"
        } else if lower.ends_with("weekly") || lower.ends_with("7d") {
            "Hft"
        } else if lower.ends_with("daily") || lower.ends_with("1d") {
            "Gün"
        } else {
            &self.label
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelGroup {
    pub name: String,
    pub subtitle: Option<String>,
    pub buckets: Vec<QuotaBucket>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreditsInfo {
    pub available: Option<f64>,
    pub overages_enabled: Option<bool>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSnapshot {
    pub fetched_at: DateTime<Utc>,
    pub source: DataSource,
    pub plan_tier: Option<String>,
    pub email: Option<String>,
    pub credits: Option<CreditsInfo>,
    pub groups: Vec<ModelGroup>,
    pub raw_json: Option<String>,
}

impl UsageSnapshot {
    /// Minimum remaining fraction across enabled buckets with calculable percentages.
    pub fn lowest_fraction(&self) -> Option<f32> {
        self.groups
            .iter()
            .flat_map(|g| g.buckets.iter())
            .filter(|b| !b.disabled)
            .filter_map(|b| b.fraction())
            .min_by(|a, b| a.total_cmp(b))
    }

    /// Ordered list of `(short_code, group_name, bucket)` entries for the slim vertical edge rail.
    pub fn rail_items(&self) -> Vec<(String, String, &QuotaBucket)> {
        let mut items = Vec::new();
        for group in &self.groups {
            for bucket in &group.buckets {
                items.push((rail_code(&group.name, bucket), group.name.clone(), bucket));
            }
        }
        items
    }
}

/// Produce a concise 2-character code for the slim vertical edge rail (e.g. `g5`, `gw`, `c5`, `cw`).
pub fn rail_code(group_name: &str, bucket: &QuotaBucket) -> String {
    let g_lower = group_name.to_ascii_lowercase();
    let id_lower = bucket.id.to_ascii_lowercase();

    let prefix = if g_lower.contains("gemini") || id_lower.starts_with("gemini") {
        'g'
    } else if g_lower.contains("claude")
        || id_lower.starts_with("claude")
        || id_lower.starts_with("3p")
        || g_lower.contains("anthropic")
    {
        'c'
    } else if g_lower.contains("gpt") || id_lower.starts_with("gpt") || g_lower.contains("openai") {
        'o'
    } else {
        g_lower
            .chars()
            .find(|c| c.is_ascii_alphanumeric())
            .unwrap_or('m')
    };

    let w_lower = bucket
        .window
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    let suffix = if w_lower == "5h"
        || w_lower == "five_hour"
        || w_lower == "5hour"
        || id_lower.ends_with("5h")
    {
        '5'
    } else if w_lower == "weekly"
        || w_lower == "week"
        || w_lower == "7d"
        || id_lower.ends_with("weekly")
        || id_lower.ends_with("7d")
    {
        'w'
    } else if w_lower == "daily"
        || w_lower == "day"
        || w_lower == "1d"
        || w_lower == "24h"
        || id_lower.ends_with("daily")
        || id_lower.ends_with("1d")
    {
        'd'
    } else if w_lower == "monthly" || w_lower == "30d" || id_lower.ends_with("monthly") {
        'm'
    } else {
        w_lower
            .chars()
            .find(|c| c.is_ascii_alphanumeric())
            .or_else(|| {
                id_lower
                    .rsplit(['-', '_'])
                    .next()
                    .and_then(|s| s.chars().find(|c| c.is_ascii_alphanumeric()))
            })
            .unwrap_or('q')
    };

    format!("{prefix}{suffix}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchErrorKind {
    AgyNotFound,
    CliOutdated {
        installed_version: Option<String>,
        details: String,
    },
    NotAuthenticated {
        details: String,
    },
    ApiKeyUnsupported {
        details: String,
    },
    CommandFailed {
        exit_code: Option<i32>,
        details: String,
    },
    ParseFailed {
        details: String,
    },
}

impl FetchErrorKind {
    pub fn short_title(&self) -> &'static str {
        match self {
            FetchErrorKind::AgyNotFound => "agy CLI bulunamadı",
            FetchErrorKind::CliOutdated { .. } => "agy CLI eski sürüm",
            FetchErrorKind::NotAuthenticated { .. } => "Oturum açık değil",
            FetchErrorKind::ApiKeyUnsupported { .. } => "API Key modu desteklenmiyor",
            FetchErrorKind::CommandFailed { .. } => "CLI sorgusu başarısız",
            FetchErrorKind::ParseFailed { .. } => "JSON ayrıştırma hatası",
        }
    }

    pub fn user_message(&self) -> String {
        match self {
            FetchErrorKind::AgyNotFound => {
                "agy bulunamadı. Ayarlardan agy.exe yolunu belirtebilirsiniz.".to_string()
            }
            FetchErrorKind::CliOutdated {
                installed_version, ..
            } => {
                let ver = installed_version
                    .as_deref()
                    .map(|v| format!("v{v}"))
                    .unwrap_or_else(|| "eski sürüm".to_string());
                format!(
                    "agy {ver} tespit edildi — agy usage için v1.5.22+ gerekir. Terminalde: agy update ardından agy ile giriş yapın."
                )
            }
            FetchErrorKind::NotAuthenticated { .. } => {
                "agy CLI oturumu açık değil. Terminalde 'agy' çalıştırıp giriş yapın.".to_string()
            }
            FetchErrorKind::ApiKeyUnsupported { .. } => {
                "Gemini API key modunda agy usage desteklenmez (Google AI Studio kullanın)."
                    .to_string()
            }
            FetchErrorKind::CommandFailed { exit_code, details } => {
                let code = exit_code
                    .map(|c| format!(" (kod: {c})"))
                    .unwrap_or_default();
                let preview: String = details.chars().take(180).collect();
                format!("agy komutu hata verdi{code}: {preview}")
            }
            FetchErrorKind::ParseFailed { details } => {
                let preview: String = details.chars().take(180).collect();
                format!("CLI yanıtı ayrıştırılamadı: {preview}")
            }
        }
    }
}

impl fmt::Display for FetchErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.user_message())
    }
}

#[derive(Debug, Clone)]
pub struct FetchOutcome {
    pub snapshot: Option<UsageSnapshot>,
    pub error: Option<FetchErrorKind>,
    pub raw_output: Option<String>,
    pub agy_version: Option<String>,
    pub checked_at: DateTime<Utc>,
}

impl FetchOutcome {
    pub fn ok(snapshot: UsageSnapshot, agy_version: Option<String>) -> Self {
        let raw_output = snapshot.raw_json.clone();
        let checked_at = snapshot.fetched_at;
        Self {
            snapshot: Some(snapshot),
            error: None,
            raw_output,
            agy_version,
            checked_at,
        }
    }

    pub fn err(
        error: FetchErrorKind,
        raw_output: Option<String>,
        agy_version: Option<String>,
        checked_at: DateTime<Utc>,
    ) -> Self {
        Self {
            snapshot: None,
            error: Some(error),
            raw_output,
            agy_version,
            checked_at,
        }
    }
}

pub fn format_number(val: f64) -> String {
    if (val - val.round()).abs() < 0.005 {
        format!("{:.0}", val.round())
    } else {
        format!("{val:.1}")
    }
}

pub fn format_elapsed_tr(since: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = now.signed_duration_since(since).num_seconds().max(0);
    if secs < 5 {
        "az önce".to_string()
    } else if secs < 60 {
        format!("{secs} sn önce")
    } else if secs < 3_600 {
        format!("{} dk önce", secs / 60)
    } else if secs < 86_400 {
        format!("{} sa önce", secs / 3_600)
    } else {
        format!("{} g önce", secs / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_bucket(remaining: BucketRemaining, reset_time: Option<DateTime<Utc>>) -> QuotaBucket {
        QuotaBucket {
            id: "gemini-5h".to_string(),
            label: "5 Saatlik".to_string(),
            window: Some("5h".to_string()),
            remaining,
            reset_time,
            disabled: false,
        }
    }

    #[test]
    fn countdown_formats_turkish_ranges() {
        let now = DateTime::parse_from_rfc3339("2026-12-29T18:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        assert_eq!(make_bucket(BucketRemaining::Unavailable, None).format_countdown_tr(now), "Henüz başlamadı");
        assert_eq!(
            make_bucket(BucketRemaining::Unavailable, Some(now - Duration::seconds(5))).format_countdown_tr(now),
            "Sıfırlandı"
        );
        assert_eq!(
            make_bucket(BucketRemaining::Unavailable, Some(now + Duration::seconds(40))).format_countdown_tr(now),
            "< 1dk"
        );
        assert_eq!(
            make_bucket(BucketRemaining::Unavailable, Some(now + Duration::minutes(42))).format_countdown_tr(now),
            "42dk"
        );
        assert_eq!(
            make_bucket(BucketRemaining::Unavailable, Some(now + Duration::minutes(134))).format_countdown_tr(now),
            "2sa 14dk"
        );
        assert_eq!(
            make_bucket(BucketRemaining::Unavailable, Some(now + Duration::hours(5 * 24 + 11))).format_countdown_tr(now),
            "5g 11sa"
        );
    }

    #[test]
    fn lowest_fraction_ignores_disabled_and_unavailable() {
        let now = Utc::now();
        let snap = UsageSnapshot {
            fetched_at: now,
            source: DataSource::Demo,
            plan_tier: None,
            email: None,
            credits: None,
            raw_json: None,
            groups: vec![ModelGroup {
                name: "Test".to_string(),
                subtitle: None,
                buckets: vec![
                    make_bucket(BucketRemaining::Fraction(0.85), None),
                    QuotaBucket {
                        id: "disabled".to_string(),
                        label: "Disabled".to_string(),
                        window: None,
                        remaining: BucketRemaining::Fraction(0.05),
                        reset_time: None,
                        disabled: true,
                    },
                    make_bucket(BucketRemaining::Unavailable, None),
                    make_bucket(
                        BucketRemaining::Count {
                            remaining: 30.0,
                            limit: Some(100.0),
                            unit: None,
                        },
                        None,
                    ),
                ],
            }],
        };

        let lowest = snap.lowest_fraction().unwrap();
        assert!((lowest - 0.30).abs() < 1e-4);
    }

    #[test]
    fn rail_code_generates_compact_group_window_labels() {
        let g5 = QuotaBucket {
            id: "gemini-5h".to_string(),
            label: "5 Saatlik".to_string(),
            window: Some("5h".to_string()),
            remaining: BucketRemaining::Fraction(0.7),
            reset_time: None,
            disabled: false,
        };
        let gw = QuotaBucket {
            id: "gemini-weekly".to_string(),
            label: "Haftalık".to_string(),
            window: Some("weekly".to_string()),
            remaining: BucketRemaining::Fraction(0.9),
            reset_time: None,
            disabled: false,
        };
        let c5 = QuotaBucket {
            id: "3p-5h".to_string(),
            label: "5 Saatlik".to_string(),
            window: Some("5h".to_string()),
            remaining: BucketRemaining::Fraction(0.4),
            reset_time: None,
            disabled: false,
        };
        let cw = QuotaBucket {
            id: "3p-weekly".to_string(),
            label: "Haftalık".to_string(),
            window: Some("weekly".to_string()),
            remaining: BucketRemaining::Fraction(0.8),
            reset_time: None,
            disabled: false,
        };
        let custom = QuotaBucket {
            id: "alpha-daily".to_string(),
            label: "Günlük".to_string(),
            window: Some("daily".to_string()),
            remaining: BucketRemaining::Fraction(0.5),
            reset_time: None,
            disabled: false,
        };
        let fallback = QuotaBucket {
            id: "llama-burst".to_string(),
            label: "Burst".to_string(),
            window: None,
            remaining: BucketRemaining::Fraction(0.5),
            reset_time: None,
            disabled: false,
        };

        assert_eq!(rail_code("Gemini Models", &g5), "g5");
        assert_eq!(rail_code("Gemini Models", &gw), "gw");
        assert_eq!(rail_code("Claude & GPT Models", &c5), "c5");
        assert_eq!(rail_code("Claude & GPT Models", &cw), "cw");
        assert_eq!(rail_code("Alpha Pool", &custom), "ad");
        assert_eq!(rail_code("Llama Models", &fallback), "lb");
    }
}
