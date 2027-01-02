use crate::trust::{Store, valid_pin};
use anyhow::{Context, Result, bail, ensure};
use reign_client::{
    ConnectionLink, NativeClient, NativeLogin, PairingCandidate, TokenResponse, Tokens,
    TrustedServer, route,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

const SCOPES: &[&str] = &["profile", "offline_access", "remote:connect"];

fn client_id(platform: &str) -> &'static str {
    match platform {
        "iOS" | "Android" => "remote-mobile",
        _ => "remote-desktop",
    }
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

enum Stage {
    Link(ConnectionLink),
    Trust {
        address: String,
        candidate: PairingCandidate,
    },
    Consent {
        client: NativeClient,
        login: Box<NativeLogin>,
    },
}

pub(super) struct Pending {
    attempt: String,
    pub deadline: Instant,
    stage: Stage,
}

impl Pending {
    /// Scanned and pasted text are untrusted. Parse only, without network
    /// access or any changes to existing pins, until the user approves.
    pub fn inspect(raw: &str) -> Result<Self> {
        let raw = raw.trim();
        ensure!(
            raw.len() <= 2300 && raw.is_ascii(),
            "Reign 连接链接过长或编码无效"
        );
        let link = raw
            .parse::<ConnectionLink>()
            .context("无效的 Reign 连接码，请核对原始链接和完整指纹")?;
        Ok(Self {
            attempt: format!("{:032x}", rand::random::<u128>()),
            deadline: Instant::now() + Duration::from_secs(300),
            stage: Stage::Link(link),
        })
    }

    pub async fn start(platform: &str, store: &Store, cmd: &Value) -> Result<Self> {
        let id = client_id(platform);
        if let Some(offer) = cmd["offer"].as_str() {
            let pin = cmd["pin"].as_str().unwrap_or_default();
            let client = store.pair(id, Some((offer, pin)), None).await?;
            return Self::begin(client, store).await;
        }
        let address = cmd["issuer"].as_str().unwrap_or_default().trim();
        ensure!(address.len() <= 512, "服务器地址过长");
        if let Some(client) = store.known(address, id).await? {
            return Self::begin(client, store).await;
        }
        let candidate = NativeClient::discover(address)
            .await
            .context("无法读取 Reign 指纹，请检查 Route 地址和 TCP 端口")?;
        Ok(Self {
            attempt: format!("{:032x}", rand::random::<u128>()),
            deadline: Instant::now() + Duration::from_secs(300),
            stage: Stage::Trust {
                address: address.to_owned(),
                candidate,
            },
        })
    }

    pub async fn trust(self, platform: &str, store: &Store, cmd: &Value) -> Result<Self> {
        let id = client_id(platform);
        let client = match self.stage {
            Stage::Trust { candidate, .. } => {
                let pin = cmd["pin"].as_str().unwrap_or_default().trim();
                ensure!(valid_pin(pin), "请输入管理员提供的完整 64 位指纹");
                NativeClient::new(candidate.verify(pin)?, id)?
            }
            Stage::Link(ConnectionLink::Direct(link)) => store.server_link(&link, id).await?,
            Stage::Link(ConnectionLink::Device(link)) => store.device_link(&link, id).await?,
            Stage::Consent { .. } => bail!("请重新连接"),
        };
        Self::begin(client, store).await
    }

    async fn begin(client: NativeClient, store: &Store) -> Result<Self> {
        let login = client
            .begin(SCOPES)
            .await
            .context("无法发起登录，请检查 Reign 版本、服务器证书、目录和 Remote 服务状态")?;
        // A link with a matching pin can still point at an unavailable or
        // unrelated endpoint. Persist a direct address only after live login.begin.
        if !client.server().address().starts_with("route://id/")
            && let Err(e) = store.remember(client.server())
        {
            let _ = tokio::time::timeout(Duration::from_secs(3), login.cancel()).await;
            return Err(e.context("服务器信任记录不一致或无法保存，已停止登录"));
        }
        let lifetime = login.consent.expires_in.min(120);
        Ok(Self {
            attempt: format!("{:032x}", rand::random::<u128>()),
            deadline: Instant::now() + Duration::from_secs(lifetime.into()),
            stage: Stage::Consent {
                client,
                login: Box::new(login),
            },
        })
    }

    pub fn render(&self, state: &mut Value) {
        state["attempt"] = self.attempt.as_str().into();
        match &self.stage {
            Stage::Link(link) => {
                let (kind, address, pin) = match link {
                    ConnectionLink::Direct(d) => {
                        ("direct", d.address().to_owned(), d.fingerprint())
                    }
                    ConnectionLink::Device(d) => {
                        ("device", format!("route://id/{}", d.id()), d.fingerprint())
                    }
                };
                state["phase"] = "review".into();
                state["linkKind"] = kind.into();
                state["issuer"] = address.into();
                state["serverPin"] = pin.into();
            }
            Stage::Trust { address, candidate } => {
                state["phase"] = "trust".into();
                state["issuer"] = address.as_str().into();
                state["serverPin"] = candidate.fingerprint().into();
            }
            Stage::Consent { client, login } => {
                state["phase"] = "credentials".into();
                state["issuer"] = client.server().address().into();
                state["application"] = login.consent.name.as_str().into();
                state["clientId"] = login.consent.client_id.as_str().into();
                state["acceptsQuick"] = (login.consent.accepts_quick
                    && login.consent.client_id == "remote-desktop")
                    .into();
                state["permissions"] = Value::Array(
                    login
                        .consent
                        .permissions
                        .iter()
                        .map(|p| json!({"id":p.id,"label":p.label}))
                        .collect(),
                );
            }
        }
    }

    pub fn matches(&self, cmd: &Value) -> bool {
        cmd["attempt"] == self.attempt
            && Instant::now() < self.deadline
            && matches!(
                (&self.stage, cmd["type"].as_str()),
                (Stage::Trust { .. }, Some("trust"))
                    | (Stage::Link(_), Some("confirmLink"))
                    | (Stage::Consent { .. }, Some("authenticate"))
            )
    }

    pub async fn cancel(self) {
        if let Stage::Consent { login, .. } = self.stage {
            let _ = tokio::time::timeout(Duration::from_secs(3), login.cancel()).await;
        }
    }

    pub async fn approve(self, mut cmd: Value) -> Result<(Account, bool)> {
        let Stage::Consent { client, login } = self.stage else {
            bail!("请先核对指纹")
        };
        let Value::String(password) = cmd["password"].take() else {
            bail!("请输入密码")
        };
        let username = cmd["username"].as_str().unwrap_or_default().trim();
        ensure!(
            !username.is_empty() && !password.is_empty(),
            "请输入账号和密码"
        );
        let issuer = login.consent.issuer.clone();
        let can_approve =
            login.consent.accepts_quick && login.consent.client_id == "remote-desktop";
        let opt_in = cmd["allowQuick"] == true;
        ensure!(!opt_in || can_approve, "当前登录不支持审批快捷登录");
        let tokens = if opt_in {
            login.approve_with_quick_login(username, password).await
        } else {
            login.approve(username, password).await
        }
        .context("登录未完成，请检查账号、密码或授权有效期后重新连接")?;
        let until = now() + tokens.expires_in().unwrap_or_default().as_secs();
        let result = client.profile(&tokens).await;
        let Ok(profile) = result else {
            let _ = client.revoke(&tokens).await;
            bail!("无法通过 Route 核对 Reign 身份");
        };
        if profile.issuer != issuer || tokens.refresh_token().is_none() || until <= now() + 15 {
            let _ = client.revoke(&tokens).await;
            bail!("Reign 身份或授权与登录请求不一致");
        }
        Ok((
            Account {
                client,
                can_approve,
                quick_refresh: None,
                user: profile.username,
                scope: (profile.issuer, profile.sub),
                incoming: None,
                broadcast: false,
                tokens: Some(tokens),
                until,
            },
            opt_in,
        ))
    }
}

// Private iOS App Group socket only. The extension never gets a refresh
// token or a device private key. It reopens paired IDs via the shared store.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Transfer {
    server: TrustedServer,
    access: String,
    until: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incoming: Option<crate::devices::Incoming>,
}

