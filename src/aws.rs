//! AWS Athena, Glue, and S3 HTTP client using pure-Rust SigV4 + reqwest (Windows Schannel TLS).

use crate::config::ConnectionConfig;
use crate::sigv4::{encode_query, encode_s3_path, sign_request, AwsCredentials};
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct AthenaColumnInfo {
    pub catalog_name: String,
    pub schema_name: String,
    pub table_name: String,
    pub name: String,
    pub label: String,
    pub data_type: String,
    pub precision: i32,
    pub scale: i32,
    pub nullable: String,
    pub case_sensitive: bool,
}

#[derive(Debug, Clone)]
pub struct QueryExecutionInfo {
    pub query_execution_id: String,
    pub output_location: Option<String>,
    pub statement_type: String,
    pub data_scanned_bytes: i64,
    pub engine_execution_time_ms: i64,
}

#[derive(Debug, Clone)]
pub struct GlueTableInfo {
    pub database: String,
    pub name: String,
    pub table_type: String,
    pub description: String,
    pub columns: Vec<(String, String, String)>, // (name, type, comment)
}

pub struct AthenaClient {
    pub http: Client,
    pub config: ConnectionConfig,
    pub creds: AwsCredentials,
}

impl AthenaClient {
    pub fn connect(mut config: ConnectionConfig) -> Result<Self, String> {
        let http = Client::builder()
            .danger_accept_invalid_certs(!config.verify_ssl)
            .timeout(Duration::from_secs(config.request_timeout_secs.max(30)))
            .connect_timeout(Duration::from_secs(30))
            .pool_idle_timeout(Duration::from_secs(90))
            .user_agent("AthenaOdbcRust/0.1.0")
            .build()
            .map_err(|e| format!("Failed to initialize HTTP/TLS client: {}", e))?;

        let (creds, profile_region) = crate::config::resolve_credentials(&config, &http)?;
        if config.region == "us-east-1" {
            if let Some(pr) = profile_region {
                if !pr.is_empty() {
                    config.region = pr;
                }
            }
        }

        Ok(Self {
            http,
            config,
            creds,
        })
    }

    fn post_aws_json(
        &self,
        service: &str,
        target: &str,
        content_type: &str,
        body: &Value,
    ) -> Result<Value, String> {
        let host = format!("{}.{}.amazonaws.com", service, self.config.region);
        let url = format!("https://{}/", host);
        let payload = serde_json::to_vec(body)
            .map_err(|e| format!("Failed to serialize AWS JSON request: {}", e))?;

        let signed = sign_request(
            &self.creds,
            "POST",
            &host,
            "/",
            "",
            &self.config.region,
            service,
            &[("content-type", content_type), ("x-amz-target", target)],
            &payload,
        );

        let mut req = self
            .http
            .post(&url)
            .header("host", &host)
            .header("content-type", content_type)
            .header("x-amz-target", target)
            .header("x-amz-date", &signed.amz_date)
            .header("x-amz-content-sha256", &signed.payload_hash)
            .header("authorization", &signed.authorization)
            .body(payload);

        if let Some(ref tok) = signed.session_token {
            req = req.header("x-amz-security-token", tok);
        }

        let resp = req
            .send()
            .map_err(|e| format!("AWS {} {} request failed: {}", service, target, e))?;
        let status = resp.status();
        let text = resp
            .text()
            .map_err(|e| format!("Failed reading AWS {} response: {}", target, e))?;

        if !status.is_success() {
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| {
                    let typ = v
                        .get("__type")
                        .and_then(|x| x.as_str())
                        .unwrap_or("AwsError");
                    let m = v
                        .get("Message")
                        .or_else(|| v.get("message"))
                        .and_then(|x| x.as_str())
                        .unwrap_or(&text);
                    Some(format!("{}: {}", typ, m))
                })
                .unwrap_or_else(|| text.clone());
            return Err(format!("AWS {} HTTP {}: {}", target, status.as_u16(), msg));
        }

        if text.trim().is_empty() {
            return Ok(json!({}));
        }

