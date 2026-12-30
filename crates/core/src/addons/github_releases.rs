//! Latest published GitHub release of a community add-on.
//!
//! Only used for add-ons whose update check the user turned on. It reads which
//! version is out and links to its page; it never downloads or installs one.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use reqwest::header::{HeaderMap, ACCEPT, RETRY_AFTER, USER_AGENT};
use reqwest::StatusCode;
use semver::Version;

use super::models::{AddonUpdateCheckResult, AddonUpdateInfo};

pub(crate) const GITHUB_API_BASE_URL: &str = "https://api.github.com";
pub(crate) const GITHUB_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const GITHUB_WEB_PREFIX: &str = "https://github.com/";
/// GitHub allows 60 requests an hour per IP address without an account.
const CACHE_MINUTES: i64 = 60;
/// Bounds on how long to stop asking once GitHub refuses. Its limit resets
/// every hour, so a later reset time means one of the two clocks is wrong.
const MIN_PAUSE_SECS: i64 = 60;
const MAX_PAUSE_SECS: i64 = 60 * 60;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// `error` of an update check: the repository has no published release whose
/// version can be compared with the installed one.
pub(crate) const ADDON_NO_RELEASE: &str = "ADDON_NO_RELEASE";
/// `error` of an update check: GitHub could not be asked right now.
pub(crate) const ADDON_RELEASE_CHECK_FAILED: &str = "ADDON_RELEASE_CHECK_FAILED";

/// A GitHub repository named by a manifest. Requests and links are built from
/// these two validated names, never from the manifest's text.
#[derive(Clone, Debug)]
pub(crate) struct GitHubRepository {
    owner: String,
    name: String,
}

impl GitHubRepository {
    /// Reads `https://github.com/<owner>/<repo>`, with or without a trailing
    /// slash or `.git`. Anything else is not a repository this app can check.
    pub(crate) fn parse(repository: &str) -> Option<Self> {
        let path = repository.trim().strip_prefix(GITHUB_WEB_PREFIX)?;
        let (owner, name) = path.strip_suffix('/').unwrap_or(path).split_once('/')?;
        let name = name.strip_suffix(".git").unwrap_or(name);

        let is_name = |text: &str, max_len: usize, punctuation: &[char]| {
            (1..=max_len).contains(&text.len())
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || punctuation.contains(&c))
        };
        if !is_name(owner, 39, &['-', '_'])
            || !is_name(name, 100, &['-', '_', '.'])
            || matches!(name, "." | "..")
        {
            return None;
        }
        Some(Self {
            owner: owner.to_string(),
            name: name.to_string(),
        })
    }

    /// `<owner>/<repo>`, as the manifest writes it.
    pub(crate) fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// GitHub names are case-insensitive.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        self.slug().eq_ignore_ascii_case(&other.slug())
    }

    fn release_url(&self, tag: &str) -> String {
        format!(
            "{GITHUB_WEB_PREFIX}{}/releases/tag/{}",
            self.slug(),
            urlencoding::encode(tag)
        )
    }
}

#[derive(Clone, Debug)]
struct Release {
    tag: String,
    version: Version,
    published_at: Option<DateTime<Utc>>,
}

/// The fields read from GitHub. The notes, links and files of a release are
/// written by its author and are left out on purpose.
#[derive(serde::Deserialize)]
struct ReleaseResponse {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    published_at: Option<DateTime<Utc>>,
}

impl ReleaseResponse {
    fn into_stable_release(self) -> Option<Release> {
        let version = parse_version(&self.tag_name)?;
        (!self.draft && !self.prerelease && version.pre.is_empty()).then_some(Release {
            tag: self.tag_name,
            version,
            published_at: self.published_at,
        })
    }
}

/// Reads a semantic version, with or without a leading `v`.
fn parse_version(text: &str) -> Option<Version> {
    Version::parse(text.strip_prefix('v').unwrap_or(text)).ok()
}

enum FetchError {
    /// GitHub refused; ask nothing more until this long from now.
    Refused(TimeDelta),
    Failed(String),
}

#[derive(Default)]
struct ReleaseCache {
    /// By lowercase repository: until when, and the release if there is one.
    releases: HashMap<String, (DateTime<Utc>, Option<Release>)>,
    paused_until: Option<DateTime<Utc>>,
}

/// Reads releases from GitHub, at most once an hour per repository.
pub(crate) struct GitHubReleases {
    api_base_url: String,
    timeout: Duration,
    cache: Mutex<ReleaseCache>,
}