impl Transfer {
    pub fn encode(&self) -> Option<String> {
        (self.until > now() + 15).then(|| serde_json::to_string(self).unwrap())
    }
}

pub(super) struct Account {
    pub can_approve: bool,
    quick_refresh: Option<tokio::sync::mpsc::Sender<Tokens>>,
    pub user: String,
    pub scope: (String, String),
    broadcast: bool,
    pub incoming: Option<crate::devices::Incoming>,
    client: NativeClient,
    tokens: Option<Tokens>,
    until: u64,
}

impl Account {
    // The SDK keeps a separate authenticated Route channel for the publisher.
    // Only the account driver may rotate the refresh token.
    fn access_only(&self) -> Result<Tokens> {
        let mut proof = self.tokens()?.clone();
        proof.set_refresh_token(None);
        Ok(proof)
    }

    pub fn quick_channel(
        &mut self,
    ) -> Result<(NativeClient, Tokens, tokio::sync::mpsc::Receiver<Tokens>)> {
        ensure!(self.can_approve && self.primary(), "当前授权不允许快捷登录");
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        self.quick_refresh = Some(tx);
        Ok((self.client.clone(), self.access_only()?, rx))
    }

    pub fn address(&self) -> &str {
        self.client.server().address()
    }

    pub fn invalidated(&self) -> bool {
        self.tokens.is_none()
    }

    pub fn listed(&self) -> bool {
        !self.broadcast
    }

    pub fn primary(&self) -> bool {
        self.tokens
            .as_ref()
            .is_some_and(|t| t.refresh_token().is_some())
    }

    pub fn export(&self) -> Option<Transfer> {
        Some(Transfer {
            server: self.client.server().clone(),
            access: self.tokens.as_ref()?.access_token().secret().clone(),
            until: self.until,
            incoming: None,
        })
    }