        serde_json::from_str(&text)
            .map_err(|e| format!("Invalid JSON from {}: {} (body={})", target, e, text))
    }

    /// Lightweight connectivity & credential validation (`ListWorkGroups` with `MaxResults=1`).
    pub fn validate_connection(&self) -> Result<(), String> {
        let _ = self.post_aws_json(
            "athena",
            "AmazonAthena.ListWorkGroups",
            "application/x-amz-json-1.1",
            &json!({ "MaxResults": 1 }),
        )?;
        Ok(())
    }

    pub fn start_query_execution(&self, sql: &str) -> Result<String, String> {
        static REQ_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let seq = REQ_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id();
        // Athena requires ClientRequestToken to be 32..=128 chars and unique per query execution.
        let token = format!("athena-odbc-rs-{:032x}-{:08x}-{:08x}", nanos, pid, seq);

        let mut req = json!({
            "QueryString": sql,
            "ClientRequestToken": token,
            "QueryExecutionContext": {
                "Catalog": self.config.catalog,
                "Database": self.config.schema,
            }
        });

        if let Some(ref wg) = self.config.workgroup {
            if !wg.is_empty() {
                req["WorkGroup"] = json!(wg);
            }
        }
        if let Some(ref s3) = self.config.s3_output_location {
            if !s3.is_empty() {
                req["ResultConfiguration"] = json!({
                    "OutputLocation": s3
                });
            }
        }

        let resp = self.post_aws_json(
            "athena",
            "AmazonAthena.StartQueryExecution",
            "application/x-amz-json-1.1",
            &req,
        )?;
        resp.get("QueryExecutionId")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| "StartQueryExecution did not return QueryExecutionId".to_string())
    }

    pub fn stop_query_execution(&self, qid: &str) -> Result<(), String> {
        let _ = self.post_aws_json(
            "athena",
            "AmazonAthena.StopQueryExecution",
            "application/x-amz-json-1.1",
            &json!({ "QueryExecutionId": qid }),
        )?;
        Ok(())
    }

    pub fn wait_for_query(
        &self,
        qid: &str,
        cancel_flag: &Arc<AtomicBool>,
        timeout_secs: u64,
    ) -> Result<QueryExecutionInfo, String> {
        let start = Instant::now();
        let timeout = Duration::from_secs(if timeout_secs == 0 {
            self.config.query_timeout_secs
        } else {
            timeout_secs
        });
        let mut poll_ms: u64 = 100;

        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                let _ = self.stop_query_execution(qid);
                return Err("Query cancelled by user".to_string());
            }
            if start.elapsed() > timeout {
                let _ = self.stop_query_execution(qid);
                return Err(format!(
                    "Athena query {} timed out after {} seconds",
                    qid,
                    timeout.as_secs()
                ));
            }

            let resp = self.post_aws_json(
                "athena",
                "AmazonAthena.GetQueryExecution",
                "application/x-amz-json-1.1",
                &json!({ "QueryExecutionId": qid }),
            )?;

            let qe = resp
                .get("QueryExecution")
                .ok_or_else(|| "Missing QueryExecution in response".to_string())?;
            let status = qe
                .get("Status")
                .ok_or_else(|| "Missing Status in QueryExecution".to_string())?;
            let state = status
                .get("State")
                .and_then(|v| v.as_str())
                .unwrap_or("UNKNOWN");

            match state {
                "SUCCEEDED" => {
                    let output_location = qe
                        .get("ResultConfiguration")
                        .and_then(|r| r.get("OutputLocation"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    let statement_type = qe
                        .get("StatementType")
                        .and_then(|v| v.as_str())
                        .unwrap_or("DML")
                        .to_string();
                    let stats = qe.get("Statistics");
                    let data_scanned_bytes = stats
                        .and_then(|s| s.get("DataScannedInBytes"))
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    let engine_execution_time_ms = stats
                        .and_then(|s| s.get("EngineExecutionTimeInMillis"))
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    return Ok(QueryExecutionInfo {
                        query_execution_id: qid.to_string(),
                        output_location,
                        statement_type,
                        data_scanned_bytes,
                        engine_execution_time_ms,
                    });
                }
                "FAILED" => {
                    let reason = status
                        .get("StateChangeReason")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Athena query failed");
                    return Err(format!("Athena query failed ({}): {}", qid, reason));
                }
                "CANCELLED" => {
                    return Err(format!("Athena query {} was cancelled", qid));
                }
                _ => {
                    // QUEUED or RUNNING
                    std::thread::sleep(Duration::from_millis(poll_ms));
                    poll_ms = (poll_ms + 100).min(500);
                }
            }
        }
    }

    pub fn get_query_results_page(
        &self,
        qid: &str,
        next_token: Option<&str>,
        max_results: u32,
    ) -> Result<(Vec<AthenaColumnInfo>, Vec<Vec<Option<String>>>, Option<String>), String> {
        let mut req = json!({
            "QueryExecutionId": qid,
            "MaxResults": max_results.clamp(1, 1000)
        });
        if let Some(tok) = next_token {
            req["NextToken"] = json!(tok);
        }

        let resp = self.post_aws_json(
            "athena",
            "AmazonAthena.GetQueryResults",
            "application/x-amz-json-1.1",
            &req,
        )?;

        #[derive(Deserialize)]
        struct RawResp {
            #[serde(rename = "NextToken")]
            next_token: Option<String>,
            #[serde(rename = "ResultSet")]
            result_set: Option<RawResultSet>,
        }
        #[derive(Deserialize)]
        struct RawResultSet {
            #[serde(rename = "ResultSetMetadata")]
            metadata: Option<RawMetadata>,
            #[serde(rename = "Rows")]
            rows: Option<Vec<RawRow>>,
        }
        #[derive(Deserialize)]
        struct RawMetadata {
            #[serde(rename = "ColumnInfo")]
            column_info: Option<Vec<RawColInfo>>,
        }
        #[derive(Deserialize)]
        struct RawColInfo {
            #[serde(rename = "CatalogName", default)]
            catalog_name: String,
            #[serde(rename = "SchemaName", default)]
            schema_name: String,
            #[serde(rename = "TableName", default)]
            table_name: String,
            #[serde(rename = "Name", default)]
            name: String,
            #[serde(rename = "Label", default)]
            label: String,
            #[serde(rename = "Type", default)]
            data_type: String,
            #[serde(rename = "Precision", default)]
            precision: i32,
            #[serde(rename = "Scale", default)]
            scale: i32,
            #[serde(rename = "Nullable", default)]
            nullable: String,
            #[serde(rename = "CaseSensitive", default)]
            case_sensitive: bool,
        }
        #[derive(Deserialize)]
        struct RawRow {
            #[serde(rename = "Data", default)]
            data: Vec<RawDatum>,
        }
        #[derive(Deserialize)]
        struct RawDatum {
            #[serde(rename = "VarCharValue")]
            varchar_value: Option<String>,
        }

        let parsed: RawResp = serde_json::from_value(resp)
            .map_err(|e| format!("Failed to parse GetQueryResults payload: {}", e))?;

        let mut cols = Vec::new();
        let mut rows = Vec::new();
        if let Some(rs) = parsed.result_set {
            if let Some(meta) = rs.metadata {
                if let Some(ci) = meta.column_info {
                    for c in ci {
                        cols.push(AthenaColumnInfo {
                            catalog_name: c.catalog_name,
                            schema_name: c.schema_name,
                            table_name: c.table_name,
                            name: c.name,
                            label: c.label,
                            data_type: c.data_type,
                            precision: c.precision,
                            scale: c.scale,
                            nullable: c.nullable,
                            case_sensitive: c.case_sensitive,
                        });
                    }
                }
            }
            if let Some(raw_rows) = rs.rows {
                for r in raw_rows {
                    rows.push(r.data.into_iter().map(|d| d.varchar_value).collect());
                }
            }
        }

        Ok((cols, rows, parsed.next_token))
    }

    /// Open a streaming HTTPS GET to an `s3://bucket/key` Athena CSV result object.
    /// Automatically retries with the bucket's actual region if S3 responds with `x-amz-bucket-region`.
    pub fn open_s3_csv_stream(&self, s3_uri: &str) -> Result<Response, String> {
        let (bucket, key) = parse_s3_uri(s3_uri)?;
        let encoded_path = encode_s3_path(key);

        match self.s3_get(&bucket, &encoded_path, &self.config.region) {
            Ok(resp) => Ok(resp),
            Err((Some(actual_region), _)) if actual_region != self.config.region => {
                self.s3_get(&bucket, &encoded_path, &actual_region)
                    .map_err(|(_, msg)| msg)
            }
            Err((_, msg)) => Err(msg),
        }
    }

    fn s3_get(
        &self,
        bucket: &str,
        encoded_path: &str,
        region: &str,
    ) -> Result<Response, (Option<String>, String)> {
        let host = format!("{}.s3.{}.amazonaws.com", bucket, region);
        let url = format!("https://{}{}", host, encoded_path);

        let signed = sign_request(
            &self.creds,
            "GET",
            &host,
            encoded_path,
            "",
            region,
            "s3",
            &[],
            b"",
        );

        let mut req = self
            .http
            .get(&url)
            .header("host", &host)
            .header("x-amz-date", &signed.amz_date)
            .header("x-amz-content-sha256", &signed.payload_hash)
            .header("authorization", &signed.authorization);

        if let Some(ref tok) = signed.session_token {
            req = req.header("x-amz-security-token", tok);
        }

        let resp = req
            .send()
            .map_err(|e| (None, format!("S3 GET {} failed: {}", url, e)))?;

        if resp.status().is_success() {
            return Ok(resp);
        }

        let bucket_region = resp
            .headers()
            .get("x-amz-bucket-region")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let status = resp.status();
        let body = resp.text().unwrap_or_default();
        Err((
            bucket_region,
            format!("S3 GET {} HTTP {}: {}", url, status.as_u16(), body),
        ))
    }

    /// Download an S3 object into memory as `bytes::Bytes` (used for Parquet UNLOAD part files).
    #[cfg(feature = "arrow-adbc")]
    pub fn get_s3_object_bytes(&self, bucket: &str, key: &str) -> Result<bytes::Bytes, String> {
        let uri = format!("s3://{}/{}", bucket, key);
        let resp = self.open_s3_csv_stream(&uri)?;
        resp.bytes()
            .map_err(|e| format!("Failed reading S3 object {}: {}", uri, e))
    }

    /// List object keys under an `s3://bucket/prefix/` URI via S3 ListObjectsV2.
    pub fn list_s3_objects(&self, s3_prefix_uri: &str) -> Result<(String, Vec<String>), String> {
        let (bucket, prefix) = parse_s3_uri(s3_prefix_uri)?;
        let mut keys = Vec::new();
        let mut continuation: Option<String> = None;
        let mut region = self.config.region.clone();

        loop {
            let mut params: Vec<(&str, String)> = vec![
                ("list-type", "2".to_string()),
                ("prefix", prefix.to_string()),
            ];
            if let Some(ref tok) = continuation {
                params.push(("continuation-token", tok.clone()));
            }
            let param_refs: Vec<(&str, &str)> =
                params.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let query = encode_query(&param_refs);
            let host = format!("{}.s3.{}.amazonaws.com", bucket, region);
            let url = format!("https://{}/?{}", host, query);

            let signed = sign_request(
                &self.creds,
                "GET",
                &host,
                "/",
                &query,
                &region,
                "s3",
                &[],
                b"",
            );

            let mut req = self
                .http
                .get(&url)
                .header("host", &host)
                .header("x-amz-date", &signed.amz_date)
                .header("x-amz-content-sha256", &signed.payload_hash)
                .header("authorization", &signed.authorization);
            if let Some(ref tok) = signed.session_token {
                req = req.header("x-amz-security-token", tok);
            }

            let resp = req
                .send()
                .map_err(|e| format!("S3 ListObjectsV2 {} failed: {}", url, e))?;

            if !resp.status().is_success() {
                if let Some(actual_reg) = resp
                    .headers()
                    .get("x-amz-bucket-region")
                    .and_then(|v| v.to_str().ok())
                {
                    if actual_reg != region {
                        region = actual_reg.to_string();
                        continue;
                    }
                }
                let st = resp.status();
                let txt = resp.text().unwrap_or_default();
                return Err(format!("S3 ListObjectsV2 HTTP {}: {}", st.as_u16(), txt));
            }

            let xml = resp
                .text()
                .map_err(|e| format!("Failed reading ListObjectsV2 XML: {}", e))?;
            for key in extract_xml_tags(&xml, "Key") {
                if !key.ends_with('/') {
                    keys.push(xml_unescape(&key));
                }
            }

            let truncated = extract_xml_tags(&xml, "IsTruncated")
                .first()
                .map(|s| s.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if truncated {
                continuation = extract_xml_tags(&xml, "NextContinuationToken")
                    .into_iter()
                    .next()
                    .map(|s| xml_unescape(&s));
                if continuation.is_none() {
                    break;
                }
            } else {
                break;
            }
        }

        Ok((bucket.to_string(), keys))
    }

    /// Best-effort delete of an S3 object (used to clean up temporary Parquet UNLOAD files).
    pub fn delete_s3_object(&self, bucket: &str, key: &str) -> Result<(), String> {
        let encoded_path = encode_s3_path(key);
        let host = format!("{}.s3.{}.amazonaws.com", bucket, self.config.region);
        let url = format!("https://{}{}", host, encoded_path);

        let signed = sign_request(
            &self.creds,
            "DELETE",
            &host,
            &encoded_path,
            "",
            &self.config.region,
            "s3",
            &[],
            b"",
        );

        let mut req = self
            .http
            .delete(&url)
            .header("host", &host)
            .header("x-amz-date", &signed.amz_date)
            .header("x-amz-content-sha256", &signed.payload_hash)
            .header("authorization", &signed.authorization);
        if let Some(ref tok) = signed.session_token {
            req = req.header("x-amz-security-token", tok);
        }

        let resp = req
            .send()
            .map_err(|e| format!("S3 DELETE {} failed: {}", url, e))?;
        if resp.status().is_success() || resp.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(format!("S3 DELETE {} HTTP {}", url, resp.status().as_u16()))
        }
    }

    /// List Glue databases (used for `SQLTablesW` schema discovery).
    pub fn glue_get_databases(&self) -> Result<Vec<String>, String> {
        let mut dbs = Vec::new();
        let mut next_token: Option<String> = None;

        loop {
            let mut req = json!({ "MaxResults": 100 });
            if let Some(ref tok) = next_token {
                req["NextToken"] = json!(tok);
            }
            let resp = self.post_aws_json(
                "glue",
                "AWSGlue.GetDatabases",
                "application/x-amz-json-1.1",
                &req,
            )?;
            if let Some(list) = resp.get("DatabaseList").and_then(|v| v.as_array()) {
                for db in list {
                    if let Some(name) = db.get("Name").and_then(|v| v.as_str()) {
                        dbs.push(name.to_string());
                    }
                }
            }
            next_token = resp
                .get("NextToken")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if next_token.is_none() {
                break;
            }
        }
        Ok(dbs)
    }

    /// List Glue tables + columns in a database (used for `SQLTablesW` / `SQLColumnsW`).
    pub fn glue_get_tables(&self, database: &str) -> Result<Vec<GlueTableInfo>, String> {
        let mut tables = Vec::new();
        let mut next_token: Option<String> = None;

        loop {
            let mut req = json!({
                "DatabaseName": database,
                "MaxResults": 100
            });
            if let Some(ref tok) = next_token {
                req["NextToken"] = json!(tok);
            }
            let resp = self.post_aws_json(
                "glue",
                "AWSGlue.GetTables",
                "application/x-amz-json-1.1",
                &req,
            )?;
            if let Some(list) = resp.get("TableList").and_then(|v| v.as_array()) {
                for t in list {
                    let name = t
                        .get("Name")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let raw_type = t
                        .get("TableType")
                        .and_then(|v| v.as_str())
                        .unwrap_or("EXTERNAL_TABLE");
                    let table_type = if raw_type.contains("VIEW") {
                        "VIEW".to_string()
                    } else {
                        "TABLE".to_string()
                    };
                    let description = t
                        .get("Description")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();

                    let mut columns = Vec::new();
                    if let Some(cols) = t
                        .get("StorageDescriptor")
                        .and_then(|sd| sd.get("Columns"))
                        .and_then(|v| v.as_array())
                    {
                        for c in cols {
                            let cn = c.get("Name").and_then(|v| v.as_str()).unwrap_or_default();
                            let ct = c.get("Type").and_then(|v| v.as_str()).unwrap_or("string");
                            let cc = c
                                .get("Comment")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default();
                            columns.push((cn.to_string(), ct.to_string(), cc.to_string()));
                        }
                    }
                    if let Some(pkeys) = t.get("PartitionKeys").and_then(|v| v.as_array()) {
                        for c in pkeys {
                            let cn = c.get("Name").and_then(|v| v.as_str()).unwrap_or_default();
                            let ct = c.get("Type").and_then(|v| v.as_str()).unwrap_or("string");
                            let cc = c
                                .get("Comment")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default();
                            columns.push((cn.to_string(), ct.to_string(), cc.to_string()));
                        }
                    }

                    tables.push(GlueTableInfo {
                        database: database.to_string(),
                        name,
                        table_type,
                        description,
                        columns,
                    });
                }
            }
            next_token = resp
                .get("NextToken")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if next_token.is_none() {
                break;
            }
        }
        Ok(tables)
    }
}

pub fn parse_s3_uri(uri: &str) -> Result<(&str, &str), String> {
    let rest = uri
        .strip_prefix("s3://")
        .ok_or_else(|| format!("Invalid S3 URI: {}", uri))?;
    let slash = rest
        .find('/')
        .ok_or_else(|| format!("Invalid S3 URI (missing key): {}", uri))?;
    Ok((&rest[..slash], &rest[slash + 1..]))
}

fn extract_xml_tags(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(s) = rest.find(&open) {
        let after_open = &rest[s + open.len()..];
        let Some(e) = after_open.find(&close) else {
            break;
        };
        out.push(after_open[..e].to_string());
        rest = &after_open[e + close.len()..];
    }
    out
}

fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_s3_uri() {
        let (b, k) = parse_s3_uri(
            "s3://example-athena-results-bucket/queries/athena-results/abc-123.csv",
        )
        .unwrap();
        assert_eq!(b, "example-athena-results-bucket");
        assert_eq!(k, "queries/athena-results/abc-123.csv");
    }
}