impl GitHubReleases {
    pub(crate) fn new(api_base_url: impl Into<String>, timeout: Duration) -> Self {
        Self {
            api_base_url: api_base_url.into(),
            timeout,
            cache: Mutex::new(ReleaseCache::default()),
        }
    }

    /// Compares the latest published release with the installed version. A
    /// failure is reported in the result, so it cannot stop other checks.
    pub(crate) async fn check_update(
        &self,
        repository: &GitHubRepository,
        addon_id: &str,
        installed_version: &str,
    ) -> AddonUpdateCheckResult {
        let mut result = AddonUpdateCheckResult {
            addon_id: addon_id.to_string(),
            update_info: AddonUpdateInfo::none_available(installed_version, installed_version),
            error: None,
        };
        let Some(installed) = parse_version(installed_version) else {
            result.error = Some(ADDON_NO_RELEASE.to_string());
            return result;
        };
        match self.latest_release(repository).await {
            Ok(Some(release)) => {
                let info = &mut result.update_info;
                info.latest_version = release.version.to_string();
                info.release_date = release.published_at.map(|date| date.to_rfc3339());
                // Build metadata does not make a version newer.
                if release.version.cmp_precedence(&installed).is_gt() {
                    info.update_available = true;
                    info.release_url = Some(repository.release_url(&release.tag));
                }
            }
            Ok(None) => result.error = Some(ADDON_NO_RELEASE.to_string()),
            Err(error) => {
                log::warn!("Release check failed for addon {addon_id}: {error}");
                result.error = Some(ADDON_RELEASE_CHECK_FAILED.to_string());
            }
        }
        result
    }

    async fn latest_release(
        &self,
        repository: &GitHubRepository,
    ) -> Result<Option<Release>, String> {
        let key = repository.slug().to_ascii_lowercase();
        let now = Utc::now();
        {
            let cache = self.lock_cache();
            if let Some((expires_at, release)) = cache.releases.get(&key) {
                if *expires_at > now {
                    return Ok(release.clone());
                }
            }
            if cache.paused_until.is_some_and(|until| until > now) {
                return Err("waiting for GitHub's rate limit to reset".to_string());
            }
        }

        // Only an answer is kept: after a failure, the next check asks again.
        match self.fetch_latest_release(repository).await {
            Ok(release) => {
                let expires_at = now + TimeDelta::minutes(CACHE_MINUTES);
                self.lock_cache()
                    .releases
                    .insert(key, (expires_at, release.clone()));
                Ok(release)
            }
            Err(FetchError::Refused(pause)) => {
                self.lock_cache().paused_until = Some(now + pause);
                Err(format!(
                    "GitHub refused the request, pausing for {} s",
                    pause.num_seconds()
                ))
            }
            Err(FetchError::Failed(error)) => Err(error),
        }
    }

    fn lock_cache(&self) -> std::sync::MutexGuard<'_, ReleaseCache> {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    async fn fetch_latest_release(
        &self,
        repository: &GitHubRepository,
    ) -> Result<Option<Release>, FetchError> {
        let failed = |error: reqwest::Error| FetchError::Failed(error.without_url().to_string());
        // A renamed or transferred repository answers with a redirect. It may
        // have a new owner, so it is not followed.
        let client = wealthfolio_http::client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(self.timeout)
            .build()
            .map_err(failed)?;
        let mut response = client
            .get(format!(
                "{}/repos/{}/releases/latest",
                self.api_base_url,
                repository.slug()
            ))
            .header(USER_AGENT, "Wealthfolio")
            .header(ACCEPT, "application/vnd.github+json")
            .send()
            .await
            .map_err(failed)?;

        let status = response.status();
        if status == StatusCode::NOT_FOUND || status.is_redirection() {
            return Ok(None);
        }
        if matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
        ) {
            return Err(FetchError::Refused(pause_after_refusal(
                response.headers(),
                Utc::now(),
            )));
        }
        if !status.is_success() {
            return Err(FetchError::Failed(format!("GitHub answered {status}")));
        }

        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(FetchError::Failed("GitHub's answer is too large".into()));
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice::<ReleaseResponse>(&body)
            .map(ReleaseResponse::into_stable_release)
            .map_err(|_| FetchError::Failed("GitHub's answer is not a release".into()))
    }
}

