use crate::trust::{Store, valid_pin};
use anyhow::{Context, Result, bail, ensure};
use reign_client::{
    NativeClient, NativeLogin, PairingCandidate, TokenResponse, Tokens, TrustedServer, route,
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

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

enum Stage {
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
    pub async fn start(platform: &str, store: &Store, cmd: &Value) -> Result<Self> {
        let id = client_id(platform);
        if let Some(offer) = cmd["offer"].as_str() {
            let pin = cmd["pin"].as_str().unwrap_or_default();
            let client = store.pair(id, Some((offer, pin)), None).await?;
            return Self::begin(client).await;
        }
        let address = cmd["issuer"].as_str().unwrap_or_default().trim();
        ensure!(address.len() <= 512, "服务器地址过长");
        if let Some(client) = store.known(address, id).await? {
            return Self::begin(client).await;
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
        let Stage::Trust { candidate, .. } = self.stage else {
            bail!("请重新连接")
        };
        let pin = cmd["pin"].as_str().unwrap_or_default().trim();
        ensure!(valid_pin(pin), "请输入管理员提供的完整 64 位指纹");
        let trusted = candidate.verify(pin)?;
        let client = NativeClient::new(trusted, client_id(platform))?;
        store
            .remember(client.server())
            .context("无法保存服务器信任记录，已停止登录")?;
        Self::begin(client).await
    }

    async fn begin(client: NativeClient) -> Result<Self> {
        let login = client
            .begin(SCOPES)
            .await
            .context("无法发起登录，请检查 Reign 版本、服务器证书、目录和 Remote 服务状态")?;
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
                    | (Stage::Consent { .. }, Some("authenticate"))
            )
    }

    pub async fn cancel(self) {
        if let Stage::Consent { login, .. } = self.stage {
            let _ = tokio::time::timeout(Duration::from_secs(3), login.cancel()).await;
        }
    }

    pub async fn approve(self, mut cmd: Value) -> Result<Account> {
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
        let tokens = login
            .approve(username, password)
            .await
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
        Ok(Account {
            client,
            user: profile.username,
            tokens: Some(tokens),
            until,
        })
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
}

impl Transfer {
    pub fn encode(&self) -> Option<String> {
        (self.until > now() + 15).then(|| serde_json::to_string(self).unwrap())
    }
}

pub(super) struct Account {
    pub user: String,
    client: NativeClient,
    tokens: Option<Tokens>,
    until: u64,
}

impl Account {
    pub fn address(&self) -> &str {
        self.client.server().address()
    }

    pub fn invalidated(&self) -> bool {
        self.tokens.is_none()
    }

    pub fn export(&self) -> Option<Transfer> {
        Some(Transfer {
            server: self.client.server().clone(),
            access: self.tokens.as_ref()?.access_token().secret().clone(),
            until: self.until,
        })
    }

    pub async fn import(platform: &str, store: &Store, text: &str) -> Result<Self> {
        let t: Transfer = serde_json::from_str(text).context("无效的临时授权")?;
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
        Ok(())
    }

    pub async fn connect(&mut self) -> Result<route::Connection> {
        if self.until < now() + 780 && self.tokens()?.refresh_token().is_some() {
            self.refresh().await?;
        }
        self.client.connect(self.tokens()?).await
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
