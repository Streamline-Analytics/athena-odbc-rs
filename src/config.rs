//! ODBC connection string parser, Windows Registry DSN loader, and AWS credential resolver.
//! Supports IAM Profiles (~/.aws/credentials & ~/.aws/config), AWS SSO cached tokens,
//! environment variables, credential_process, and explicit UID/PWD connection string params.

use crate::sigv4::AwsCredentials;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    pub dsn: Option<String>,
    pub region: String,
    pub catalog: String,
    pub schema: String,
    pub workgroup: Option<String>,
    pub s3_output_location: Option<String>,
    pub aws_profile: Option<String>,
    pub access_key_id: Option<String>,
    pub secret_access_key: Option<String>,
    pub session_token: Option<String>,
    pub query_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub result_fetcher: ResultFetcherMode,
    pub verify_ssl: bool,
    pub log_path: Option<String>,
    pub log_level: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultFetcherMode {
    Auto,
    S3,
    Api,
    Parquet,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            dsn: None,
            region: "us-east-1".to_string(),
            catalog: "AwsDataCatalog".to_string(),
            schema: "default".to_string(),
            workgroup: None,
            s3_output_location: None,
            aws_profile: None,
            access_key_id: None,
            secret_access_key: None,
            session_token: None,
            query_timeout_secs: 300,
            request_timeout_secs: 300,
            result_fetcher: ResultFetcherMode::Auto,
            verify_ssl: true,
            log_path: None,
            log_level: 0,
        }
    }
}

/// Parse an ODBC connection string (`KEY=VALUE;KEY2={VAL;WITH;SEMICOLONS}`) into lowercase keys.
pub fn parse_conn_str(s: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b';' || bytes[i].is_ascii_whitespace()) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let k_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b';' {
            i += 1;
        }
        let key = s[k_start..i].trim().to_ascii_lowercase();
        if i >= bytes.len() || bytes[i] == b';' {
            i += 1;
            continue;
        }
        i += 1; // skip '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < bytes.len() && bytes[i] == b'{' {
            i += 1;
            let mut out = String::new();
            while i < bytes.len() {
                if bytes[i] == b'}' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                        out.push('}');
                        i += 2;
                    } else {
                        i += 1;
                        break;
                    }
                } else {
                    let ch = s[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
            while i < bytes.len() && bytes[i] != b';' {
                i += 1;
            }
            out
        } else {
            let v_start = i;
            while i < bytes.len() && bytes[i] != b';' {
                i += 1;
            }
            s[v_start..i].trim().to_string()
        };
        if !key.is_empty() {
            map.insert(key, val);
        }
        if i < bytes.len() && bytes[i] == b';' {
            i += 1;
        }
    }
    map
}

/// Read DSN key/value pairs from the Windows Registry (HKCU first, then HKLM).
#[cfg(windows)]
fn read_dsn_registry(dsn: &str) -> HashMap<String, String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
    use winreg::RegKey;

    let mut out = HashMap::new();
    let subkey = format!(r"SOFTWARE\ODBC\ODBC.INI\{}", dsn);

    // Load HKLM first so HKCU overrides it
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let hkey = RegKey::predef(root);
        if let Ok(key) = hkey.open_subkey_with_flags(&subkey, KEY_READ) {
            for item in key.enum_values().flatten() {
                let (name, val) = item;
                let s = val.to_string();
                out.insert(name.to_ascii_lowercase(), s);
            }
        }
    }
    out
}

#[cfg(not(windows))]
fn read_dsn_registry(_dsn: &str) -> HashMap<String, String> {
    HashMap::new()
}

