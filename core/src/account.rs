use crate::Ui;
use anyhow::{Context, Result, ensure};
use reign_client::route;
use reign_client::{ReignClient, TokenResponse, Tokens};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

const SCOPES: &[&str] = &["profile", "offline_access", "remote:connect"];

fn client(issuer: &str, platform: &str) -> Result<ReignClient> {
    let id = match platform {
        "iOS" | "Android" => "remote-mobile",
        _ => "remote-desktop",
    };
    ReignClient::new(issuer, id)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Transfer {
    issuer: String,
    access: String,
    until: u64,
}

impl Transfer {
    pub fn encode(&self) -> Option<String> {
        (self.until > now() + 15).then(|| serde_json::to_string(self).unwrap())
    }
}

pub(super) struct Account {
    pub issuer: String,
    pub user: String,
    client: ReignClient,
    tokens: Tokens,
    until: u64,
}

impl Account {
    pub async fn login(platform: &str, issuer: &str, ui: &Ui) -> Result<Self> {
        let client = client(issuer, platform)?;
        let tokens = client
            .browser_login(SCOPES, |url| ui.event(json!({"type":"openUrl","url":url})))
            .await
            .context("登录未完成，请检查 Reign 地址、服务安装和浏览器授权")?;
        let until = now() + tokens.expires_in().unwrap_or_default().as_secs();
        Self::verify(client, issuer.into(), tokens, until).await
    }

    async fn verify(
        client: ReignClient,
        issuer: String,
        tokens: Tokens,
        until: u64,
    ) -> Result<Self> {
        let profile = client
            .profile(&tokens)
            .await
            .context("无法通过 Route 核对 Reign 身份")?;
        Ok(Self {
            client,
            issuer,
            user: profile.username,
            tokens,
            until,
        })
    }

    pub fn export(&self) -> Transfer {
        Transfer {
            issuer: self.issuer.clone(),
            access: self.tokens.access_token().secret().clone(),
            until: self.until,
        }
    }

    pub async fn import(platform: &str, text: &str) -> Result<Self> {
        let t: Transfer = serde_json::from_str(text).context("无效的临时授权")?;
        ensure!(
            t.until > now() + 10 && t.until <= now() + 910,
            "临时授权已过期，请重新登录"
        );
        let client = client(&t.issuer, platform)?;
        let tokens: Tokens = serde_json::from_value(json!({
            "access_token":t.access,"token_type":"Bearer","expires_in":t.until - now()
        }))?;
        Self::verify(client, t.issuer, tokens, t.until).await
    }

    pub async fn connect(&mut self) -> Result<route::Connection> {
        // Start with enough time for pairing and both users to approve.
        if self.until < now() + 780
            && let Some(refresh) = self.tokens.refresh_token()
        {
            let next = self.client.refresh(refresh.secret()).await?;
            self.until = now() + next.expires_in().unwrap_or_default().as_secs();
            self.tokens = next;
        }
        self.client.connect(&self.tokens).await
    }

    /// Renew the same grant in place. An iOS upload extension only receives
    /// a short-lived access token and cannot renew on the user's behalf.
    pub async fn renew(&mut self, conn: &route::Connection) -> Result<()> {
        loop {
            let Some(refresh) = self.tokens.refresh_token() else {
                return std::future::pending().await;
            };
            let delay = self.until.saturating_sub(now() + 65);
            ensure!(delay > 0, "授权即将到期，请重新登录");
            tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
            let next = self
                .client
                .refresh(refresh.secret())
                .await
                .context("Reign 授权续期失败，请重新登录")?;
            self.until = now() + next.expires_in().unwrap_or_default().as_secs();
            self.tokens = next;
            let credentials = route::Credentials::new(
                "reign-access",
                self.tokens.access_token().secret().as_bytes(),
            );
            conn.reauthenticate(credentials)
                .await
                .context("Reign 已终止授权，停止共享")?;
        }
    }

    pub async fn logout(&self) -> Result<()> {
        self.client.revoke(&self.tokens).await
    }
}
