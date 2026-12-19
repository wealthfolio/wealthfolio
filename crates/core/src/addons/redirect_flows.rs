//! Sign-in redirects of addons on the web build, for
//! `navigation.startRedirectFlow`.
//!
//! On the web, the provider sends the user back in a new browser tab, which
//! cannot reach the tab where the addon waits. The waiting tab registers its
//! flow here before the provider page opens; the callback page posts the
//! provider's query string here; the waiting tab then collects the result.
//!
//! Flows live in memory only. Each belongs to one authenticated web session
//! (its owner), one addon and one profile session, and expects one OAuth
//! `state`. An owner keeps one flow per addon: a new one replaces it. A flow
//! accepts one callback, hands its result out once, and expires
//! [`ADDON_REDIRECT_FLOW_TIMEOUT`] after it was last used, checked whenever it
//! is read. The waiting tab keeps its flow alive by polling it, even while its
//! dialog is open, and ends it on its own 10-minute timeout, which starts only
//! once the user confirms; a callback gets a full period to be collected, even
//! in a background tab whose polls the browser slows down. A flow whose tab
//! went away expires.
//!
//! Callbacks carry an authorization code: neither the query string, the code
//! nor the state ever appears in an error, a log line or a `Debug` output.

use super::validate_addon_id;
use serde::Serialize;
use std::{
    collections::HashMap,
    fmt,
    sync::Mutex,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub const ADDON_REDIRECT_FLOW_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Bounds memory when many web sessions start flows they never finish.
const MAX_FLOWS: usize = 256;
/// Same limit as the callback URL on desktop.
const MAX_QUERY_LENGTH: usize = 4096;
const DELIVERED_PARAMS: [&str; 4] = ["code", "state", "error", "error_description"];

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AddonRedirectError {
    #[error("Invalid sign-in redirect")]
    Invalid,
    #[error("This sign-in is no longer waiting")]
    NotFound,
    #[error("Too many sign-ins are waiting")]
    Full,
    #[error("Sign-in redirects are unavailable")]
    Unavailable,
}

pub type AddonRedirectResult<T> = Result<T, AddonRedirectError>;

/// Parsed callback handed to the addon that started the flow.
#[derive(Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AddonRedirectCallback {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_description: Option<String>,
}

impl fmt::Debug for AddonRedirectCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AddonRedirectCallback")
            .finish_non_exhaustive()
    }
}

struct Flow {
    owner: String,
    addon_id: String,
    state: String,
    scope_id: Uuid,
    /// When the flow started, was last polled while waiting, or got its callback.
    touched: Instant,
    callback: Option<AddonRedirectCallback>,
}

impl Flow {
    fn expired(&self) -> bool {
        self.touched.elapsed() >= ADDON_REDIRECT_FLOW_TIMEOUT
    }
}

/// Validates the OAuth `state` an addon expects back, as the addon host does.
fn valid_state(state: &str) -> bool {
    (16..=512).contains(&state.len())
        && state
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-'))
}

/// Reads the delivered parameters of a callback query string. A repeated
/// parameter is ambiguous, so the whole callback is refused.
fn parse_callback(query: &str) -> Option<AddonRedirectCallback> {
    if query.len() > MAX_QUERY_LENGTH {
        return None;
    }
    let mut values: [Option<String>; 4] = Default::default();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if let Some(index) = DELIVERED_PARAMS.iter().position(|name| *name == key) {
            if values[index].is_some() {
                return None;
            }
            values[index] = Some(value.into_owned());
        }
    }
    let [code, state, error, error_description] = values;
    Some(AddonRedirectCallback {
        code,
        state: state?,
        error,
        error_description,
    })
}

#[derive(Default)]
pub struct AddonRedirectFlows(Mutex<HashMap<Uuid, Flow>>);

