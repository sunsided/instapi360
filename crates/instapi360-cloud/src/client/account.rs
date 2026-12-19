//! Account endpoints on the openapi host: profile and session renewal.

use reqwest::Method;
use serde_json::Value;

use super::Client;
use crate::error::Result;
use crate::jwt::jwt_exp;
use crate::model::Profile;
use crate::parse::as_str;
use crate::session::Session;

impl Client {
    /// Fetch the authenticated profile
    /// (`GET openapi-*/account/v2/getProfile`). The account API lives on the
    /// openapi host; `data` nests the profile under `account`.
    pub async fn profile(&self, session: &Session) -> Result<Profile> {
        let url = format!("{}/account/v2/getProfile", self.base);
        let raw: Value = self
            .request(Method::GET, &url, Some(session), &[], None)
            .await?;
        let obj = raw.get("account").unwrap_or(&raw);
        // Parse leniently — the account object carries overlapping name-ish keys
        // (name/nickname/…) that trip serde's alias de-dup, so pick by hand.
        Ok(Profile {
            user_id: as_str(obj, &["userId", "ins_user_id", "id", "accountId", "openId"]),
            email: as_str(obj, &["userEmail", "email", "bindEmail"]),
            name: as_str(
                obj,
                &["nickName", "nickname", "userName", "username", "name"],
            ),
        })
    }

    /// Renew the session (`GET openapi-*/account/v2/refreshToken`).
    ///
    /// The current token authenticates the call and the API mints a fresh one
    /// in `data.token` — no separate refresh token is required, so a session can
    /// be rolled forward indefinitely as long as it is renewed before it lapses.
    pub async fn refresh(&self, session: &Session) -> Result<Session> {
        #[derive(serde::Deserialize)]
        struct RefreshData {
            token: String,
        }
        let url = format!("{}/account/v2/refreshToken", self.base);
        let d: RefreshData = self
            .request(Method::GET, &url, Some(session), &[], None)
            .await?;
        let expires_at = jwt_exp(&d.token);
        Ok(Session {
            user_token: d.token,
            expires_at,
            user_id: session.user_id.clone(),
        })
    }
}
