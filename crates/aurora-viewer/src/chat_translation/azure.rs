// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/lltranslate.cpp, newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Optional translation clients and in-memory results. The Azure request
//! follows the Second Life viewer's Default release. Firestorm and Alchemy
//! both default Nearby translation off. This experiment adds a manual action
//! so readers can choose when to send a specific line.

use super::{Settings, quota::Report};
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::{runtime::Handle, task::JoinHandle};

const AZURE: &str = "https://api.cognitive.microsofttranslator.com/translate";
const DEEPL: &str = "https://api.deepl.com/v2/";
const DEEPL_FREE: &str = "https://api-free.deepl.com/v2/";
const MAX_PENDING: usize = 4;
const MAX_RESPONSE: usize = 32 * 1024;
const USAGE_REFRESH: Duration = Duration::from_secs(120);
pub const DEMO_ORIGINAL: &str = "¡Hola! ¿Vienes al concierto esta noche?";

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Translated(String),
    SameLanguage,
    Credentials,
    InvalidRequest,
    RateLimited,
    Quota,
    Unavailable,
}

#[derive(Deserialize)]
struct AzureResult {
    #[serde(rename = "detectedLanguage")]
    detected_language: Option<AzureLanguage>,
    translations: Vec<AzureText>,
}

#[derive(Deserialize)]
struct AzureLanguage {
    language: String,
}

#[derive(Deserialize)]
struct AzureText {
    text: String,
}

fn parse(body: &[u8], original: &str, target: &str) -> Result<Option<Outcome>, Outcome> {
    let results: Vec<AzureResult> = serde_json::from_slice(body).map_err(|_| Outcome::Unavailable)?;
    let row = results.into_iter().next().ok_or(Outcome::Unavailable)?;
    let text = row.translations.into_iter().next().ok_or(Outcome::Unavailable)?.text;
    if row
        .detected_language
        .is_some_and(|language| language.language.eq_ignore_ascii_case(target))
    {
        return Ok(None);
    }
    let text = text.trim();
    Ok((!text.is_empty() && text != original.trim()).then(|| Outcome::Translated(text.to_owned())))
}

fn request(client: &reqwest::Client, settings: &Settings, text: &str) -> reqwest::RequestBuilder {
    if settings.use_deepl {
        return deepl_request(client, settings, text);
    }
    let mut url = reqwest::Url::parse(AZURE).expect("fixed Azure endpoint");
    url.query_pairs_mut()
        .append_pair("api-version", "3.0")
        .append_pair("to", settings.target_language());
    let mut key = HeaderValue::from_str(settings.azure_key.trim()).expect("validated API key header");
    key.set_sensitive(true);
    let mut req = client
        .post(url)
        .header("Ocp-Apim-Subscription-Key", key)
        .header(CONTENT_TYPE, "application/json")
        .body(serde_json::json!([{ "Text": text }]).to_string());
    let region = settings.azure_region.trim();
    if !region.is_empty() && !region.eq_ignore_ascii_case("global") {
        req = req.header("Ocp-Apim-Subscription-Region", region);
    }
    req
}

fn deepl_request(client: &reqwest::Client, settings: &Settings, text: &str) -> reqwest::RequestBuilder {
    let target = settings.target_language().to_ascii_uppercase();
    deepl_call(client, reqwest::Method::POST, settings.active_key(), "translate")
        .header(CONTENT_TYPE, "application/json")
        .body(serde_json::json!({ "text": [text], "target_lang": target }).to_string())
}

fn deepl_call(client: &reqwest::Client, method: reqwest::Method, key: &str, path: &str) -> reqwest::RequestBuilder {
    // DeepL marks legacy API Free keys with :fx. Developer and paid keys
    // use the main endpoint documented in the Developer quickstart.
    let endpoint = if key.ends_with(":fx") { DEEPL_FREE } else { DEEPL };
    let mut authorization = HeaderValue::from_str(&format!("DeepL-Auth-Key {key}")).expect("validated API key header");
    authorization.set_sensitive(true);
    client
        .request(method, format!("{endpoint}{path}"))
        .header(AUTHORIZATION, authorization)
}

fn parse_deepl(body: &[u8], original: &str) -> Result<Option<Outcome>, Outcome> {
    #[derive(Deserialize)]
    struct Response {
        translations: Vec<AzureText>,
    }
    let row = serde_json::from_slice::<Response>(body)
        .map_err(|_| Outcome::Unavailable)?
        .translations
        .into_iter()
        .next()
        .ok_or(Outcome::Unavailable)?;
    let text = row.text.trim();
    Ok((!text.is_empty() && text != original.trim()).then(|| Outcome::Translated(text.to_owned())))
}