impl AddonRedirectFlows {
    /// Registers the flow of an addon before its provider page opens,
    /// replacing the one the same owner left waiting for this addon.
    pub fn start(
        &self,
        owner: &str,
        addon_id: &str,
        state: &str,
        scope_id: Uuid,
    ) -> AddonRedirectResult<Uuid> {
        if owner.is_empty() || validate_addon_id(addon_id).is_err() || !valid_state(state) {
            return Err(AddonRedirectError::Invalid);
        }
        let mut flows = self.0.lock().map_err(|_| AddonRedirectError::Unavailable)?;
        flows.retain(|_, flow| {
            !flow.expired() && !(flow.owner == owner && flow.addon_id == addon_id)
        });
        if flows.len() >= MAX_FLOWS {
            return Err(AddonRedirectError::Full);
        }
        let id = Uuid::new_v4();
        flows.insert(
            id,
            Flow {
                owner: owner.into(),
                addon_id: addon_id.into(),
                state: state.into(),
                scope_id,
                touched: Instant::now(),
                callback: None,
            },
        );
        Ok(id)
    }

    /// Returns the callback once it arrived, then forgets the flow; `None`
    /// while it still waits, which keeps the flow alive. Only the owner and
    /// profile session that started the flow can read it.
    pub fn poll(
        &self,
        owner: &str,
        scope_id: Uuid,
        id: Uuid,
    ) -> AddonRedirectResult<Option<AddonRedirectCallback>> {
        let mut flows = self.0.lock().map_err(|_| AddonRedirectError::Unavailable)?;
        let Some(flow) = flows
            .get_mut(&id)
            .filter(|flow| flow.owner == owner && flow.scope_id == scope_id)
        else {
            return Err(AddonRedirectError::NotFound);
        };
        if flow.expired() {
            flows.remove(&id);
            return Err(AddonRedirectError::NotFound);
        }
        if flow.callback.is_none() {
            flow.touched = Instant::now();
            return Ok(None);
        }
        Ok(flows.remove(&id).and_then(|flow| flow.callback))
    }

    /// Ends a flow of this owner, whether it still waits or not.
    pub fn cancel(&self, owner: &str, id: Uuid) -> AddonRedirectResult<()> {
        let mut flows = self.0.lock().map_err(|_| AddonRedirectError::Unavailable)?;
        if flows.get(&id).is_some_and(|flow| flow.owner == owner) {
            flows.remove(&id);
        }
        Ok(())
    }