/// How long to wait after a 403 or 429: `Retry-After` when GitHub sends it, or
/// the time its hourly limit resets.
fn pause_after_refusal(headers: &HeaderMap, now: DateTime<Utc>) -> TimeDelta {
    let number = |name: &str| headers.get(name)?.to_str().ok()?.trim().parse::<i64>().ok();
    let seconds = number(RETRY_AFTER.as_str())
        .or_else(|| {
            (number("x-ratelimit-remaining")? == 0)
                .then(|| number("x-ratelimit-reset"))
                .flatten()
                .map(|reset| reset.saturating_sub(now.timestamp()))
        })
        .unwrap_or(MIN_PAUSE_SECS);
    TimeDelta::seconds(seconds.clamp(MIN_PAUSE_SECS, MAX_PAUSE_SECS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_github_repository_addresses() {
        for (address, slug) in [
            ("https://github.com/someone/my-addon", "someone/my-addon"),
            ("https://github.com/someone/my-addon/", "someone/my-addon"),
            (
                "https://github.com/some-one/My_Addon.js.git",
                "some-one/My_Addon.js",
            ),
            (" https://github.com/a/b ", "a/b"),
        ] {
            let repository = GitHubRepository::parse(address).expect(address);
            assert_eq!(repository.slug(), slug);
        }
        for address in [
            "",
            "someone/my-addon",
            "http://github.com/someone/my-addon",
            "https://github.com/",
            "https://github.com/someone",
            "https://github.com/someone/",
            "https://github.com//my-addon",
            "https://github.com/someone/my-addon/tree/main",
            "https://github.com/someone/my-addon//",
            "https://github.com/someone/my-addon?tab=readme",
            "https://github.com/someone/my-addon#readme",
            "https://github.com/someone/..",
            "https://github.com/../my-addon",
            "https://github.com/someone/.git",
            "https://github.com/someone/my%2Faddon",
            "https://github.com/someone/my addon",
            "https://github.com/someone/my-addon\r\nHost: evil.example",
            "https://github.com/sômeone/my-addon",
            "https://github.com.evil.example/someone/my-addon",
            "https://github.com@evil.example/someone/my-addon",
            "https://www.github.com/someone/my-addon",
            "https://gitlab.com/someone/my-addon",
            "git+https://github.com/someone/my-addon.git",
            "git@github.com:someone/my-addon.git",
        ] {
            assert!(GitHubRepository::parse(address).is_none(), "{address:?}");
        }
        let long = "a".repeat(101);
        assert!(GitHubRepository::parse(&format!("https://github.com/a/{long}")).is_none());
        assert!(GitHubRepository::parse(&format!("https://github.com/{long}/a")).is_none());
    }

    #[test]
    fn a_release_link_stays_inside_the_repository() {
        let repository = GitHubRepository::parse("https://github.com/someone/my-addon").unwrap();
        assert_eq!(
            repository.release_url("v1.2.0+build.5"),
            "https://github.com/someone/my-addon/releases/tag/v1.2.0%2Bbuild.5"
        );
        assert_eq!(
            repository.release_url("../../../evil?x#y"),
            "https://github.com/someone/my-addon/releases/tag/..%2F..%2F..%2Fevil%3Fx%23y"
        );
    }

    #[test]
    fn waits_as_long_as_github_asks_within_an_hour() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let pause = |pairs: &[(&'static str, &str)]| {
            let mut headers = HeaderMap::new();
            for (name, value) in pairs {
                headers.insert(*name, value.parse().unwrap());
            }
            pause_after_refusal(&headers, now).num_seconds()
        };
        let reset_in = |seconds: i64| (1_800_000_000 + seconds).to_string();

        assert_eq!(pause(&[("retry-after", "120")]), 120);
        assert_eq!(
            pause(&[
                ("x-ratelimit-remaining", "0"),
                ("x-ratelimit-reset", &reset_in(900)),
            ]),
            900
        );
        // The limit is not what refused this request.
        assert_eq!(
            pause(&[
                ("x-ratelimit-remaining", "12"),
                ("x-ratelimit-reset", &reset_in(900)),
            ]),
            60
        );
        assert_eq!(pause(&[]), 60);
        // A wrong clock on either side neither hammers GitHub nor blocks checks.
        for (reset, expected) in [(-500, 60), (86_400, 3600)] {
            assert_eq!(
                pause(&[
                    ("x-ratelimit-remaining", "0"),
                    ("x-ratelimit-reset", &reset_in(reset)),
                ]),
                expected
            );
        }
        assert_eq!(pause(&[("retry-after", "9223372036854775807")]), 3600);
    }
}
