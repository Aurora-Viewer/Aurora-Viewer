//! Account quota reported by DeepL. Session usage is tracked separately.

use serde::Deserialize;

const UNLIMITED: u64 = 1_000_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub used: u64,
    pub limit: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Normal,
    Warning,
    Critical,
    Exhausted,
}

impl Reading {
    fn new(used: u64, limit: u64) -> Self {
        Self {
            used,
            limit: (limit < UNLIMITED).then_some(limit),
        }
    }

    pub fn status(self) -> Status {
        let Some(limit) = self.limit else { return Status::Normal };
        let used = u128::from(self.used) * 100;
        let limit = u128::from(limit);
        if used >= 100 * limit {
            Status::Exhausted
        } else if used >= 85 * limit {
            Status::Critical
        } else if used >= 60 * limit {
            Status::Warning
        } else {
            Status::Normal
        }
    }

    pub fn percent(self) -> Option<u32> {
        self.limit.map(|limit| {
            if limit == 0 {
                100
            } else {
                ((u128::from(self.used) * 100 / u128::from(limit)).min(100)) as u32
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub account: Reading,
    pub key: Option<Reading>,
}

impl Report {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Usage {
            character_count: u64,
            character_limit: u64,
            api_key_character_count: Option<u64>,
            api_key_character_limit: Option<u64>,
        }
        let data: Usage = serde_json::from_slice(bytes).ok()?;
        Some(Self {
            account: Reading::new(data.character_count, data.character_limit),
            key: data
                .api_key_character_count
                .zip(data.api_key_character_limit)
                .filter(|(_, limit)| *limit < UNLIMITED)
                .map(|(used, limit)| Reading::new(used, limit)),
        })
    }

    pub fn most_used(self) -> Reading {
        if let Some(key) = self.key
            && key.percent() >= self.account.percent()
        {
            return key;
        }
        self.account
    }
}

#[cfg(test)]
#[test]
fn thresholds_and_account_and_key_limits() {
    for (used, status) in [
        (599, Status::Normal),
        (600, Status::Warning),
        (849, Status::Warning),
        (850, Status::Critical),
        (1000, Status::Exhausted),
    ] {
        assert_eq!(Reading::new(used, 1000).status(), status);
    }
    assert_eq!(Reading::new(0, 0).percent(), Some(100));
    assert_eq!(Reading::new(42, UNLIMITED).percent(), None);
    let report = Report::parse(
        br#"{"character_count":10,"character_limit":1000000000000,"api_key_character_count":9,"api_key_character_limit":10}"#,
    )
    .unwrap();
    assert_eq!(report.account.limit, None);
    assert_eq!(report.most_used().percent(), Some(90));
    assert!(Report::parse(br#"{"character_limit":10}"#).is_none());
}