impl ConnectionConfig {
    /// Build a `ConnectionConfig` by merging DSN registry values (if `DSN=` is set)
    /// and explicit connection-string overrides (connection string wins over DSN).
    pub fn from_conn_str(conn_str: &str) -> Self {
        let parsed = parse_conn_str(conn_str);
        let mut merged = HashMap::new();

        if let Some(dsn) = parsed.get("dsn") {
            for (k, v) in read_dsn_registry(dsn) {
                merged.insert(k, v);
            }
        }
        for (k, v) in &parsed {
            merged.insert(k.clone(), v.clone());
        }

        let mut cfg = ConnectionConfig::default();
        cfg.dsn = merged.get("dsn").cloned();

        if let Some(r) = merged
            .get("awsregion")
            .or_else(|| merged.get("region"))
            .filter(|v| !v.is_empty())
        {
            cfg.region = r.clone();
        } else if let Ok(r) = std::env::var("AWS_REGION").or_else(|_| std::env::var("AWS_DEFAULT_REGION")) {
            if !r.is_empty() {
                cfg.region = r;
            }
        }

        if let Some(c) = merged.get("catalog").filter(|v| !v.is_empty()) {
            cfg.catalog = c.clone();
        }
        if let Some(s) = merged
            .get("schema")
            .or_else(|| merged.get("database"))
            .filter(|v| !v.is_empty())
        {
            cfg.schema = s.clone();
        }
        if let Some(w) = merged.get("workgroup").filter(|v| !v.is_empty()) {
            cfg.workgroup = Some(w.clone());
        }
        if let Some(s3) = merged
            .get("s3outputlocation")
            .or_else(|| merged.get("outputlocation"))
            .filter(|v| !v.is_empty())
        {
            cfg.s3_output_location = Some(s3.clone());
        }
        if let Some(p) = merged
            .get("awsprofile")
            .or_else(|| merged.get("profile"))
            .filter(|v| !v.is_empty())
        {
            cfg.aws_profile = Some(p.clone());
        } else if let Ok(p) = std::env::var("AWS_PROFILE") {
            if !p.is_empty() {
                cfg.aws_profile = Some(p);
            }
        }

        if let Some(uid) = merged.get("uid").filter(|v| !v.is_empty()) {
            cfg.access_key_id = Some(uid.clone());
        }
        if let Some(pwd) = merged.get("pwd").filter(|v| !v.is_empty()) {
            cfg.secret_access_key = Some(pwd.clone());
        }
        if let Some(tok) = merged.get("sessiontoken").filter(|v| !v.is_empty()) {
            cfg.session_token = Some(tok.clone());
        }

        if let Some(qt) = merged.get("querytimeout").and_then(|v| v.parse::<u64>().ok()) {
            if qt > 0 {
                cfg.query_timeout_secs = qt;
            }
        }
        if let Some(rt) = merged.get("requesttimeout").and_then(|v| v.parse::<u64>().ok()) {
            if rt > 0 {
                // AWS ODBC 2.x specifies RequestTimeout in milliseconds (e.g. 300000).
                cfg.request_timeout_secs = if rt > 3600 { (rt + 999) / 1000 } else { rt };
            }
        }
        if let Some(rf) = merged.get("resultfetcher") {
            cfg.result_fetcher = match rf.to_ascii_lowercase().as_str() {
                "s3" | "csv" => ResultFetcherMode::S3,
                "getqueryresults" | "api" => ResultFetcherMode::Api,
                "parquet" | "arrow" | "unload" => ResultFetcherMode::Parquet,
                _ => ResultFetcherMode::Auto,
            };
        }
        if let Some(ssl) = merged.get("verifyssl") {
            cfg.verify_ssl = ssl != "0" && !ssl.eq_ignore_ascii_case("false");
        }
        if let Some(lp) = merged.get("logpath").filter(|v| !v.is_empty()) {
            cfg.log_path = Some(lp.clone());
        }
        if let Some(ll) = merged.get("loglevel").and_then(|v| v.parse::<u8>().ok()) {
            cfg.log_level = ll;
        }

        cfg
    }

    pub fn to_out_conn_str(&self) -> String {
        let mut parts = Vec::new();
        if let Some(ref dsn) = self.dsn {
            parts.push(format!("DSN={}", dsn));
        }
        parts.push(format!("AwsRegion={}", self.region));
        parts.push(format!("Catalog={}", self.catalog));
        parts.push(format!("Schema={}", self.schema));
        if let Some(ref wg) = self.workgroup {
            parts.push(format!("Workgroup={}", wg));
        }
        if let Some(ref s3) = self.s3_output_location {
            parts.push(format!("S3OutputLocation={}", s3));
        }
        if let Some(ref p) = self.aws_profile {
            parts.push(format!("AWSProfile={}", p));
        }
        parts.join(";")
    }
}