fn status_error(status: u16, deepl: bool) -> Option<Outcome> {
    match status {
        200 => None,
        400 => Some(Outcome::InvalidRequest),
        401 | 403 => Some(Outcome::Credentials),
        429 => Some(Outcome::RateLimited),
        456 if deepl => Some(Outcome::Quota),
        _ => Some(Outcome::Unavailable),
    }
}

async fn response_body(mut response: reqwest::Response) -> Result<Vec<u8>, Outcome> {
    if response.content_length().is_some_and(|len| len > MAX_RESPONSE as u64) {
        return Err(Outcome::Unavailable);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Outcome::Unavailable)? {
        if body.len() + chunk.len() > MAX_RESPONSE {
            return Err(Outcome::Unavailable);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn translate(client: &reqwest::Client, settings: &Settings, text: &str) -> Result<Option<Outcome>, Outcome> {
    let response = request(client, settings, text).send().await.map_err(|_| Outcome::Unavailable)?;
    if let Some(error) = status_error(response.status().as_u16(), settings.use_deepl) {
        return Err(error);
    }
    let body = response_body(response).await?;
    if settings.use_deepl {
        parse_deepl(&body, text)
    } else {
        parse(&body, text, settings.target_language())
    }
}

fn http_client() -> Option<reqwest::Client> {
    aurora_proxy::http_client(|builder| {
        builder
            .timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .referer(false)
            .https_only(true)
    })
    .ok()
}

async fn read_usage(client: &reqwest::Client, key: &str) -> Option<Report> {
    let response = deepl_call(client, reqwest::Method::GET, key, "usage").send().await.ok()?;
    let response = response.error_for_status().ok()?;
    Report::parse(&response_body(response).await.ok()?)
}

pub fn eligible_body(text: &str) -> Option<&str> {
    let text = text
        .strip_prefix("/me ")
        .or_else(|| text.starts_with("/me'").then(|| &text[3..]))
        .unwrap_or(text)
        .trim();
    (text.len() <= 4096 && text.chars().any(char::is_alphabetic) && !text.contains("://")).then_some(text)
}

pub fn likely_target_language(text: &str, target: &str) -> bool {
    detect_source(text).is_some_and(|language| targets_source(language, target))
}

pub fn detect_source(text: &str) -> Option<whatlang::Lang> {
    whatlang::detect(text)
        .filter(|result| result.is_reliable())
        .map(|result| result.lang())
}

pub fn targets_source(source: whatlang::Lang, target: &str) -> bool {
    let language = match target.trim().to_ascii_lowercase().as_str() {
        "en" | "en-us" | "en-gb" => "eng",
        "es" => "spa",
        "fr" => "fra",
        "de" => "deu",
        "it" => "ita",
        "pt" | "pt-br" | "pt-pt" => "por",
        "ja" => "jpn",
        "ko" => "kor",
        "ru" => "rus",
        "uk" => "ukr",
        "ar" => "ara",
        "hi" => "hin",
        "nl" => "nld",
        "pl" => "pol",
        "tr" => "tur",
        "sv" => "swe",
        "vi" => "vie",
        "th" => "tha",
        _ => return false,
    };
    source.code() == language
}

struct Job {
    line: (u64, u64),
    characters: usize,
    manual: bool,
    result: Receiver<Result<Option<Outcome>, Outcome>>,
    task: JoinHandle<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct UsageJob {
    result: Receiver<Option<Report>>,
    task: JoinHandle<()>,
}

impl Drop for UsageJob {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub struct Nearby {
    settings: Option<Settings>,
    runtime: Option<Handle>,
    client: Option<reqwest::Client>,
    jobs: Vec<Job>,
    outcomes: BTreeMap<(u64, u64), Outcome>,
    pause_until: Option<Instant>,
    characters: usize,
    usage_deepl: bool,
    interface_target: Option<&'static str>,
    usage: Option<Report>,
    usage_job: Option<UsageJob>,
    next_usage: Option<Instant>,
    usage_stale: bool,
    quota_rejected: bool,
    usage_demo: bool,
}

impl Nearby {
    /// Called before the frame handles chat events. Demo mode passes no settings.
    pub fn configure(&mut self, settings: Option<&Settings>, handle: &Handle) {
        let use_deepl = settings.is_some_and(|s| s.use_deepl);
        if self.usage_deepl != use_deepl {
            self.usage_deepl = use_deepl;
            self.characters = 0;
        }
        let settings = settings.filter(|s| s.enabled && s.ready());
        let former_key = self.settings.as_ref().and_then(|s| s.use_deepl.then(|| s.active_key()));
        if former_key != settings.and_then(|s| s.use_deepl.then(|| s.active_key())) {
            self.usage = None;
            self.usage_job = None;
            // Coalesce edits in the key field before contacting DeepL.
            self.next_usage = Some(Instant::now() + Duration::from_secs(2));
            self.usage_stale = false;
            self.quota_rejected = false;
        }
        let interface_target = settings.filter(|s| s.target.trim().is_empty()).map(Settings::default_target);
        if self.settings.as_ref() != settings || self.interface_target != interface_target {
            self.interface_target = interface_target;
            self.jobs.clear();
            self.outcomes.clear();
            self.pause_until = None;
            self.settings = settings.cloned();
        }
        if settings.is_none() {
            self.runtime = None;
            self.client = None;
        } else if self.runtime.is_none() {
            self.runtime = Some(handle.clone());
        }
    }

    pub fn automatic_nearby(&self) -> bool {
        self.settings.as_ref().is_some_and(Settings::automatic_nearby)
    }

    pub fn characters(&self) -> usize {
        self.characters
    }

    pub fn usage(&self) -> Option<Report> {
        self.usage
    }

    pub fn usage_stale(&self) -> bool {
        self.usage_stale
    }

    pub fn quota_rejected(&self) -> bool {
        self.quota_rejected
    }

    pub fn usage_demo(&self) -> bool {
        self.usage_demo
    }

    fn refresh_usage(&mut self) {
        if let Some(job) = &self.usage_job {
            match job.result.try_recv() {
                Ok(report) => {
                    self.usage_stale = report.is_none();
                    self.usage = report.or(self.usage);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.usage_stale = true,
            }
            self.usage_job = None;
        }
        let (Some(settings), Some(runtime)) = (&self.settings, &self.runtime) else {
            return;
        };
        let now = Instant::now();
        if !settings.use_deepl || self.next_usage.is_some_and(|next| now < next) {
            return;
        }
        self.next_usage = Some(now + USAGE_REFRESH);
        if self.client.is_none() {
            self.client = http_client();
        }
        let Some(client) = &self.client else {
            self.usage_stale = true;
            return;
        };
        let key = settings.active_key().to_owned();
        let client = client.clone();
        let (send, result) = bounded(1);
        let task = runtime.spawn(async move {
            let _ = send.send(read_usage(&client, &key).await);
        });
        self.usage_job = Some(UsageJob { result, task });
    }

    pub fn pending(&self, token: u64, seq: u64) -> bool {
        self.jobs.iter().any(|job| job.line == (token, seq))
    }

    pub fn offer(&mut self, token: u64, seq: u64, text: &str, manual: bool) {
        let (Some(settings), Some(handle)) = (&self.settings, &self.runtime) else {
            return;
        };
        let line = (token, seq);
        if self.pending(token, seq) || matches!(self.outcomes.get(&line), Some(Outcome::Translated(_) | Outcome::SameLanguage)) {
            return;
        }
        if self.jobs.len() >= MAX_PENDING || self.pause_until.is_some_and(|until| Instant::now() < until) {
            if manual {
                self.outcomes.entry(line).or_insert(Outcome::Unavailable);
            }
            return;
        }
        let Some(text) = eligible_body(text) else {
            return;
        };
        if !manual && likely_target_language(text, settings.target_language()) {
            return;
        }
        if self.client.is_none() {
            self.client = http_client();
        }
        let Some(client) = &self.client else {
            self.pause_until = Some(Instant::now() + Duration::from_secs(30));
            if manual {
                self.outcomes.insert(line, Outcome::Unavailable);
            }
            return;
        };
        self.outcomes.remove(&line);
        let (send, result) = bounded(1);
        let (mut settings, client, text) = (settings.clone(), client.clone(), text.to_owned());
        if let Some(target) = self.interface_target {
            settings.target = target.to_owned();
        }
        let characters = text.chars().count();
        let task = handle.spawn(async move {
            let _ = send.send(translate(&client, &settings, &text).await);
        });
        self.jobs.push(Job {
            line,
            characters,
            manual,
            result,
            task,
        });
    }

    pub fn poll(&mut self) {
        self.refresh_usage();
        self.jobs.retain(|job| match job.result.try_recv() {
            Ok(Ok(result)) => {
                self.quota_rejected = false;
                self.characters = self.characters.saturating_add(job.characters);
                if let Some(result) = result.or_else(|| job.manual.then_some(Outcome::SameLanguage)) {
                    self.outcomes.insert(job.line, result);
                }
                false
            }
            Ok(Err(error)) => {
                if error == Outcome::Quota {
                    self.quota_rejected = true;
                }
                if job.manual || self.pause_until.is_none_or(|until| Instant::now() >= until) {
                    self.outcomes.insert(job.line, error);
                }
                self.pause_until = Some(Instant::now() + Duration::from_secs(30));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        while self.outcomes.len() > 512 {
            self.outcomes.pop_first();
        }
    }

    pub fn outcome(&self, token: u64, seq: u64) -> Option<&Outcome> {
        self.outcomes.get(&(token, seq))
    }

    pub fn demo_usage(&mut self, used: u64, limit: u64) {
        self.usage = Some(Report {
            account: crate::chat_translation::Reading { used, limit: Some(limit) },
            key: None,
        });
        self.usage_demo = true;
    }

    /// This fixture stays entirely offline, even if the user saved a key.
    pub fn demo_line(&mut self, token: u64, seq: u64) {
        if self
            .outcomes
            .insert(
                (token, seq),
                Outcome::Translated("Hello! Are you coming to the concert tonight?".into()),
            )
            .is_none()
        {
            self.characters = self.characters.saturating_add(DEMO_ORIGINAL.chars().count());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deepl_key_is_session_only() {
        let settings = Settings {
            deepl_key: "test-secret".into(),
            ..Settings::default()
        };
        let value = serde_json::to_value(&settings).unwrap();
        assert!(value.get("deepl_key").is_none());
        let from_file: Settings = serde_json::from_value(serde_json::json!({"deepl_key":"untrusted"})).unwrap();
        assert!(from_file.deepl_key.is_empty());
    }

    #[test]
    fn deepl_uses_only_its_own_key_and_routes_legacy_free_keys() {
        let client = reqwest::Client::new();
        let mut settings = Settings {
            use_deepl: true,
            target: "en".into(),
            automatic_nearby: true,
            azure_key: "azure-fixture".into(),
            ..Settings::default()
        };
        assert!(!settings.ready());
        settings.deepl_key = "developer-fixture".into();
        assert!(settings.ready());
        assert!(!settings.automatic_nearby());
        let call = request(&client, &settings, "Hallo").build().unwrap();
        assert_eq!(call.url().as_str(), "https://api.deepl.com/v2/translate");
        assert_eq!(call.headers()[AUTHORIZATION], "DeepL-Auth-Key developer-fixture");
        assert!(call.headers()[AUTHORIZATION].is_sensitive());
        assert!(!call.headers().contains_key("Ocp-Apim-Subscription-Key"));
        let body: serde_json::Value = serde_json::from_slice(call.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(body, serde_json::json!({"text": ["Hallo"], "target_lang": "EN-US"}));
        let usage = deepl_call(&client, reqwest::Method::GET, settings.active_key(), "usage")
            .build()
            .unwrap();
        assert_eq!(usage.url().as_str(), "https://api.deepl.com/v2/usage");
        settings.deepl_key = "legacy-fixture:fx".into();
        assert_eq!(
            request(&client, &settings, "Hallo").build().unwrap().url().as_str(),
            "https://api-free.deepl.com/v2/translate"
        );
        let usage = deepl_call(&client, reqwest::Method::GET, settings.active_key(), "usage")
            .build()
            .unwrap();
        assert_eq!(usage.url().as_str(), "https://api-free.deepl.com/v2/usage");
        assert!(usage.headers()[AUTHORIZATION].is_sensitive());
        assert!(usage.body().is_none());
    }

    #[test]
    fn deepl_response_and_limits_are_distinct() {
        let body = br#"{"translations":[{"detected_source_language":"DE","text":"Hello!"}]}"#;
        assert_eq!(parse_deepl(body, "Hallo!"), Ok(Some(Outcome::Translated("Hello!".into()))));
        assert_eq!(parse_deepl(body, "Hello!"), Ok(None));
        assert_eq!(parse_deepl(br#"{"translations":[]}"#, "Hallo!"), Err(Outcome::Unavailable));
        assert_eq!(status_error(456, true), Some(Outcome::Quota));
        assert_eq!(status_error(429, true), Some(Outcome::RateLimited));
        assert_eq!(status_error(403, true), Some(Outcome::Credentials));
        assert_eq!(status_error(400, true), Some(Outcome::InvalidRequest));
    }

    #[test]
    fn switching_provider_clears_outcomes_and_the_session_count() {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut nearby = Nearby::default();
        let settings = Settings {
            enabled: true,
            use_deepl: false,
            azure_key: "azure-fixture".into(),
            ..Settings::default()
        };
        nearby.configure(Some(&settings), runtime.handle());
        nearby.demo_line(1, 1);
        assert!(nearby.characters() > 0);
        let deepl = Settings {
            enabled: false,
            use_deepl: true,
            ..settings
        };
        nearby.configure(Some(&deepl), runtime.handle());
        assert_eq!(nearby.characters(), 0);
        assert!(nearby.outcome(1, 1).is_none());
        assert!(!nearby.automatic_nearby());
    }

    #[test]
    fn config_does_not_start_a_client_and_disabling_releases_it() {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut nearby = Nearby::default();
        let settings = Settings {
            enabled: true,
            use_deepl: false,
            azure_key: "example".into(),
            ..Settings::default()
        };
        nearby.configure(Some(&settings), runtime.handle());
        nearby.offer(1, 1, "123", true);
        assert!(nearby.client.is_none());
        assert!(!nearby.pending(1, 1));
        nearby.client = Some(reqwest::Client::new());
        nearby.demo_line(1, 1);
        nearby.configure(None, runtime.handle());
        assert!(nearby.runtime.is_none());
        assert!(nearby.client.is_none());
        assert!(nearby.outcome(1, 1).is_none());
    }

    #[test]
    fn azure_request_sends_text_in_json_and_a_sensitive_key_header() {
        let settings = Settings {
            target: "zh-Hans".into(),
            use_deepl: false,
            azure_key: "example".into(),
            azure_region: "westus2".into(),
            ..Settings::default()
        };
        assert!(settings.ready());
        let request = request(&reqwest::Client::new(), &settings, "Bonjour \"ami\"").build().unwrap();
        assert_eq!(request.url().query(), Some("api-version=3.0&to=zh-Hans"));
        assert!(request.headers()["Ocp-Apim-Subscription-Key"].is_sensitive());
        assert_eq!(request.headers()["Ocp-Apim-Subscription-Region"], "westus2");
        let body: serde_json::Value = serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(body, serde_json::json!([{ "Text": "Bonjour \"ami\"" }]));
    }

    #[test]
    fn azure_response_keeps_only_a_distinct_translation() {
        let body = br#"[{"detectedLanguage":{"language":"es"},"translations":[{"text":"Hello!","to":"en"}]}]"#;
        assert_eq!(parse(body, "Hola!", "en"), Ok(Some(Outcome::Translated("Hello!".into()))));
        assert_eq!(parse(body, " Hello! ", "en"), Ok(None));
        assert_eq!(parse(body, "Hola!", "ES"), Ok(None));
        assert_eq!(parse(b"[]", "Hello!", "en"), Err(Outcome::Unavailable));
    }

    #[test]
    fn only_text_chat_is_submitted() {
        assert_eq!(eligible_body("  你好！  "), Some("你好！"));
        assert_eq!(eligible_body("/me smiles"), Some("smiles"));
        assert_eq!(eligible_body("/me's here"), Some("'s here"));
        assert_eq!(eligible_body("✨ 123"), None);
        assert_eq!(eligible_body("Hello https://example.com"), None);
        assert_eq!(eligible_body(&"a".repeat(4097)), None);
    }

    #[test]
    fn confident_local_detection_hides_same_language_only() {
        let message = "Hello, is anyone around right now?";
        assert!(likely_target_language(message, " EN "));
        assert!(likely_target_language(message, "EN-US"));
        assert!(likely_target_language(message, "en-GB"));
        assert!(!likely_target_language(message, "fr"));
        assert!(!likely_target_language("ok", "en"));
        assert!(!likely_target_language("欢迎回家", "zh-Hant"));
    }
}