    /// Accepts the callback of the flow this owner started for this addon,
    /// when it carries the expected `state` and `is_current` confirms that the
    /// flow's profile session is still the owner's. A wrong `state` leaves the
    /// flow waiting; a profile session that changed ends it. Every refusal is
    /// the same [`AddonRedirectError::NotFound`], so a caller learns nothing
    /// about why.
    pub fn complete(
        &self,
        owner: &str,
        addon_id: &str,
        query: &str,
        is_current: impl FnOnce(Uuid) -> bool,
    ) -> AddonRedirectResult<()> {
        let callback = parse_callback(query).ok_or(AddonRedirectError::NotFound)?;
        let mut flows = self.0.lock().map_err(|_| AddonRedirectError::Unavailable)?;
        let Some((&id, flow)) = flows.iter_mut().find(|(_, flow)| {
            flow.owner == owner
                && flow.addon_id == addon_id
                && flow.callback.is_none()
                && !flow.expired()
        }) else {
            return Err(AddonRedirectError::NotFound);
        };
        // `ct_eq` stops early on a length mismatch only: states of the same
        // length are compared in full, so the time taken does not reveal how
        // much of a guessed state was right.
        if !bool::from(flow.state.as_bytes().ct_eq(callback.state.as_bytes())) {
            return Err(AddonRedirectError::NotFound);
        }
        if !is_current(flow.scope_id) {
            flows.remove(&id);
            return Err(AddonRedirectError::NotFound);
        }
        flow.callback = Some(callback);
        flow.touched = Instant::now();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = "0123456789abcdef-state";

    fn query(state: &str) -> String {
        format!("code=the-code&state={state}")
    }

    fn age(flows: &AddonRedirectFlows, id: Uuid, by: Duration) {
        let mut map = flows.0.lock().unwrap();
        let flow = map.get_mut(&id).unwrap();
        flow.touched = Instant::now() - by;
    }

    #[test]
    fn delivers_the_callback_once_to_the_owner_and_session_that_started_it() {
        let flows = AddonRedirectFlows::default();
        let scope = Uuid::new_v4();
        let id = flows.start("browser", "bank-sync", STATE, scope).unwrap();
        assert_eq!(flows.poll("browser", scope, id), Ok(None));

        flows
            .complete(
                "browser",
                "bank-sync",
                &format!("{}&error_description=a+b%21", query(STATE)),
                |current| current == scope,
            )
            .unwrap();
        // The callback is consumed: a second one is refused.
        assert_eq!(
            flows.complete("browser", "bank-sync", &query(STATE), |_| true),
            Err(AddonRedirectError::NotFound)
        );
        // Another owner or profile session cannot read the result.
        assert_eq!(
            flows.poll("other", scope, id),
            Err(AddonRedirectError::NotFound)
        );
        assert_eq!(
            flows.poll("browser", Uuid::new_v4(), id),
            Err(AddonRedirectError::NotFound)
        );

        let callback = flows.poll("browser", scope, id).unwrap().unwrap();
        assert_eq!(callback.code.as_deref(), Some("the-code"));
        assert_eq!(callback.state, STATE);
        assert_eq!(callback.error, None);
        assert_eq!(callback.error_description.as_deref(), Some("a b!"));
        // Handed out once.
        assert_eq!(
            flows.poll("browser", scope, id),
            Err(AddonRedirectError::NotFound)
        );
    }

    #[test]
    fn refuses_callbacks_that_do_not_match_the_waiting_flow() {
        let flows = AddonRedirectFlows::default();
        let scope = Uuid::new_v4();
        let id = flows.start("browser", "bank-sync", STATE, scope).unwrap();

        for (owner, addon, query) in [
            ("browser", "bank-sync", query("0123456789abcdef-other")),
            ("browser", "bank-sync", "code=the-code".to_string()),
            ("browser", "other-addon", query(STATE)),
            ("other", "bank-sync", query(STATE)),
            (
                "browser",
                "bank-sync",
                format!("{}&state={STATE}", query(STATE)),
            ),
            (
                "browser",
                "bank-sync",
                format!("{}&code=second", query(STATE)),
            ),
            (
                "browser",
                "bank-sync",
                format!("{}&pad={}", query(STATE), "a".repeat(MAX_QUERY_LENGTH)),
            ),
        ] {
            assert_eq!(
                flows.complete(owner, addon, &query, |_| true),
                Err(AddonRedirectError::NotFound)
            );
        }
        // None of them ended the flow.
        assert_eq!(flows.poll("browser", scope, id), Ok(None));
        flows
            .complete("browser", "bank-sync", &query(STATE), |_| true)
            .unwrap();
        assert!(flows.poll("browser", scope, id).unwrap().is_some());
    }

    #[test]
    fn a_changed_profile_session_ends_the_flow() {
        let flows = AddonRedirectFlows::default();
        let scope = Uuid::new_v4();
        let id = flows.start("browser", "bank-sync", STATE, scope).unwrap();
        assert_eq!(
            flows.complete("browser", "bank-sync", &query(STATE), |_| false),
            Err(AddonRedirectError::NotFound)
        );
        assert_eq!(
            flows.poll("browser", scope, id),
            Err(AddonRedirectError::NotFound)
        );
    }

    #[test]
    fn a_new_flow_replaces_the_waiting_one_of_the_same_owner_and_addon() {
        let flows = AddonRedirectFlows::default();
        let scope = Uuid::new_v4();
        let old = flows.start("browser", "bank-sync", STATE, scope).unwrap();
        let other_addon = flows.start("browser", "broker", STATE, scope).unwrap();
        let other_owner = flows.start("other", "bank-sync", STATE, scope).unwrap();
        let new = flows
            .start("browser", "bank-sync", "0123456789abcdef-newer", scope)
            .unwrap();

        assert_eq!(
            flows.poll("browser", scope, old),
            Err(AddonRedirectError::NotFound)
        );
        // The replaced flow's state is no longer accepted.
        assert_eq!(
            flows.complete("browser", "bank-sync", &query(STATE), |_| true),
            Err(AddonRedirectError::NotFound)
        );
        assert_eq!(flows.poll("browser", scope, new), Ok(None));
        assert_eq!(flows.poll("browser", scope, other_addon), Ok(None));
        assert_eq!(flows.poll("other", scope, other_owner), Ok(None));
    }

    #[test]
    fn flows_expire_ten_minutes_after_their_last_use_even_with_a_result() {
        let flows = AddonRedirectFlows::default();
        let scope = Uuid::new_v4();
        let waiting = flows.start("browser", "bank-sync", STATE, scope).unwrap();
        age(&flows, waiting, ADDON_REDIRECT_FLOW_TIMEOUT);
        assert_eq!(
            flows.complete("browser", "bank-sync", &query(STATE), |_| true),
            Err(AddonRedirectError::NotFound)
        );
        assert_eq!(
            flows.poll("browser", scope, waiting),
            Err(AddonRedirectError::NotFound)
        );

        let done = flows.start("browser", "bank-sync", STATE, scope).unwrap();
        flows
            .complete("browser", "bank-sync", &query(STATE), |_| true)
            .unwrap();
        age(&flows, done, ADDON_REDIRECT_FLOW_TIMEOUT);
        assert_eq!(
            flows.poll("browser", scope, done),
            Err(AddonRedirectError::NotFound)
        );
    }

    #[test]
    fn polling_keeps_a_flow_alive_and_a_callback_gets_a_full_period_to_be_collected() {
        let flows = AddonRedirectFlows::default();
        let scope = Uuid::new_v4();
        let id = flows.start("browser", "bank-sync", STATE, scope).unwrap();
        let almost = ADDON_REDIRECT_FLOW_TIMEOUT - Duration::from_secs(5);
        // The user read the dialog for most of the period before confirming.
        age(&flows, id, almost);
        assert_eq!(flows.poll("browser", scope, id), Ok(None));
        age(&flows, id, almost);
        flows
            .complete("browser", "bank-sync", &query(STATE), |_| true)
            .unwrap();
        // The next poll comes late, as from a background tab.
        age(&flows, id, almost);
        assert!(flows.poll("browser", scope, id).unwrap().is_some());
    }

    #[test]
    fn cancel_belongs_to_the_owner() {
        let flows = AddonRedirectFlows::default();
        let scope = Uuid::new_v4();
        let id = flows.start("browser", "bank-sync", STATE, scope).unwrap();
        flows.cancel("other", id).unwrap();
        assert_eq!(flows.poll("browser", scope, id), Ok(None));
        flows.cancel("browser", id).unwrap();
        assert_eq!(
            flows.poll("browser", scope, id),
            Err(AddonRedirectError::NotFound)
        );
    }

    #[test]
    fn start_validates_its_input_and_bounds_waiting_flows() {
        let flows = AddonRedirectFlows::default();
        let scope = Uuid::new_v4();
        for (owner, addon, state) in [
            ("", "bank-sync", STATE),
            ("browser", "../bank", STATE),
            ("browser", "Bank", STATE),
            ("browser", "bank-sync", "short"),
            ("browser", "bank-sync", "0123456789abcdef with space"),
        ] {
            assert_eq!(
                flows.start(owner, addon, state, scope),
                Err(AddonRedirectError::Invalid)
            );
        }

        let first = flows.start("owner-0", "bank-sync", STATE, scope).unwrap();
        for index in 1..MAX_FLOWS {
            flows
                .start(&format!("owner-{index}"), "bank-sync", STATE, scope)
                .unwrap();
        }
        assert_eq!(
            flows.start("one-more", "bank-sync", STATE, scope),
            Err(AddonRedirectError::Full)
        );
        // Expired flows free their place.
        age(&flows, first, ADDON_REDIRECT_FLOW_TIMEOUT);
        assert!(flows.start("one-more", "bank-sync", STATE, scope).is_ok());
    }

    #[test]
    fn debug_output_hides_the_callback() {
        let callback = parse_callback(&query(STATE)).unwrap();
        let debug = format!("{callback:?}");
        assert!(!debug.contains("the-code") && !debug.contains(STATE));
    }
}