    pub async fn import(platform: &str, store: &Store, text: &str) -> Result<Self> {
        let t: Transfer = serde_json::from_str(text).context("无效的临时授权")?;
        // A production upload extension must be answering a pending request.
        // Only the isolated, in-memory integration client has no store.
        ensure!(
            t.incoming.is_some() || store.0.is_none(),
            "没有待确认的观看请求"
        );
        let remaining = t.until.saturating_sub(now());
        ensure!(
            (11..=910).contains(&remaining),
            "临时授权已过期，请重新登录"
        );
        let id = client_id(platform);
        let client = if t.server.address().starts_with("route://id/") {
            let client = store.pair(id, None, Some(t.server.address())).await?;
            ensure!(
                client.server().fingerprint() == t.server.fingerprint(),
                "配对服务器已更改"
            );
            client
        } else {
            NativeClient::new(t.server, id)?
        };
        let tokens: Tokens = serde_json::from_value(json!({
            "access_token":t.access,"token_type":"Bearer","expires_in":remaining
        }))?;
        let profile = client.profile(&tokens).await.context("无法核对临时授权")?;
        Ok(Self {
            client,
            user: profile.username,
            can_approve: false,
            quick_refresh: None,
            scope: (profile.issuer, profile.sub),
            broadcast: t.incoming.is_some(),
            incoming: t.incoming,
            tokens: Some(tokens),
            until: t.until,
        })
    }

    fn tokens(&self) -> Result<&Tokens> {
        self.tokens.as_ref().context("授权已失效，请重新登录")
    }

    // Retire a refresh token before dispatch. Cancellation or a lost response
    // must never allow the old token to be submitted a second time.
    async fn refresh(&mut self) -> Result<()> {
        let tokens = self.tokens.take().context("请重新登录")?;
        let refresh = tokens.refresh_token().context("请重新登录")?;
        let fresh = self
            .client
            .refresh(refresh.secret())
            .await
            .context("Reign 授权续期失败，请重新登录")?;
        self.until = now() + fresh.expires_in().unwrap_or_default().as_secs();
        ensure!(
            fresh.refresh_token().is_some() && self.until > now() + 65,
            "请重新登录"
        );
        self.tokens = Some(fresh);
        if let Some(tx) = &self.quick_refresh
            && (tx.is_closed() || tx.try_send(self.access_only()?).is_err())
        {
            self.quick_refresh = None;
        }
        Ok(())
    }

    pub async fn connect(&mut self) -> Result<route::Connection> {
        if self.until < now() + 780 && self.tokens()?.refresh_token().is_some() {
            self.refresh().await?;
        }
        self.client.connect(self.tokens()?).await
    }

    pub fn observation(&self, conn: &route::Connection) -> Option<crate::session::Observation> {
        // Only the current Reign connection can supply the destination.
        // Never take a host, credentials or a trust anchor from the peer.
        let endpoint = conn.peer().address;
        if endpoint.ip().is_unspecified() || endpoint.ip().is_multicast() || endpoint.port() == 0 {
            return None;
        }
        Some(crate::session::Observation {
            endpoint,
            signal: conn.session_id().to_owned(),
            roots: self.client.address_config().ok()?.trust,
            credentials: route::Credentials::new(
                "reign-access",
                self.tokens().ok()?.access_token().secret().as_bytes(),
            ),
        })
    }

    pub async fn renew(&mut self, conn: &route::Connection) -> Result<()> {
        loop {
            if self.tokens()?.refresh_token().is_none() {
                return std::future::pending().await;
            }
            let delay = self.until.saturating_sub(now() + 65);
            ensure!(delay > 0, "授权即将到期，请重新登录");
            tokio::time::sleep(Duration::from_secs(delay)).await;
            self.refresh().await?;
            self.client
                .reauthenticate(conn, self.tokens()?)
                .await
                .context("Reign 已终止授权，停止共享")?;
        }
    }

    pub async fn logout(&self) -> Result<()> {
        self.client.revoke(self.tokens()?).await
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;
    #[test]
    fn scan_or_paste_requires_separate_source_confirmation() {
        let pin = "abcd".repeat(16);
        let raw = format!("route://EXAMPLE.org#sha256={pin}");
        let pending = Pending::inspect(&raw).unwrap();
        let mut state = json!({});
        pending.render(&mut state);
        assert_eq!(state["phase"], "review");
        assert_eq!(state["issuer"], "route://example.org:8788");
        assert_eq!(state["serverPin"], pin);
        assert!(!state.to_string().contains(&raw));
        assert!(!pending.matches(&json!({"type":"authenticate","attempt":state["attempt"]})));
        assert!(!pending.matches(&json!({"type":"confirmLink","attempt":"expired"})));
        assert!(pending.matches(&json!({"type":"confirmLink","attempt":state["attempt"]})));
        for bad in [
            "route://host",
            "route://host#unexpected",
            "https://host",
            "route://user@host",
            "route://host#sha256=00",
            &format!("{raw}#extra"),
            &"a".repeat(2301),
        ] {
            assert!(Pending::inspect(bad).is_err());
        }
    }
}