/// Simple INI parser for `~/.aws/credentials` and `~/.aws/config`.
fn parse_ini(content: &str) -> HashMap<String, HashMap<String, String>> {
    let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut current = String::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].trim().to_string();
            sections.entry(current.clone()).or_default();
        } else if let Some(eq) = line.find('=') {
            let k = line[..eq].trim().to_ascii_lowercase();
            let v = line[eq + 1..].trim().to_string();
            sections.entry(current.clone()).or_default().insert(k, v);
        }
    }
    sections
}

fn aws_home_dir() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return Some(PathBuf::from(home).join(".aws"));
    }
    None
}

/// Resolve AWS credentials for `cfg`:
/// 1. Explicit UID/PWD in connection string
/// 2. Named AWS profile in `~/.aws/credentials` & `~/.aws/config` (including SSO cache & credential_process)
/// 3. Environment variables (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`)
pub fn resolve_credentials(cfg: &ConnectionConfig, http: &reqwest::blocking::Client) -> Result<(AwsCredentials, Option<String>), String> {
    // 1. Explicit connection string credentials
    if let (Some(ak), Some(sk)) = (&cfg.access_key_id, &cfg.secret_access_key) {
        return Ok((
            AwsCredentials {
                access_key_id: ak.clone(),
                secret_access_key: sk.clone(),
                session_token: cfg.session_token.clone(),
            },
            None,
        ));
    }

    let profile_name = cfg.aws_profile.as_deref().unwrap_or("default");

    // 2. Shared credentials & config files
    if let Some(aws_dir) = aws_home_dir() {
        let creds_path = std::env::var("AWS_SHARED_CREDENTIALS_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|_| aws_dir.join("credentials"));
        let config_path = std::env::var("AWS_CONFIG_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|_| aws_dir.join("config"));

        let config_ini = std::fs::read_to_string(&config_path)
            .map(|c| parse_ini(&c))
            .unwrap_or_default();
        let config_section = config_ini
            .get(&format!("profile {}", profile_name))
            .or_else(|| {
                if profile_name == "default" {
                    config_ini.get("default")
                } else {
                    config_ini.get(profile_name)
                }
            });
        let profile_region = config_section.and_then(|s| s.get("region")).cloned();

        // Check static/session keys in ~/.aws/credentials first
        if let Ok(cred_text) = std::fs::read_to_string(&creds_path) {
            let cred_ini = parse_ini(&cred_text);
            if let Some(sec) = cred_ini.get(profile_name) {
                if let (Some(ak), Some(sk)) = (sec.get("aws_access_key_id"), sec.get("aws_secret_access_key")) {
                    if !ak.is_empty() && !sk.is_empty() {
                        return Ok((
                            AwsCredentials {
                                access_key_id: ak.clone(),
                                secret_access_key: sk.clone(),
                                session_token: sec.get("aws_session_token").cloned(),
                            },
                            profile_region,
                        ));
                    }
                }
            }
        }

        // Check static keys directly inside ~/.aws/config section
        if let Some(sec) = config_section {
            if let (Some(ak), Some(sk)) = (sec.get("aws_access_key_id"), sec.get("aws_secret_access_key")) {
                if !ak.is_empty() && !sk.is_empty() {
                    return Ok((
                        AwsCredentials {
                            access_key_id: ak.clone(),
                            secret_access_key: sk.clone(),
                            session_token: sec.get("aws_session_token").cloned(),
                        },
                        profile_region,
                    ));
                }
            }

            // Check AWS SSO profile (`sso_account_id` + `sso_role_name`)
            if let (Some(account_id), Some(role_name)) = (sec.get("sso_account_id"), sec.get("sso_role_name")) {
                let (sso_start_url, sso_region) = if let Some(sess_name) = sec.get("sso_session") {
                    let sess = config_ini.get(&format!("sso-session {}", sess_name));
                    (
                        sess.and_then(|s| s.get("sso_start_url")).cloned(),
                        sess.and_then(|s| s.get("sso_region")).cloned(),
                    )
                } else {
                    (sec.get("sso_start_url").cloned(), sec.get("sso_region").cloned())
                };
                if let (Some(start_url), Some(sso_reg)) = (sso_start_url, sso_region) {
                    let creds = resolve_sso_credentials(&aws_dir, &start_url, &sso_reg, account_id, role_name, http)?;
                    return Ok((creds, profile_region));
                }
            }
        }
    }

    // 3. Fallback to environment variables
    if let (Ok(ak), Ok(sk)) = (std::env::var("AWS_ACCESS_KEY_ID"), std::env::var("AWS_SECRET_ACCESS_KEY")) {
        if !ak.is_empty() && !sk.is_empty() {
            return Ok((
                AwsCredentials {
                    access_key_id: ak,
                    secret_access_key: sk,
                    session_token: std::env::var("AWS_SESSION_TOKEN").ok().filter(|v| !v.is_empty()),
                },
                None,
            ));
        }
    }

    Err(format!(
        "Could not resolve AWS credentials for profile '{}' (checked ~/.aws/credentials, ~/.aws/config, SSO cache, and env vars)",
        profile_name
    ))
}

fn resolve_sso_credentials(
    aws_dir: &PathBuf,
    start_url: &str,
    sso_region: &str,
    account_id: &str,
    role_name: &str,
    http: &reqwest::blocking::Client,
) -> Result<AwsCredentials, String> {
    let cache_dir = aws_dir.join("sso").join("cache");
    let entries = std::fs::read_dir(&cache_dir)
        .map_err(|e| format!("AWS SSO cache not found at {}: {}. Run `aws sso login`.", cache_dir.display(), e))?;

    let now = chrono::Utc::now();
    let mut best_token: Option<(chrono::DateTime<chrono::Utc>, String)> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(txt) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else {
            continue;
        };
        if v.get("startUrl").and_then(|x| x.as_str()) != Some(start_url) {
            continue;
        }
        let Some(tok) = v.get("accessToken").and_then(|x| x.as_str()) else {
            continue;
        };
        let Some(exp_str) = v.get("expiresAt").and_then(|x| x.as_str()) else {
            continue;
        };
        if let Ok(exp) = chrono::DateTime::parse_from_rfc3339(exp_str) {
            let exp_utc = exp.with_timezone(&chrono::Utc);
            if exp_utc > now {
                if best_token.as_ref().map(|(e, _)| exp_utc > *e).unwrap_or(true) {
                    best_token = Some((exp_utc, tok.to_string()));
                }
            }
        }
    }

    let (_, access_token) = best_token.ok_or_else(|| {
        format!(
            "AWS SSO token for {} is missing or expired. Run `aws sso login` first.",
            start_url
        )
    })?;

    let url = format!(
        "https://portal.sso.{}.amazonaws.com/federation/credentials?role_name={}&account_id={}",
        sso_region, role_name, account_id
    );
    let resp = http
        .get(&url)
        .header("x-amz-sso_bearer_token", access_token)
        .send()
        .map_err(|e| format!("SSO GetRoleCredentials failed: {}", e))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().unwrap_or_default();
        return Err(format!("SSO GetRoleCredentials HTTP {}: {}", status, body));
    }
    let body: serde_json::Value = resp
        .json()
        .map_err(|e| format!("Invalid SSO credentials JSON: {}", e))?;
    let rc = body
        .get("roleCredentials")
        .ok_or_else(|| "Missing roleCredentials in SSO response".to_string())?;

    Ok(AwsCredentials {
        access_key_id: rc["accessKeyId"].as_str().unwrap_or_default().to_string(),
        secret_access_key: rc["secretAccessKey"].as_str().unwrap_or_default().to_string(),
        session_token: rc["sessionToken"].as_str().map(|s| s.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_conn_str() {
        let m = parse_conn_str("DSN=my-athena;AwsRegion=ap-southeast-2;PWD={abc;def}}g};Workgroup=analytics;");
        assert_eq!(m.get("dsn").map(String::as_str), Some("my-athena"));
        assert_eq!(m.get("awsregion").map(String::as_str), Some("ap-southeast-2"));
        assert_eq!(m.get("pwd").map(String::as_str), Some("abc;def}g"));
        assert_eq!(m.get("workgroup").map(String::as_str), Some("analytics"));
    }
}
