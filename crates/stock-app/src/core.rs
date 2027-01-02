//! Generic core. Industry-neutral: no vertical fields here.
//! Every query is tenant-scoped; stock is derived from append-only movements.
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use stock_domain::types::{Bucket, Money, OrderStatus, OrderType, Qty, Scope};

#[derive(Debug)]
pub struct CoreError(pub u16, pub String);
impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.1)
    }
}
impl std::error::Error for CoreError {}
pub type R<T> = Result<T, CoreError>;
fn err<T>(status: u16, msg: impl Into<String>) -> R<T> {
    Err(CoreError(status, msg.into()))
}
impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError(500, e.to_string())
    }
}

pub fn now() -> String {
    // Seconds since epoch as ISO-ish UTC via std only (no chrono dep).
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (days, rem) = (secs / 86400, secs % 86400);
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // civil-from-days (Howard Hinnant's algorithm)
    let z = days as i64 + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}
pub fn now_plus_days(days: i64) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + days * 86400;
    let (days_n, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days_n + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

// ---- civil date helpers (Howard Hinnant's algorithms, no chrono dep) ----
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
fn civil_from_days(z0: i64) -> (i64, i64, i64) {
    let z = z0 + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    (if mo <= 2 { y + 1 } else { y }, mo, d)
}
fn fmt_date(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}
/// Strict YYYY-MM-DD -> days since epoch; rejects rollovers like Feb 30.
fn parse_date(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let m: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = days_from_civil(y, m, d);
    if fmt_date(days) != s {
        return None;
    }
    Some(days)
}
fn iso_epoch_secs(s: &str) -> Option<i64> {
    let days = parse_date(s.get(0..10)?)?;
    let (h, mi, sec) = if s.len() >= 19 {
        (
            s.get(11..13)?.parse::<i64>().ok()?,
            s.get(14..16)?.parse::<i64>().ok()?,
            s.get(17..19)?.parse::<i64>().ok()?,
        )
    } else {
        (0, 0, 0)
    };
    Some(days * 86400 + h * 3600 + mi * 60 + sec)
}
/// Calendar date of an ISO UTC timestamp in a fixed-offset timezone.
fn local_date(iso: &str, offset_minutes: i64) -> Option<String> {
    let secs = iso_epoch_secs(iso)? + offset_minutes * 60;
    Some(fmt_date(secs.div_euclid(86400)))
}

/// POST a daily-close payload to OpenBizBooks. Returns (receipt_id,
/// duplicate) on a confirmed receipt. The API key travels only in the
/// Authorization header; error strings carry at most a short excerpt of
/// the response body and never the key.
fn push_to_books(
    url: &str,
    api_key: &str,
    payload: &Value,
) -> Result<(Option<String>, bool), String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .post(url)
        .bearer_auth(api_key)
        .json(payload)
        .send()
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    let body = resp.text().map_err(|e| e.to_string())?;
    let excerpt: String = body.chars().take(300).collect();
    if !status.is_success() {
        return Err(format!("books responded {status}: {excerpt}"));
    }
    let v: Value = serde_json::from_str(&body)
        .map_err(|_| "books returned a non-JSON success response".to_string())?;
    if v["ok"].as_bool() != Some(true) {
        return Err(format!("books did not confirm receipt: {excerpt}"));
    }
    Ok((
        v["receipt_id"].as_str().map(|s| s.to_string()),
        v["duplicate"].as_bool().unwrap_or(false),
    ))
}
pub fn hash_key(k: &str) -> String {
    let mut h = Sha256::new();
    h.update(k.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Debug)]
pub struct Auth {
    pub tenant_id: String,
    pub user_id: Option<String>,
    pub actor: String,
    pub scopes: Vec<Scope>,
}
impl Auth {
    pub fn has(&self, s: Scope) -> bool {
        self.scopes.contains(&Scope::Admin) || self.scopes.contains(&s)
    }
    pub fn can_propose(&self) -> bool {
        self.has(Scope::Propose) || self.has(Scope::Confirm) || self.has(Scope::Write)
    }
    pub fn can_confirm(&self) -> bool {
        self.has(Scope::Confirm) || self.has(Scope::Write)
    }
}

/// Storage interface, designed around transactions: one use case runs
/// inside one write transaction closure. Implementations must execute
/// writes on a single writer (see stock-store-sqlite) and roll back on Err.
pub trait Store: Send + Sync {
    fn write<T: Send>(&self, f: impl FnOnce(&Connection) -> R<T> + Send) -> R<T>;
    fn read<T: Send>(&self, f: impl FnOnce(&Connection) -> R<T> + Send) -> R<T>;
}

pub struct Core<S: Store> {
    pub store: Arc<S>,
}

impl<S: Store> Clone for Core<S> {
    fn clone(&self) -> Self {
        Core {
            store: Arc::clone(&self.store),
        }
    }
}

impl<S: Store> Core<S> {
    pub fn new(store: S) -> Self {
        Core {
            store: Arc::new(store),
        }
    }

    fn audit(
        &self,
        db: &Connection,
        tenant: &str,
        actor: &str,
        action: &str,
        entity: &str,
        entity_id: &str,
        detail: Option<&Value>,
    ) {
        let _ = db.execute(
            "INSERT INTO audit_log VALUES (?,?,?,?,?,?,?,?)",
            params![
                id(),
                tenant,
                actor,
                action,
                entity,
                entity_id,
                detail.map(|d| d.to_string()),
                now()
            ],
        );
    }
    pub fn audit_pub(
        &self,
        auth: &Auth,
        action: &str,
        entity: &str,
        entity_id: &str,
        detail: Option<&Value>,
    ) {
        let _ = self.store.write(|db| {
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                action,
                entity,
                entity_id,
                detail,
            );
            Ok(())
        });
    }

    fn one(&self, db: &Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> R<Option<Value>> {
        let mut stmt = db.prepare(sql)?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let row = stmt
            .query_row(p, |r| {
                let mut map = serde_json::Map::new();
                for (i, c) in cols.iter().enumerate() {
                    let v: rusqlite::types::Value = r.get(i)?;
                    map.insert(
                        c.clone(),
                        match v {
                            rusqlite::types::Value::Null => Value::Null,
                            rusqlite::types::Value::Integer(n) => json!(n),
                            rusqlite::types::Value::Real(x) => json!(x),
                            rusqlite::types::Value::Text(t) => json!(t),
                            rusqlite::types::Value::Blob(_) => Value::Null,
                        },
                    );
                }
                Ok(Value::Object(map))
            })
            .optional()?;
        Ok(row)
    }
    fn all(&self, db: &Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> R<Vec<Value>> {
        let mut stmt = db.prepare(sql)?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let rows = stmt.query_map(p, |r| {
            let mut map = serde_json::Map::new();
            for (i, c) in cols.iter().enumerate() {
                let v: rusqlite::types::Value = r.get(i)?;
                map.insert(
                    c.clone(),
                    match v {
                        rusqlite::types::Value::Null => Value::Null,
                        rusqlite::types::Value::Integer(n) => json!(n),
                        rusqlite::types::Value::Real(x) => json!(x),
                        rusqlite::types::Value::Text(t) => json!(t),
                        rusqlite::types::Value::Blob(_) => Value::Null,
                    },
                );
            }
            Ok(Value::Object(map))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
    fn must(&self, row: Option<Value>, what: &str) -> R<Value> {
        row.ok_or_else(|| CoreError(404, format!("{what} not found")))
    }

    // ---------- tenants / users / keys ----------
    pub fn tenant_count(&self) -> R<i64> {
        self.store.read(|db| self.tenant_count_inner(db))
    }
    fn tenant_count_inner(&self, db: &Connection) -> R<i64> {
        Ok(db.query_row("SELECT COUNT(*) FROM tenants", [], |r| r.get(0))?)
    }
    pub fn create_tenant(
        &self,
        name: &str,
        admin_name: &str,
        admin_email: Option<&str>,
    ) -> R<Value> {
        self.store
            .write(|db| self.create_tenant_inner(db, name, admin_name, admin_email))
    }
    fn create_tenant_inner(
        &self,
        db: &Connection,
        name: &str,
        admin_name: &str,
        admin_email: Option<&str>,
    ) -> R<Value> {
        let (tenant_id, user_id) = (id(), id());
        {
            db.execute(
                "INSERT INTO tenants VALUES (?,?,?)",
                params![tenant_id, name, now()],
            )?;
            db.execute(
                "INSERT INTO users VALUES (?,?,?,?,?,?)",
                params![user_id, tenant_id, admin_name, admin_email, "admin", now()],
            )?;
        }
        let auth = Auth {
            tenant_id: tenant_id.clone(),
            user_id: Some(user_id.clone()),
            actor: admin_name.into(),
            scopes: vec![Scope::Admin],
        };
        let key = self.create_api_key_inner(db, &auth, "admin", &[Scope::Admin])?;
        self.audit(
            db,
            &tenant_id,
            admin_name,
            "tenant.create",
            "tenant",
            &tenant_id,
            Some(&json!({"name": name})),
        );
        Ok(json!({"tenantId": tenant_id, "userId": user_id, "apiKey": key["apiKey"]}))
    }
    pub fn create_user(
        &self,
        auth: &Auth,
        name: &str,
        email: Option<&str>,
        role: &str,
    ) -> R<Value> {
        self.store
            .write(|db| self.create_user_inner(db, auth, name, email, role))
    }
    fn create_user_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        name: &str,
        email: Option<&str>,
        role: &str,
    ) -> R<Value> {
        let uid = id();
        db.execute(
            "INSERT INTO users VALUES (?,?,?,?,?,?)",
            params![uid, auth.tenant_id, name, email, role, now()],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "user.create",
            "user",
            &uid,
            Some(&json!({"name":name,"role":role})),
        );
        Ok(json!({"id": uid, "name": name, "email": email, "role": role}))
    }
    pub fn list_users(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| self.list_users_inner(db, auth))
    }
    fn list_users_inner(&self, db: &Connection, auth: &Auth) -> R<Vec<Value>> {
        self.all(
            db,
            "SELECT id,name,email,role,created_at FROM users WHERE tenant_id=?",
            &[&auth.tenant_id],
        )
    }
    /// HR sync import (OpenBizBooks -> OpenBizStock, one-way): the employee
    /// master record lives in Books; each exported row becomes a Stock login
    /// account (users row) only. Idempotent per tenant + name: an existing
    /// same-name user is skipped untouched, `active: false` rows are skipped
    /// as inactive, and the role comes from `stockRole` (the export side has
    /// already mapped Books job titles), falling back to `role`, then
    /// "member". See docs/hr-sync.md.
    pub fn import_users(&self, auth: &Auth, users: Vec<Value>) -> R<Value> {
        self.store
            .write(|db| self.import_users_inner(db, auth, &users))
    }
    fn import_users_inner(&self, db: &Connection, auth: &Auth, users: &[Value]) -> R<Value> {
        let (mut created, mut skipped, mut skipped_inactive) = (0, 0, 0);
        for u in users {
            let name = u["name"].as_str().unwrap_or_default();
            if name.is_empty() {
                skipped += 1;
                continue;
            }
            if u["active"].as_bool() == Some(false) {
                skipped_inactive += 1;
                continue;
            }
            let exists: i64 = db.query_row(
                "SELECT COUNT(*) FROM users WHERE tenant_id=? AND name=?",
                params![auth.tenant_id, name],
                |r| r.get(0),
            )?;
            if exists > 0 {
                skipped += 1;
                continue;
            }
            let role = u["stockRole"]
                .as_str()
                .filter(|r| !r.is_empty())
                .or_else(|| u["role"].as_str().filter(|r| !r.is_empty()))
                .unwrap_or("member");
            let email = u["email"].as_str().filter(|e| !e.is_empty());
            self.create_user_inner(db, auth, name, email, role)?;
            created += 1;
        }
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "user.import",
            "user",
            "",
            Some(&json!({"created": created, "skipped": skipped,
                "skippedInactive": skipped_inactive, "total": users.len()})),
        );
        Ok(json!({"created": created, "skipped": skipped,
            "skippedInactive": skipped_inactive,
            "users": self.list_users_inner(db, auth)?}))
    }
    pub fn create_api_key(&self, auth: &Auth, name: &str, scopes: &[Scope]) -> R<Value> {
        self.store
            .write(|db| self.create_api_key_inner(db, auth, name, scopes))
    }
    fn create_api_key_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        name: &str,
        scopes: &[Scope],
    ) -> R<Value> {
        let mut bytes = [0u8; 24];
        rand::rng().fill_bytes(&mut bytes);
        let raw = format!(
            "obs_{}",
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        let key_id = id();
        let scope_strs: Vec<&str> = scopes.iter().map(|s| s.as_str()).collect();
        db.execute(
            "INSERT INTO api_keys VALUES (?,?,?,?,?,?,?,NULL)",
            params![
                key_id,
                auth.tenant_id,
                auth.user_id,
                name,
                hash_key(&raw),
                serde_json::to_string(&scope_strs).unwrap_or_else(|_| "[]".into()),
                now()
            ],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "api_key.create",
            "api_key",
            &key_id,
            Some(&json!({"name": name, "scopes": scope_strs})),
        );
        Ok(json!({"id": key_id, "name": name, "scopes": scope_strs, "apiKey": raw}))
    }
    pub fn list_api_keys(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| self.list_api_keys_inner(db, auth))
    }
    fn list_api_keys_inner(&self, db: &Connection, auth: &Auth) -> R<Vec<Value>> {
        self.all(
            db,
            "SELECT id,name,scopes,created_at,revoked_at FROM api_keys WHERE tenant_id=?",
            &[&auth.tenant_id],
        )
    }
    pub fn revoke_api_key(&self, auth: &Auth, key_id: &str) -> R<Value> {
        self.store
            .write(|db| self.revoke_api_key_inner(db, auth, key_id))
    }
    fn revoke_api_key_inner(&self, db: &Connection, auth: &Auth, key_id: &str) -> R<Value> {
        let n = db.execute(
            "UPDATE api_keys SET revoked_at=? WHERE id=? AND tenant_id=? AND revoked_at IS NULL",
            params![now(), key_id, auth.tenant_id],
        )?;
        if n == 0 {
            return err(404, "api key not found");
        }
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "api_key.revoke",
            "api_key",
            key_id,
            None,
        );
        Ok(json!({"ok": true}))
    }
    pub fn authenticate(&self, raw_key: &str) -> R<Auth> {
        self.store.read(|db| self.authenticate_inner(db, raw_key))
    }
    fn authenticate_inner(&self, db: &Connection, raw_key: &str) -> R<Auth> {
        let row = self
            .must(
                self.one(
                    db,
                    "SELECT * FROM api_keys WHERE key_hash=? AND revoked_at IS NULL",
                    &[&hash_key(raw_key)],
                )?,
                "api key",
            )
            .map_err(|_| CoreError(401, "invalid api key".into()))?;
        let user_id = row["user_id"].as_str().map(|s| s.to_string());
        let actor = match &user_id {
            Some(uid) => self
                .one(db, "SELECT name FROM users WHERE id=?", &[uid])?
                .and_then(|u| u["name"].as_str().map(|s| s.to_string()))
                .unwrap_or_else(|| row["name"].as_str().unwrap_or("key").into()),
            None => row["name"].as_str().unwrap_or("key").into(),
        };
        let scopes: Vec<Scope> =
            serde_json::from_str::<Vec<String>>(row["scopes"].as_str().unwrap_or("[]"))
                .unwrap_or_default()
                .iter()
                .filter_map(|s| Scope::parse(s))
                .collect();
        Ok(Auth {
            tenant_id: row["tenant_id"].as_str().unwrap_or_default().into(),
            user_id,
            actor,
            scopes,
        })
    }

    // ---------- partners ----------
    pub fn create_partner(
        &self,
        auth: &Auth,
        name: &str,
        roles: &[String],
        extra: &Value,
    ) -> R<Value> {
        self.store
            .write(|db| self.create_partner_inner(db, auth, name, roles, extra))
    }
    fn create_partner_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        name: &str,
        roles: &[String],
        extra: &Value,
    ) -> R<Value> {
        let pid = id();
        {
            db.execute(
                "INSERT INTO partners VALUES (?,?,?,?,?,?,?,?,?,?)",
                params![
                    pid,
                    auth.tenant_id,
                    name,
                    extra["email"].as_str(),
                    extra["phone"].as_str(),
                    extra["note"].as_str(),
                    extra["parentId"].as_str(),
                    extra["externalRef"].as_str(),
                    extra.get("attrs").map(|a| a.to_string()),
                    now()
                ],
            )?;
            for role in roles {
                db.execute(
                    "INSERT OR IGNORE INTO partner_roles VALUES (?,?,?)",
                    params![auth.tenant_id, pid, role],
                )?;
            }
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                "partner.create",
                "partner",
                &pid,
                Some(&json!({"name": name, "roles": roles})),
            );
        }
        self.get_partner_inner(db, auth, &pid)
    }
    pub fn get_partner(&self, auth: &Auth, pid: &str) -> R<Value> {
        self.store.read(|db| self.get_partner_inner(db, auth, pid))
    }
    fn get_partner_inner(&self, db: &Connection, auth: &Auth, pid: &str) -> R<Value> {
        let mut p = self.must(
            self.one(
                db,
                "SELECT * FROM partners WHERE id=? AND tenant_id=?",
                &[&pid, &auth.tenant_id],
            )?,
            "partner",
        )?;
        let roles = self.all(
            db,
            "SELECT role FROM partner_roles WHERE partner_id=? AND tenant_id=?",
            &[&pid, &auth.tenant_id],
        )?;
        p["roles"] = json!(roles
            .iter()
            .filter_map(|r| r["role"].as_str())
            .collect::<Vec<_>>());
        Ok(p)
    }
    pub fn list_partners(&self, auth: &Auth, role: Option<&str>) -> R<Vec<Value>> {
        self.store
            .read(|db| self.list_partners_inner(db, auth, role))
    }
    fn list_partners_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        role: Option<&str>,
    ) -> R<Vec<Value>> {
        let ids: Vec<String> = {
            let rows = match role {
                Some(r) => self.all(db, "SELECT p.id FROM partners p JOIN partner_roles r ON r.partner_id=p.id WHERE p.tenant_id=? AND r.role=?",
                    &[&auth.tenant_id, &r])?,
                None => self.all(db, "SELECT id FROM partners WHERE tenant_id=?", &[&auth.tenant_id])?,
            };
            rows.iter()
                .filter_map(|r| r["id"].as_str().map(|s| s.to_string()))
                .collect()
        };
        ids.iter()
            .map(|i| self.get_partner_inner(db, auth, i))
            .collect()
    }

    // ---------- catalog / warehouses ----------
    pub fn create_product(&self, auth: &Auth, name: &str, category: Option<&str>) -> R<Value> {
        self.store
            .write(|db| self.create_product_inner(db, auth, name, category))
    }
    fn create_product_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        name: &str,
        category: Option<&str>,
    ) -> R<Value> {
        let pid = id();
        db.execute(
            "INSERT INTO products VALUES (?,?,?,?,?)",
            params![pid, auth.tenant_id, name, category, now()],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "product.create",
            "product",
            &pid,
            Some(&json!({"name": name})),
        );
        Ok(json!({"id": pid, "name": name, "category": category}))
    }
    pub fn create_sku(&self, auth: &Auth, product_id: &str, code: &str, opts: &Value) -> R<Value> {
        self.store
            .write(|db| self.create_sku_inner(db, auth, product_id, code, opts))
    }
    /// Update mutable SKU fields (reorder point / max level / unit / barcode).
    /// Before this, a SKU's reorder point could only be set at creation time,
    /// so "set my safety stock" had no path through chat, UI or API at all.
    pub fn update_sku(&self, auth: &Auth, sku_id: &str, opts: &Value) -> R<Value> {
        self.store
            .write(|db| self.update_sku_inner(db, auth, sku_id, opts))
    }
    fn update_sku_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        sku_id: &str,
        opts: &Value,
    ) -> R<Value> {
        let sku = self.must(
            self.one(
                db,
                "SELECT * FROM skus WHERE id=? AND tenant_id=?",
                &[&sku_id, &auth.tenant_id],
            )?,
            "sku",
        )?;
        let reorder = opts["reorderPoint"].as_f64().map(Qty::from_units);
        let max = opts["maxLevel"].as_f64().map(Qty::from_units);
        let reorder_milli = reorder
            .map(|q| q.0)
            .unwrap_or_else(|| sku["reorder_milli"].as_i64().unwrap_or(0));
        let max_milli: Option<i64> = match max {
            Some(q) => Some(q.0),
            None => sku["max_milli"].as_i64(),
        };
        let unit = opts["unit"]
            .as_str()
            .map(|s| s.to_string())
            .unwrap_or_else(|| sku["unit"].as_str().unwrap_or("pcs").to_string());
        let barcode: Option<String> = match opts.get("barcode") {
            Some(Value::Null) => None,
            Some(v) => v.as_str().map(|s| s.to_string()),
            None => sku["barcode"].as_str().map(|s| s.to_string()),
        };
        db.execute(
            "UPDATE skus SET reorder_milli=?, max_milli=?, unit=?, barcode=? WHERE id=? AND tenant_id=?",
            params![reorder_milli, max_milli, unit, barcode, sku_id, auth.tenant_id],
        )?;
        // Fallback unit-cost basis (production contract §2): a manually set
        // cost lives in sku_costs with basis 'manual'; the latest purchase
        // line price still wins at read time.
        if let Some(cost) = opts["costCents"].as_i64() {
            if cost < 0 {
                return err(400, "costCents must not be negative");
            }
            self.set_sku_cost_inner(db, auth, sku_id, cost, "manual")?;
        }
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "sku.update",
            "sku",
            sku_id,
            Some(opts),
        );
        self.get_sku_inner(db, auth, sku_id)
    }
    fn create_sku_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        product_id: &str,
        code: &str,
        opts: &Value,
    ) -> R<Value> {
        let sid = id();
        {
            self.must(
                self.one(
                    db,
                    "SELECT id FROM products WHERE id=? AND tenant_id=?",
                    &[&product_id, &auth.tenant_id],
                )?,
                "product",
            )?;
            let reorder = Qty::from_units(opts["reorderPoint"].as_f64().unwrap_or(0.0));
            let max = opts["maxLevel"].as_f64().map(Qty::from_units);
            db.execute(
                "INSERT INTO skus VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    sid,
                    auth.tenant_id,
                    product_id,
                    code,
                    opts["variant"].as_str(),
                    opts["unit"].as_str().unwrap_or("pcs"),
                    opts["barcode"].as_str(),
                    opts["kind"].as_str().unwrap_or("stock"),
                    opts.get("attrs").map(|a| a.to_string()),
                    reorder.0,
                    max.map(|q| q.0),
                    now()
                ],
            )
            .map_err(|_| CoreError(409, format!("sku code already exists: {code}")))?;
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                "sku.create",
                "sku",
                &sid,
                Some(&json!({"code": code})),
            );
        }
        self.get_sku_inner(db, auth, &sid)
    }
    pub fn get_sku(&self, auth: &Auth, sid: &str) -> R<Value> {
        self.store.read(|db| self.get_sku_inner(db, auth, sid))
    }
    fn get_sku_inner(&self, db: &Connection, auth: &Auth, sid: &str) -> R<Value> {
        self.must(
            self.one(
                db,
                "SELECT * FROM skus WHERE id=? AND tenant_id=?",
                &[&sid, &auth.tenant_id],
            )?,
            "sku",
        )
    }
    pub fn sku_by_code(&self, auth: &Auth, code: &str) -> R<Value> {
        self.store.read(|db| self.sku_by_code_inner(db, auth, code))
    }
    fn sku_by_code_inner(&self, db: &Connection, auth: &Auth, code: &str) -> R<Value> {
        self.must(
            self.one(
                db,
                "SELECT * FROM skus WHERE code=? AND tenant_id=?",
                &[&code, &auth.tenant_id],
            )?,
            &format!("sku {code}"),
        )
    }
    pub fn list_skus(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| self.list_skus_inner(db, auth))
    }
    fn list_skus_inner(&self, db: &Connection, auth: &Auth) -> R<Vec<Value>> {
        self.all(db, "SELECT s.*, p.name product_name, p.category product_category FROM skus s JOIN products p ON p.id=s.product_id WHERE s.tenant_id=? ORDER BY s.code",
            &[&auth.tenant_id])
    }
    pub fn create_warehouse(&self, auth: &Auth, name: &str) -> R<Value> {
        self.store
            .write(|db| self.create_warehouse_inner(db, auth, name))
    }
    fn create_warehouse_inner(&self, db: &Connection, auth: &Auth, name: &str) -> R<Value> {
        let wid = id();
        db.execute(
            "INSERT INTO warehouses VALUES (?,?,?,?)",
            params![wid, auth.tenant_id, name, now()],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "warehouse.create",
            "warehouse",
            &wid,
            Some(&json!({"name": name})),
        );
        Ok(json!({"id": wid, "name": name}))
    }
    fn update_warehouse_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        warehouse_id: &str,
        name: &str,
    ) -> R<Value> {
        let name = name.trim();
        if name.is_empty() {
            return err(400, "warehouse name must not be empty");
        }
        let n = db.execute(
            "UPDATE warehouses SET name=? WHERE id=? AND tenant_id=?",
            params![name, warehouse_id, auth.tenant_id],
        )?;
        if n == 0 {
            return err(404, "warehouse not found");
        }
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "warehouse.rename",
            "warehouse",
            warehouse_id,
            Some(&json!({"name": name})),
        );
        Ok(json!({"id": warehouse_id, "name": name}))
    }
    pub fn list_warehouses(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| self.list_warehouses_inner(db, auth))
    }
    fn list_warehouses_inner(&self, db: &Connection, auth: &Auth) -> R<Vec<Value>> {
        self.all(
            db,
            "SELECT * FROM warehouses WHERE tenant_id=?",
            &[&auth.tenant_id],
        )
    }
    pub fn get_warehouse(&self, auth: &Auth, wid: &str) -> R<Value> {
        self.store
            .read(|db| self.get_warehouse_inner(db, auth, wid))
    }
    fn get_warehouse_inner(&self, db: &Connection, auth: &Auth, wid: &str) -> R<Value> {
        self.must(
            self.one(
                db,
                "SELECT * FROM warehouses WHERE id=? AND tenant_id=?",
                &[&wid, &auth.tenant_id],
            )?,
            "warehouse",
        )
    }
    pub fn create_location(&self, auth: &Auth, warehouse_id: &str, code: &str) -> R<Value> {
        self.store
            .write(|db| self.create_location_inner(db, auth, warehouse_id, code))
    }
    fn create_location_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        warehouse_id: &str,
        code: &str,
    ) -> R<Value> {
        self.get_warehouse_inner(db, auth, warehouse_id)?;
        let lid = id();
        db.execute(
            "INSERT INTO locations VALUES (?,?,?,?)",
            params![lid, auth.tenant_id, warehouse_id, code],
        )?;
        Ok(json!({"id": lid, "warehouseId": warehouse_id, "code": code}))
    }
    pub fn list_locations(&self, auth: &Auth, warehouse_id: &str) -> R<Vec<Value>> {
        self.store
            .read(|db| self.list_locations_inner(db, auth, warehouse_id))
    }
    fn list_locations_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        warehouse_id: &str,
    ) -> R<Vec<Value>> {
        self.all(
            db,
            "SELECT * FROM locations WHERE tenant_id=? AND warehouse_id=?",
            &[&auth.tenant_id, &warehouse_id],
        )
    }
}

impl<S: Store> Core<S> {
    // ---------- price lists ----------
    pub fn create_price_list(&self, auth: &Auth, name: &str, currency: &str) -> R<Value> {
        self.store
            .write(|db| self.create_price_list_inner(db, auth, name, currency))
    }
    fn create_price_list_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        name: &str,
        currency: &str,
    ) -> R<Value> {
        let pid = id();
        db.execute(
            "INSERT INTO price_lists VALUES (?,?,?,?,?)",
            params![pid, auth.tenant_id, name, currency, now()],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "price_list.create",
            "price_list",
            &pid,
            Some(&json!({"name": name})),
        );
        Ok(json!({"id": pid, "name": name, "currency": currency}))
    }
    pub fn set_price(
        &self,
        auth: &Auth,
        list_id: &str,
        sku_id: &str,
        price: Option<Money>,
        partner_id: Option<&str>,
        multiplier: Option<f64>,
    ) -> R<Value> {
        self.store.write(|db| {
            self.set_price_inner(db, auth, list_id, sku_id, price, partner_id, multiplier)
        })
    }
    fn set_price_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        list_id: &str,
        sku_id: &str,
        price: Option<Money>,
        partner_id: Option<&str>,
        multiplier: Option<f64>,
    ) -> R<Value> {
        {
            self.must(
                self.one(
                    db,
                    "SELECT id FROM price_lists WHERE id=? AND tenant_id=?",
                    &[&list_id, &auth.tenant_id],
                )?,
                "price list",
            )?;
        }
        self.get_sku_inner(db, auth, sku_id)?;
        if let Some(p) = partner_id {
            self.get_partner_inner(db, auth, p)?;
        }
        db.execute("INSERT INTO price_items VALUES (?,?,?,?,?,?,?) \
            ON CONFLICT(price_list_id, sku_id, partner_id) DO UPDATE SET price_cents=excluded.price_cents, multiplier=excluded.multiplier",
            params![id(), auth.tenant_id, list_id, sku_id, partner_id, price.map(|m| m.0), multiplier])?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "price.set",
            "sku",
            sku_id,
            Some(&json!({"priceListId": list_id, "partnerId": partner_id,
                                "priceCents": price.map(|m| m.0), "multiplier": multiplier})),
        );
        Ok(json!({"ok": true}))
    }
    /// Partner-specific price wins; otherwise list price x partner multiplier.
    pub fn resolve_price(
        &self,
        auth: &Auth,
        list_id: &str,
        sku_id: &str,
        partner_id: Option<&str>,
    ) -> R<Option<Money>> {
        self.store
            .read(|db| self.resolve_price_inner(db, auth, list_id, sku_id, partner_id))
    }
    fn resolve_price_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        list_id: &str,
        sku_id: &str,
        partner_id: Option<&str>,
    ) -> R<Option<Money>> {
        if let Some(p) = partner_id {
            if let Some(r) = self.one(db,
                "SELECT price_cents FROM price_items WHERE tenant_id=? AND price_list_id=? AND sku_id=? AND partner_id=? AND price_cents IS NOT NULL",
                &[&auth.tenant_id, &list_id, &sku_id, &p])? {
                return Ok(r["price_cents"].as_i64().map(Money));
            }
        }
        let base = self.one(db,
            "SELECT price_cents FROM price_items WHERE tenant_id=? AND price_list_id=? AND sku_id=? AND partner_id IS NULL",
            &[&auth.tenant_id, &list_id, &sku_id])?;
        let Some(base) = base.and_then(|b| b["price_cents"].as_i64()).map(Money) else {
            return Ok(None);
        };
        if let Some(p) = partner_id {
            if let Some(m) = self.one(db,
                "SELECT multiplier FROM price_items WHERE tenant_id=? AND price_list_id=? AND sku_id=? AND partner_id=? AND multiplier IS NOT NULL",
                &[&auth.tenant_id, &list_id, &sku_id, &p])? {
                if let Some(mult) = m["multiplier"].as_f64() { return Ok(Some(base.mul_ratio(mult))); }
            }
        }
        Ok(Some(base))
    }
    pub fn list_price_items(&self, auth: &Auth, list_id: &str) -> R<Vec<Value>> {
        self.store
            .read(|db| self.list_price_items_inner(db, auth, list_id))
    }
    fn list_price_items_inner(&self, db: &Connection, auth: &Auth, list_id: &str) -> R<Vec<Value>> {
        self.all(
            db,
            "SELECT * FROM price_items WHERE tenant_id=? AND price_list_id=?",
            &[&auth.tenant_id, &list_id],
        )
    }

    // ---------- stock ledger ----------
    fn move_stock(
        &self,
        db: &Connection,
        auth: &Auth,
        sku_id: &str,
        warehouse_id: &str,
        bucket: Bucket,
        delta: Qty,
        kind: &str,
        order_id: Option<&str>,
        reason: Option<&str>,
        reversal_of: Option<&str>,
    ) -> R<String> {
        let mid = id();
        db.execute(
            "INSERT INTO movements VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                mid,
                auth.tenant_id,
                sku_id,
                warehouse_id,
                Option::<String>::None,
                bucket.as_str(),
                delta.0,
                kind,
                order_id,
                reversal_of,
                reason,
                auth.actor,
                now()
            ],
        )?;
        Ok(mid)
    }
    pub fn stock(
        &self,
        auth: &Auth,
        sku_id: Option<&str>,
        warehouse_id: Option<&str>,
    ) -> R<Vec<Value>> {
        self.store
            .read(|db| self.stock_inner(db, auth, sku_id, warehouse_id))
    }
    fn stock_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        sku_id: Option<&str>,
        warehouse_id: Option<&str>,
    ) -> R<Vec<Value>> {
        let rows = self.all(db,
            "SELECT s.id sku_id, s.code, s.unit, w.id warehouse_id, w.name warehouse_name, \
             COALESCE(SUM(CASE WHEN m.bucket='on_hand' THEN m.qty_milli END),0) on_hand_milli, \
             COALESCE(SUM(CASE WHEN m.bucket='reserved' THEN m.qty_milli END),0) reserved_milli, \
             COALESCE(SUM(CASE WHEN m.bucket='in_transit' THEN m.qty_milli END),0) in_transit_milli, \
             MAX(m.created_at) updated_at \
             FROM skus s CROSS JOIN warehouses w \
             LEFT JOIN movements m ON m.sku_id=s.id AND m.warehouse_id=w.id AND m.tenant_id=s.tenant_id \
             WHERE s.tenant_id=? AND w.tenant_id=? AND (? IS NULL OR s.id=?) AND (? IS NULL OR w.id=?) \
             GROUP BY s.id, w.id ORDER BY s.code, w.name",
            &[&auth.tenant_id, &auth.tenant_id, &sku_id, &sku_id, &warehouse_id, &warehouse_id])?;
        Ok(rows
            .into_iter()
            .map(|mut r| {
                let on = Qty(r["on_hand_milli"].as_i64().unwrap_or(0));
                let res = Qty(r["reserved_milli"].as_i64().unwrap_or(0));
                let transit = Qty(r["in_transit_milli"].as_i64().unwrap_or(0));
                let available = on - res;
                r["on_hand"] = json!(on.units());
                r["reserved"] = json!(res.units());
                r["in_transit"] = json!(transit.units());
                r["available"] = json!(available.units());
                r["committable"] = json!((available + transit).units());
                r
            })
            .collect())
    }
    pub fn movements(&self, auth: &Auth, sku_id: Option<&str>, limit: i64) -> R<Vec<Value>> {
        self.store
            .read(|db| self.movements_inner(db, auth, sku_id, limit))
    }
    fn movements_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        sku_id: Option<&str>,
        limit: i64,
    ) -> R<Vec<Value>> {
        self.all(db, "SELECT * FROM movements WHERE tenant_id=? AND (? IS NULL OR sku_id=?) ORDER BY created_at DESC, rowid DESC LIMIT ?",
            &[&auth.tenant_id, &sku_id, &sku_id, &limit])
    }
    pub fn adjust_stock(
        &self,
        auth: &Auth,
        sku_id: &str,
        warehouse_id: &str,
        delta: Qty,
        reason: &str,
    ) -> R<Value> {
        self.store
            .write(|db| self.adjust_stock_inner(db, auth, sku_id, warehouse_id, delta, reason))
    }
    fn adjust_stock_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        sku_id: &str,
        warehouse_id: &str,
        delta: Qty,
        reason: &str,
    ) -> R<Value> {
        self.get_sku_inner(db, auth, sku_id)?;
        self.get_warehouse_inner(db, auth, warehouse_id)?;
        if reason.is_empty() {
            return err(400, "adjustment requires a reason");
        }
        let mid = {
            let mid = self.move_stock(
                db,
                auth,
                sku_id,
                warehouse_id,
                Bucket::OnHand,
                delta,
                "adjust",
                None,
                Some(reason),
                None,
            )?;
            self.audit(db, &auth.tenant_id, &auth.actor, "stock.adjust", "sku", sku_id,
                       Some(&json!({"warehouseId": warehouse_id, "deltaMilli": delta.0, "reason": reason, "movementId": mid})));
            mid
        };
        Ok(
            json!({"movementId": mid, "stock": self.stock_inner(db, auth, Some(sku_id), Some(warehouse_id))?}),
        )
    }
    pub fn reverse_movement(&self, auth: &Auth, movement_id: &str, reason: &str) -> R<Value> {
        self.store
            .write(|db| self.reverse_movement_inner(db, auth, movement_id, reason))
    }
    fn reverse_movement_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        movement_id: &str,
        reason: &str,
    ) -> R<Value> {
        let m = self.must(
            self.one(
                db,
                "SELECT * FROM movements WHERE id=? AND tenant_id=?",
                &[&movement_id, &auth.tenant_id],
            )?,
            "movement",
        )?;
        if self
            .one(
                db,
                "SELECT id FROM movements WHERE tenant_id=? AND reversal_of=?",
                &[&auth.tenant_id, &movement_id],
            )?
            .is_some()
        {
            return err(409, "movement already reversed");
        }
        let bucket = match m["bucket"].as_str() {
            Some("reserved") => Bucket::Reserved,
            Some("in_transit") => Bucket::InTransit,
            _ => Bucket::OnHand,
        };
        let mid = self.move_stock(
            db,
            auth,
            m["sku_id"].as_str().unwrap_or_default(),
            m["warehouse_id"].as_str().unwrap_or_default(),
            bucket,
            -Qty(m["qty_milli"].as_i64().unwrap_or(0)),
            "reversal",
            m["order_id"].as_str(),
            Some(reason),
            Some(movement_id),
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "stock.reverse",
            "movement",
            movement_id,
            Some(&json!({"reason": reason, "reversalId": mid})),
        );
        Ok(json!({"movementId": mid}))
    }
    pub fn alerts(&self, auth: &Auth, slow_days: i64) -> R<Vec<Value>> {
        self.store.read(|db| self.alerts_inner(db, auth, slow_days))
    }
    fn alerts_inner(&self, db: &Connection, auth: &Auth, slow_days: i64) -> R<Vec<Value>> {
        let mut out = Vec::new();
        let cutoff = {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
                - slow_days * 86400;
            // compare lexicographically against ISO strings via date math in SQL instead
            let _ = secs;
            slow_days
        };
        // Stock alerts are per-SKU across ALL warehouses: a SKU stocked in
        // the raw-material warehouse must not alert as "out of stock" just
        // because its (never stocked) finished-goods warehouse row is zero.
        let rows = self.stock_inner(db, auth, None, None)?;
        let mut per_sku: std::collections::BTreeMap<String, Value> = Default::default();
        let mut totals: std::collections::BTreeMap<String, (f64, f64)> = Default::default();
        for row in rows {
            let key = row["sku_id"].as_str().unwrap_or_default().to_string();
            per_sku.entry(key.clone()).or_insert_with(|| row.clone());
            let t = totals.entry(key).or_default();
            t.0 += row["available"].as_f64().unwrap_or(0.0);
            t.1 += row["on_hand"].as_f64().unwrap_or(0.0);
        }
        for s in per_sku.into_values() {
            let sku = self.get_sku_inner(db, auth, s["sku_id"].as_str().unwrap_or_default())?;
            let (available, on_hand) = totals
                .get(s["sku_id"].as_str().unwrap_or_default())
                .copied()
                .unwrap_or((0.0, 0.0));
            let reorder = Qty(sku["reorder_milli"].as_i64().unwrap_or(0)).units();
            let mut s = s;
            s["available"] = json!(available);
            s["on_hand"] = json!(on_hand);
            let mut push = |kind: &str, extra: Value| {
                let mut a = s.clone();
                a["type"] = json!(kind);
                if let (Some(o), Some(e)) = (a.as_object_mut(), extra.as_object()) {
                    for (k, v) in e {
                        o.insert(k.clone(), v.clone());
                    }
                }
                out.push(a);
            };
            if available <= 0.0 && (on_hand > 0.0 || reorder > 0.0) {
                push("out_of_stock", json!({}));
            } else if reorder > 0.0 && available <= reorder {
                // reorder=0 means "no safety line set": an empty row in a
                // warehouse this SKU was never stocked in must not alert.
                push("low_stock", json!({"reorder_point": reorder}));
            }
            if let Some(max) = sku["max_milli"].as_i64() {
                if on_hand > Qty(max).units() {
                    push("overstock", json!({"max_level": Qty(max).units()}));
                }
            }
            if on_hand > 0.0 {
                let last = self.one(db,
                    "SELECT MAX(created_at) t, julianday('now') - julianday(MAX(created_at)) age_days \
                     FROM movements WHERE tenant_id=? AND sku_id=? AND warehouse_id=? AND bucket='on_hand' AND qty_milli<0",
                    &[&auth.tenant_id, &s["sku_id"].as_str(), &s["warehouse_id"].as_str()])?;
                let age = last.as_ref().and_then(|l| l["age_days"].as_f64());
                if age.map(|a| a > cutoff as f64).unwrap_or(true) {
                    push(
                        "slow_moving",
                        json!({"last_issue_at": last.and_then(|l| l.get("t").cloned()).unwrap_or(Value::Null)}),
                    );
                }
            }
        }
        Ok(out)
    }

    // ---------- orders ----------
    fn conversion_factor(
        &self,
        db: &Connection,
        auth: &Auth,
        sku_id: &str,
        from: &str,
        to: &str,
    ) -> R<f64> {
        let row = self.one(
            db,
            "SELECT factor FROM unit_conversions WHERE tenant_id=? AND from_unit=? AND to_unit=? \
             AND (sku_id=? OR sku_id IS NULL) ORDER BY sku_id IS NULL LIMIT 1",
            &[&auth.tenant_id, &from, &to, &sku_id],
        )?;
        row.and_then(|r| r["factor"].as_f64())
            .ok_or_else(|| CoreError(400, format!("no unit conversion {from} -> {to}")))
    }
    pub fn set_unit_conversion(
        &self,
        auth: &Auth,
        from: &str,
        to: &str,
        factor: f64,
        sku_id: Option<&str>,
    ) -> R<Value> {
        self.store
            .write(|db| self.set_unit_conversion_inner(db, auth, from, to, factor, sku_id))
    }
    fn set_unit_conversion_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        from: &str,
        to: &str,
        factor: f64,
        sku_id: Option<&str>,
    ) -> R<Value> {
        db.execute("INSERT INTO unit_conversions VALUES (?,?,?,?,?,?) \
            ON CONFLICT(tenant_id, sku_id, from_unit, to_unit) DO UPDATE SET factor=excluded.factor",
            params![id(), auth.tenant_id, sku_id, from, to, factor])?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "unit_conversion.set",
            "sku",
            sku_id.unwrap_or("-"),
            Some(&json!({"fromUnit": from, "toUnit": to, "factor": factor})),
        );
        Ok(json!({"ok": true}))
    }
    fn insert_line(
        &self,
        db: &Connection,
        auth: &Auth,
        oid: &str,
        input: &Value,
        l: &Value,
    ) -> R<()> {
        let has_sku = l["skuId"].is_string() || l["skuCode"].is_string();
        let sku = if has_sku {
            Some(match l["skuId"].as_str() {
                Some(sid) => self.get_sku_inner(db, auth, sid)?,
                None => {
                    self.sku_by_code_inner(db, auth, l["skuCode"].as_str().unwrap_or_default())?
                }
            })
        } else {
            None
        };
        if sku.is_none() && l.get("attrs").is_none() {
            return err(400, "order line needs skuId/skuCode or configured attrs");
        }
        let mut qty = Qty::from_units(l["qty"].as_f64().unwrap_or(0.0));
        let unit = l["unit"].as_str().map(|s| s.to_string()).or_else(|| {
            sku.as_ref()
                .and_then(|s| s["unit"].as_str().map(|u| u.to_string()))
        });
        if let (Some(s), Some(u)) = (&sku, &unit) {
            let base = s["unit"].as_str().unwrap_or("pcs");
            if u != base {
                qty = qty.mul_ratio(self.conversion_factor(
                    db,
                    auth,
                    s["id"].as_str().unwrap_or_default(),
                    u,
                    base,
                )?);
            }
        }
        let mut price = l["unitPrice"]
            .as_f64()
            .map(Money::from_dollars)
            .or_else(|| l["unitPriceCents"].as_i64().map(Money));
        if price.is_none() {
            if let Some(s) = &sku {
                // No explicit price and no price list named: fall back to
                // the tenant's first price list (the same convention
                // create_item uses when it seeds a price), so chat/API
                // orders price from the catalogue instead of landing at $0.
                let list = match input["priceListId"].as_str() {
                    Some(l) => Some(l.to_string()),
                    None => self
                        .all(
                            db,
                            "SELECT id FROM price_lists WHERE tenant_id=? ORDER BY created_at LIMIT 1",
                            &[&auth.tenant_id],
                        )?
                        .first()
                        .and_then(|r| r["id"].as_str().map(|x| x.to_string())),
                };
                if let Some(list) = list {
                    price = self.resolve_price_inner(
                        db,
                        auth,
                        &list,
                        s["id"].as_str().unwrap_or_default(),
                        input["partnerId"].as_str(),
                    )?;
                }
            }
        }
        db.execute(
            "INSERT INTO order_lines VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                id(),
                auth.tenant_id,
                oid,
                sku.as_ref().and_then(|s| s["id"].as_str()),
                qty.0,
                unit,
                price.map(|m| m.0),
                l.get("attrs").map(|a| a.to_string()),
                l["bomRef"].as_str(),
                0i64,
                0i64,
                l["countedQty"].as_f64().map(|q| Qty::from_units(q).0)
            ],
        )?;
        Ok(())
    }
    pub fn create_order(&self, auth: &Auth, input: &Value) -> R<Value> {
        self.store
            .write(|db| self.create_order_inner(db, auth, input))
    }
    fn create_order_inner(&self, db: &Connection, auth: &Auth, input: &Value) -> R<Value> {
        let otype = OrderType::parse(input["type"].as_str().unwrap_or_default())
            .ok_or_else(|| CoreError(400, format!("unknown order type: {}", input["type"])))?;
        let lines = input["lines"].as_array().cloned().unwrap_or_default();
        if lines.is_empty() {
            return err(400, "order needs at least one line");
        }
        if let Some(p) = input["partnerId"].as_str() {
            self.get_partner_inner(db, auth, p)?;
        }
        if let Some(w) = input["warehouseId"].as_str() {
            self.get_warehouse_inner(db, auth, w)?;
        }
        if let Some(w) = input["toWarehouseId"].as_str() {
            self.get_warehouse_inner(db, auth, w)?;
        }
        if let Some(key) = input["idempotencyKey"].as_str() {
            if let Some(dup) = self.one(
                db,
                "SELECT id, type FROM orders WHERE tenant_id=? AND idempotency_key=?",
                &[&auth.tenant_id, &key],
            )? {
                if dup["type"].as_str() != Some(otype.as_str()) {
                    return err(409, "idempotency key already used with different content");
                }
                let dup_id = dup["id"].as_str().unwrap_or_default().to_string();
                return self.get_order_inner(db, auth, &dup_id); // idempotent replay
            }
        }
        let oid = id();
        {
            db.execute(
                "INSERT INTO orders VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    oid,
                    auth.tenant_id,
                    otype.as_str(),
                    OrderStatus::Draft.as_str(),
                    input["partnerId"].as_str(),
                    input["warehouseId"].as_str(),
                    input["toWarehouseId"].as_str(),
                    input["externalRef"].as_str(),
                    input["idempotencyKey"].as_str(),
                    Option::<String>::None,
                    input["note"].as_str(),
                    auth.actor,
                    now(),
                    now()
                ],
            )?;
        }
        for l in &lines {
            self.insert_line(db, auth, &oid, input, l)?;
        }
        // Snapshot the rule pack in force at creation time. Later pack
        // upgrades never rewrite this order's interpretation.
        let pack = self.active_rule_pack_inner(db, auth)?;
        let snapshot = json!({"countryCode": pack["countryCode"], "version": pack["version"],
            "effectiveDate": pack["effectiveDate"], "taxRate": pack["taxRate"],
            "taxName": pack["taxName"]});
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "order.create",
            "order",
            &oid,
            Some(&json!({"type": otype.as_str(), "lines": lines.len(),
                "ruleSnapshot": snapshot})),
        );
        self.get_order_inner(db, auth, &oid)
    }
    // ---------- inbound: OpenBizMart order slips （标准出单表） ----------
    /// Receive a standard OpenBizMart outbound slip as a completed sales
    /// order, in ONE write transaction: idempotency check, order creation,
    /// direct on-hand deduction per line, status -> completed. The slip
    /// is already paid and sold on the Mart side, so stock leaves on_hand
    /// immediately; the reserved bucket is never touched (Mart-side rule:
    /// deduct on order, no holds/locks, matching how Mart deducts its own
    /// count). A replay of the same (store_id, order_no) returns the
    /// original order with `duplicate: true` and deducts nothing again.
    pub fn receive_inbound_order(&self, auth: &Auth, slip: &Value) -> R<Value> {
        self.store
            .write(|db| self.receive_inbound_order_inner(db, auth, slip))
    }
    fn receive_inbound_order_inner(&self, db: &Connection, auth: &Auth, slip: &Value) -> R<Value> {
        let order_no = slip["order_no"].as_str().unwrap_or_default();
        let store_id = slip["store_id"].as_str().unwrap_or_default();
        if order_no.is_empty() || store_id.is_empty() {
            return err(400, "slip needs order_no and store_id");
        }
        if slip["payment"]["status"].as_str() != Some("paid") {
            return err(400, "slip payment.status must be paid");
        }
        let items = slip["items"].as_array().cloned().unwrap_or_default();
        if items.is_empty() {
            return err(400, "slip needs at least one item");
        }
        // Amount integrity: line totals must add up to the subtotal, and
        // subtotal + delivery + tax + tip must equal the charged total.
        let cents = |v: &Value| v.as_i64().unwrap_or(0);
        let line_sum: i64 = items.iter().map(|i| cents(&i["line_total_cents"])).sum();
        let amounts = &slip["amounts"];
        if line_sum != cents(&amounts["subtotal_cents"])
            || line_sum
                + cents(&amounts["delivery_fee_cents"])
                + cents(&amounts["tax_cents"])
                + cents(&amounts["tip_cents"])
                != cents(&amounts["total_cents"])
        {
            return err(400, "slip amounts do not add up");
        }
        let idem = format!("mart:{store_id}:{order_no}");
        if let Some(dup) = self.one(
            db,
            "SELECT id FROM orders WHERE tenant_id=? AND idempotency_key=?",
            &[&auth.tenant_id, &idem],
        )? {
            let oid = dup["id"].as_str().unwrap_or_default().to_string();
            let mut order = self.get_order_inner(db, auth, &oid)?;
            order["duplicate"] = json!(true);
            return Ok(order);
        }
        let warehouses = self.list_warehouses_inner(db, auth)?;
        let warehouse_id = warehouses
            .first()
            .and_then(|w| w["id"].as_str())
            .map(|x| x.to_string())
            .ok_or_else(|| CoreError(400, "tenant has no warehouse to receive orders".into()))?;
        // Resolve every line's SKU before writing anything, so an unknown
        // SKU rejects the whole slip instead of half-importing it.
        let mut lines = Vec::new();
        for i in &items {
            let code = i["sku"].as_str().unwrap_or_default();
            let sku = self
                .sku_by_code_inner(db, auth, code)
                .map_err(|_| CoreError(400, format!("unknown sku in slip: {code}")))?;
            let qty = i["qty"].as_f64().unwrap_or(0.0);
            if qty <= 0.0 {
                return err(400, format!("slip line {code} has non-positive qty"));
            }
            lines.push(json!({
                "skuId": sku["id"], "qty": qty,
                "unitPriceCents": i["unit_price_cents"],
            }));
        }
        let customer = &slip["customer"];
        let slot_txt = match slip["slot"].as_object() {
            Some(s) => format!(
                "{} {}-{}",
                s.get("date").and_then(|v| v.as_str()).unwrap_or_default(),
                s.get("start").and_then(|v| v.as_str()).unwrap_or_default(),
                s.get("end").and_then(|v| v.as_str()).unwrap_or_default()
            ),
            None => "no slot".to_string(),
        };
        let note = format!(
            "OpenBizMart {order_no} | {} | {} {} | {} | address: {} | substitutes: {} | pay {} {}",
            slip["fulfillment"].as_str().unwrap_or_default(),
            customer["name"].as_str().unwrap_or_default(),
            customer["phone"].as_str().unwrap_or_default(),
            slot_txt,
            customer["address"].as_str().unwrap_or(""),
            slip["accept_substitutes"],
            slip["payment"]["provider"].as_str().unwrap_or_default(),
            slip["payment"]["txn_id"].as_str().unwrap_or_default(),
        );
        let order = self.create_order_inner(
            db,
            auth,
            &json!({
                "type": "sales",
                "warehouseId": warehouse_id,
                "externalRef": order_no,
                "idempotencyKey": idem,
                "note": note,
                "lines": lines,
            }),
        )?;
        let oid = order["id"].as_str().unwrap_or_default().to_string();
        for l in self.lines_of(db, auth, &oid)? {
            if !self.is_stock_line(db, auth, &l) {
                continue;
            }
            let qty = Qty(l["qty_milli"].as_i64().unwrap_or(0));
            if qty.0 == 0 {
                continue;
            }
            self.move_stock(
                db,
                auth,
                l["sku_id"].as_str().unwrap_or_default(),
                &warehouse_id,
                Bucket::OnHand,
                -qty,
                "issue",
                Some(&oid),
                Some(&format!("OpenBizMart order {order_no}")),
                None,
            )?;
        }
        self.set_status(db, auth, &oid, OrderStatus::Completed)?;
        // Retain the full charged amounts per order (not just the goods
        // lines): daily closes need delivery/tax/tip segments per order,
        // and the goods-only order row cannot reconstruct them later.
        db.execute(
            "INSERT INTO order_amounts VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            params![
                oid,
                auth.tenant_id,
                cents(&amounts["subtotal_cents"]),
                cents(&amounts["discount_cents"]),
                cents(&amounts["delivery_fee_cents"]),
                cents(&amounts["tax_cents"]),
                cents(&amounts["tip_cents"]),
                cents(&amounts["total_cents"]),
                amounts["currency"].as_str().unwrap_or_default(),
                "mart",
                now()
            ],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "order.inbound_mart",
            "order",
            &oid,
            Some(&json!({"storeId": store_id, "orderNo": order_no, "slip": slip})),
        );
        let mut done = self.get_order_inner(db, auth, &oid)?;
        done["duplicate"] = json!(false);
        Ok(done)
    }

    /// Stock levels in the flat shape Mart's pullStock consumes:
    /// [{sku, qty}] with on-hand units summed across the tenant's
    /// warehouses (reserved / in-transit are not sellable counts there).
    pub fn inbound_stock_levels(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| {
            let rows = self.stock_inner(db, auth, None, None)?;
            let mut by_sku: std::collections::HashMap<String, f64> =
                std::collections::HashMap::new();
            let mut order: Vec<String> = Vec::new();
            for r in &rows {
                let code = r["code"].as_str().unwrap_or_default().to_string();
                if !by_sku.contains_key(&code) {
                    order.push(code.clone());
                }
                *by_sku.entry(code).or_insert(0.0) += r["on_hand"].as_f64().unwrap_or(0.0);
            }
            Ok(order
                .iter()
                .map(|c| json!({"sku": c, "qty": by_sku[c]}))
                .collect())
        })
    }

    pub fn get_order(&self, auth: &Auth, oid: &str) -> R<Value> {
        self.store.read(|db| self.get_order_inner(db, auth, oid))
    }
    fn get_order_inner(&self, db: &Connection, auth: &Auth, oid: &str) -> R<Value> {
        let mut o = self.must(
            self.one(
                db,
                "SELECT * FROM orders WHERE id=? AND tenant_id=?",
                &[&oid, &auth.tenant_id],
            )?,
            "order",
        )?;
        let lines = self.all(
            db,
            "SELECT l.*, s.code sku_code FROM order_lines l LEFT JOIN skus s ON s.id=l.sku_id \
             WHERE l.order_id=? AND l.tenant_id=?",
            &[&oid, &auth.tenant_id],
        )?;
        o["lines"] = json!(lines
            .into_iter()
            .map(|mut l| {
                l["qty"] = json!(Qty(l["qty_milli"].as_i64().unwrap_or(0)).units());
                l["unit_price"] = match l["unit_price_cents"].as_i64() {
                    Some(c) => json!(Money(c).dollars()),
                    None => Value::Null,
                };
                l
            })
            .collect::<Vec<_>>());
        self.attach_rule_snapshot(db, auth, &mut o)?;
        self.decorate_order(db, auth, o)
    }
    /// Attach the rule-pack snapshot stamped at creation (audit detail);
    /// orders created before snapshots existed simply omit the field.
    fn attach_rule_snapshot(&self, db: &Connection, auth: &Auth, o: &mut Value) -> R<()> {
        let oid = o["id"].as_str().unwrap_or_default().to_string();
        if let Some(a) = self.one(
            db,
            "SELECT detail FROM audit_log WHERE tenant_id=? AND action='order.create' \
             AND entity_id=? ORDER BY created_at ASC LIMIT 1",
            &[&auth.tenant_id, &oid],
        )? {
            if let Some(d) = a["detail"].as_str() {
                if let Ok(dv) = serde_json::from_str::<Value>(d) {
                    if !dv["ruleSnapshot"].is_null() {
                        o["ruleSnapshot"] = dv["ruleSnapshot"].clone();
                    }
                }
            }
        }
        Ok(())
    }
    pub fn list_orders(
        &self,
        auth: &Auth,
        otype: Option<&str>,
        status: Option<&str>,
    ) -> R<Vec<Value>> {
        self.store
            .read(|db| self.list_orders_inner(db, auth, otype, status))
    }
    fn list_orders_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        otype: Option<&str>,
        status: Option<&str>,
    ) -> R<Vec<Value>> {
        let rows = self.all(db, "SELECT * FROM orders WHERE tenant_id=? AND (? IS NULL OR type=?) AND (? IS NULL OR status=?) ORDER BY created_at DESC, rowid DESC",
            &[&auth.tenant_id, &otype, &otype, &status, &status])?;
        rows.into_iter()
            .map(|mut o| {
                self.attach_rule_snapshot(db, auth, &mut o)?;
                self.decorate_order(db, auth, o)
            })
            .collect()
    }
    fn set_status(&self, db: &Connection, auth: &Auth, oid: &str, status: OrderStatus) -> R<()> {
        db.execute(
            "UPDATE orders SET status=?, updated_at=? WHERE id=? AND tenant_id=?",
            params![status.as_str(), now(), oid, auth.tenant_id],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            &format!("order.{}", status.as_str()),
            "order",
            oid,
            None,
        );
        Ok(())
    }
    fn lines_of(&self, db: &Connection, auth: &Auth, oid: &str) -> R<Vec<Value>> {
        self.all(
            db,
            "SELECT * FROM order_lines WHERE order_id=? AND tenant_id=?",
            &[&oid, &auth.tenant_id],
        )
    }
    fn is_stock_line(&self, db: &Connection, auth: &Auth, l: &Value) -> bool {
        let Some(sku_id) = l["sku_id"].as_str() else {
            return false;
        };
        match self.one(
            db,
            "SELECT kind FROM skus WHERE id=? AND tenant_id=?",
            &[&sku_id, &auth.tenant_id],
        ) {
            Ok(Some(s)) => s["kind"].as_str() == Some("stock"),
            _ => true,
        }
    }
    pub fn confirm_order(&self, auth: &Auth, oid: &str) -> R<Value> {
        self.store
            .write(|db| self.confirm_order_inner(db, auth, oid))
    }
    fn confirm_order_inner(&self, db: &Connection, auth: &Auth, oid: &str) -> R<Value> {
        let o = self.get_order_inner(db, auth, oid)?;
        let status = OrderStatus::parse(o["status"].as_str().unwrap_or_default());
        if status != OrderStatus::Draft {
            return err(
                409,
                format!("cannot confirm order in status {}", status.as_str()),
            );
        }
        let otype = OrderType::parse(o["type"].as_str().unwrap_or_default())
            .ok_or_else(|| CoreError(500, "corrupt order type".into()))?;
        let wh = o["warehouse_id"].as_str().unwrap_or_default().to_string();
        if wh.is_empty() {
            return err(400, "order has no warehouse");
        }
        // count diffs need current stock before taking the write lock path
        let lines = self.lines_of(db, auth, oid)?;
        for l in &lines {
            if !self.is_stock_line(db, auth, l) {
                continue;
            }
            let sku = l["sku_id"].as_str().unwrap_or_default();
            let qty = Qty(l["qty_milli"].as_i64().unwrap_or(0));
            match otype {
                OrderType::Sales => {
                    let avail: i64 = db.query_row(
                        "SELECT COALESCE(SUM(CASE WHEN bucket='on_hand' THEN qty_milli                          WHEN bucket='reserved' THEN -qty_milli ELSE 0 END),0)                          FROM movements WHERE tenant_id=? AND sku_id=? AND warehouse_id=?",
                        params![auth.tenant_id, sku, wh], |r| r.get(0))?;
                    if qty.0 > avail {
                        return err(
                            409,
                            format!(
                                "insufficient available stock: need {}, available {}",
                                qty.units(),
                                Qty(avail).units()
                            ),
                        );
                    }
                    self.move_stock(
                        db,
                        auth,
                        sku,
                        &wh,
                        Bucket::Reserved,
                        qty,
                        "reserve",
                        Some(oid),
                        None,
                        None,
                    )?;
                }
                OrderType::Purchase => {
                    self.move_stock(
                        db,
                        auth,
                        sku,
                        &wh,
                        Bucket::InTransit,
                        qty,
                        "in_transit",
                        Some(oid),
                        None,
                        None,
                    )?;
                }
                OrderType::Return => {
                    self.move_stock(
                        db,
                        auth,
                        sku,
                        &wh,
                        Bucket::OnHand,
                        qty,
                        "receipt",
                        Some(oid),
                        None,
                        None,
                    )?;
                }
                OrderType::Count => {
                    let counted = l["counted_milli"]
                        .as_i64()
                        .ok_or_else(|| CoreError(400, "count line missing countedQty".into()))?;
                    let cur: i64 = db.query_row(
                        "SELECT COALESCE(SUM(qty_milli),0) FROM movements WHERE tenant_id=? AND sku_id=? AND warehouse_id=? AND bucket='on_hand'",
                        params![auth.tenant_id, sku, wh], |r| r.get(0))?;
                    let diff = Qty(counted - cur);
                    if diff != Qty::ZERO {
                        self.move_stock(
                            db,
                            auth,
                            sku,
                            &wh,
                            Bucket::OnHand,
                            diff,
                            "adjust",
                            Some(oid),
                            Some("stock count"),
                            None,
                        )?;
                    }
                }
                OrderType::Transfer => {}
            }
        }
        let next = match otype {
            OrderType::Count | OrderType::Return => OrderStatus::Completed,
            OrderType::Purchase | OrderType::Sales | OrderType::Transfer => OrderStatus::Confirmed,
        };
        self.set_status(db, auth, oid, next)?;
        self.get_order_inner(db, auth, oid)
    }
    pub fn ship_order(&self, auth: &Auth, oid: &str, shipped: Option<&Value>) -> R<Value> {
        self.store
            .write(|db| self.ship_order_inner(db, auth, oid, shipped))
    }
    fn ship_order_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        oid: &str,
        shipped: Option<&Value>,
    ) -> R<Value> {
        let o = self.get_order_inner(db, auth, oid)?;
        if OrderStatus::parse(o["status"].as_str().unwrap_or_default()) != OrderStatus::Confirmed {
            return err(409, format!("cannot ship order in status {}", o["status"]));
        }
        let otype = OrderType::parse(o["type"].as_str().unwrap_or_default())
            .ok_or_else(|| CoreError(500, "corrupt order type".into()))?;
        if !matches!(otype, OrderType::Sales | OrderType::Transfer) {
            return err(400, format!("{} orders do not ship", otype.as_str()));
        }
        let wh = o["warehouse_id"].as_str().unwrap_or_default().to_string();
        let mut all_shipped = true;
        for l in self.lines_of(db, auth, oid)? {
            let ordered = Qty(l["qty_milli"].as_i64().unwrap_or(0));
            let already = Qty(l["shipped_milli"].as_i64().unwrap_or(0));
            let remaining = ordered - already;
            // shipped map = quantity shipping now; absent = ship all remaining
            let qty = shipped
                .and_then(|s| s[l["id"].as_str().unwrap_or_default()].as_f64())
                .map(Qty::from_units)
                .unwrap_or(remaining);
            if qty.0 < 0 || qty.0 > remaining.0 {
                return err(
                    400,
                    format!(
                        "ship qty {} exceeds remaining {}",
                        qty.units(),
                        remaining.units()
                    ),
                );
            }
            if qty.0 < remaining.0 {
                all_shipped = false;
            }
            if qty.0 == 0 {
                continue;
            }
            db.execute(
                "UPDATE order_lines SET shipped_milli=? WHERE id=? AND tenant_id=?",
                params![already.0 + qty.0, l["id"].as_str(), auth.tenant_id],
            )?;
            if !self.is_stock_line(db, auth, &l) {
                continue;
            }
            let sku = l["sku_id"].as_str().unwrap_or_default();
            self.move_stock(
                db,
                auth,
                sku,
                &wh,
                Bucket::OnHand,
                -qty,
                "issue",
                Some(oid),
                None,
                None,
            )?;
            match otype {
                OrderType::Sales => {
                    self.move_stock(
                        db,
                        auth,
                        sku,
                        &wh,
                        Bucket::Reserved,
                        -qty,
                        "release",
                        Some(oid),
                        None,
                        None,
                    )?;
                }
                OrderType::Transfer => {
                    let to = o["to_warehouse_id"].as_str().unwrap_or_default();
                    self.move_stock(
                        db,
                        auth,
                        sku,
                        to,
                        Bucket::InTransit,
                        qty,
                        "in_transit",
                        Some(oid),
                        None,
                        None,
                    )?;
                }
                OrderType::Purchase | OrderType::Return | OrderType::Count => {}
            }
        }
        if all_shipped {
            self.set_status(db, auth, oid, OrderStatus::Shipped)?;
        }
        self.get_order_inner(db, auth, oid)
    }
    pub fn receive_order(&self, auth: &Auth, oid: &str, received: Option<&Value>) -> R<Value> {
        self.store
            .write(|db| self.receive_order_inner(db, auth, oid, received))
    }
    fn receive_order_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        oid: &str,
        received: Option<&Value>,
    ) -> R<Value> {
        let o = self.get_order_inner(db, auth, oid)?;
        let otype = OrderType::parse(o["type"].as_str().unwrap_or_default())
            .ok_or_else(|| CoreError(500, "corrupt order type".into()))?;
        let status = OrderStatus::parse(o["status"].as_str().unwrap_or_default());
        let ok = match otype {
            OrderType::Purchase => status == OrderStatus::Confirmed,
            OrderType::Sales | OrderType::Return | OrderType::Transfer | OrderType::Count => {
                status == OrderStatus::Shipped
            }
        };
        if !ok {
            return err(
                409,
                format!("cannot receive order in status {}", status.as_str()),
            );
        }
        let mut shortages: Vec<String> = Vec::new();
        for l in self.lines_of(db, auth, oid)? {
            let expected = if otype == OrderType::Purchase {
                Qty(l["qty_milli"].as_i64().unwrap_or(0))
            } else {
                let shipped = l["shipped_milli"].as_i64().unwrap_or(0);
                Qty(if shipped != 0 {
                    shipped
                } else {
                    l["qty_milli"].as_i64().unwrap_or(0)
                })
            };
            let qty = received
                .and_then(|s| s[l["id"].as_str().unwrap_or_default()].as_f64())
                .map(Qty::from_units)
                .unwrap_or(expected);
            db.execute(
                "UPDATE order_lines SET received_milli=? WHERE id=? AND tenant_id=?",
                params![qty.0, l["id"].as_str(), auth.tenant_id],
            )?;
            if qty < expected {
                shortages.push(format!(
                    "{}: expected {}, received {}",
                    l["sku_id"].as_str().unwrap_or("line"),
                    expected.units(),
                    qty.units()
                ));
            }
            if !self.is_stock_line(db, auth, &l) {
                continue;
            }
            let sku = l["sku_id"].as_str().unwrap_or_default();
            match otype {
                OrderType::Purchase => {
                    let wh = o["warehouse_id"].as_str().unwrap_or_default();
                    self.move_stock(
                        db,
                        auth,
                        sku,
                        wh,
                        Bucket::InTransit,
                        -expected,
                        "in_transit",
                        Some(oid),
                        None,
                        None,
                    )?;
                    self.move_stock(
                        db,
                        auth,
                        sku,
                        wh,
                        Bucket::OnHand,
                        qty,
                        "receipt",
                        Some(oid),
                        None,
                        None,
                    )?;
                }
                OrderType::Transfer => {
                    let to = o["to_warehouse_id"].as_str().unwrap_or_default();
                    self.move_stock(
                        db,
                        auth,
                        sku,
                        to,
                        Bucket::InTransit,
                        -expected,
                        "in_transit",
                        Some(oid),
                        None,
                        None,
                    )?;
                    self.move_stock(
                        db,
                        auth,
                        sku,
                        to,
                        Bucket::OnHand,
                        qty,
                        "receipt",
                        Some(oid),
                        None,
                        None,
                    )?;
                }
                // sales receipt = customer confirmation, no stock change
                OrderType::Sales | OrderType::Return | OrderType::Count => {}
            }
        }
        if !shortages.is_empty() {
            db.execute(
                "UPDATE orders SET shortage_note=? WHERE id=? AND tenant_id=?",
                params![shortages.join("; "), oid, auth.tenant_id],
            )?;
        }
        self.set_status(
            db,
            auth,
            oid,
            if shortages.is_empty() {
                OrderStatus::Completed
            } else {
                OrderStatus::Received
            },
        )?;
        let mut order = self.get_order_inner(db, auth, oid)?;
        order["shortages"] = json!(shortages);
        Ok(order)
    }
    pub fn cancel_order(&self, auth: &Auth, oid: &str, reason: &str) -> R<Value> {
        self.store
            .write(|db| self.cancel_order_inner(db, auth, oid, reason))
    }
    fn cancel_order_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        oid: &str,
        reason: &str,
    ) -> R<Value> {
        let o = self.get_order_inner(db, auth, oid)?;
        let status = OrderStatus::parse(o["status"].as_str().unwrap_or_default());
        match status {
            OrderStatus::Draft | OrderStatus::Confirmed => {}
            s @ (OrderStatus::Shipped
            | OrderStatus::Received
            | OrderStatus::Completed
            | OrderStatus::Cancelled) => {
                return err(409, format!("cannot cancel order in status {}", s.as_str()))
            }
        }
        let otype = OrderType::parse(o["type"].as_str().unwrap_or_default())
            .ok_or_else(|| CoreError(500, "corrupt order type".into()))?;
        if status == OrderStatus::Confirmed {
            for l in self.lines_of(db, auth, oid)? {
                if !self.is_stock_line(db, auth, &l) {
                    continue;
                }
                let sku = l["sku_id"].as_str().unwrap_or_default();
                let wh = o["warehouse_id"].as_str().unwrap_or_default();
                let qty =
                    -Qty(l["qty_milli"].as_i64().unwrap_or(0)
                        - l["shipped_milli"].as_i64().unwrap_or(0));
                let why = if reason.is_empty() {
                    "order cancelled"
                } else {
                    reason
                };
                match otype {
                    OrderType::Sales => {
                        self.move_stock(
                            db,
                            auth,
                            sku,
                            wh,
                            Bucket::Reserved,
                            qty,
                            "reversal",
                            Some(oid),
                            Some(why),
                            None,
                        )?;
                    }
                    OrderType::Purchase => {
                        self.move_stock(
                            db,
                            auth,
                            sku,
                            wh,
                            Bucket::InTransit,
                            qty,
                            "reversal",
                            Some(oid),
                            Some(why),
                            None,
                        )?;
                    }
                    OrderType::Return | OrderType::Transfer | OrderType::Count => {}
                }
            }
        }
        self.set_status(db, auth, oid, OrderStatus::Cancelled)?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "order.cancel.reason",
            "order",
            oid,
            Some(&json!({"reason": reason})),
        );
        self.get_order_inner(db, auth, oid)
    }
    pub fn update_order_lines(&self, auth: &Auth, oid: &str, lines: &[Value]) -> R<Value> {
        self.store
            .write(|db| self.update_order_lines_inner(db, auth, oid, lines))
    }
    fn update_order_lines_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        oid: &str,
        lines: &[Value],
    ) -> R<Value> {
        let o = self.get_order_inner(db, auth, oid)?;
        if OrderStatus::parse(o["status"].as_str().unwrap_or_default()) != OrderStatus::Draft {
            return err(
                409,
                "only draft orders can be changed; cancel and recreate otherwise",
            );
        }
        let before = self.lines_of(db, auth, oid)?;
        {
            db.execute(
                "DELETE FROM order_lines WHERE order_id=? AND tenant_id=?",
                params![oid, auth.tenant_id],
            )?;
        }
        for l in lines {
            self.insert_line(db, auth, oid, &json!({}), l)?;
        }
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "order.change",
            "order",
            oid,
            Some(&json!({"before": before, "after": lines})),
        );
        self.get_order_inner(db, auth, oid)
    }

    // ---------- proposals (AI propose -> human confirm) ----------
    pub fn create_proposal(
        &self,
        auth: &Auth,
        ptype: &str,
        payload: &Value,
        idempotency_key: Option<&str>,
    ) -> R<Value> {
        self.store
            .write(|db| self.create_proposal_inner(db, auth, ptype, payload, idempotency_key))
    }
    /// Onboarding mutex: while a tenant has no config profile (onboarding
    /// not completed), business proposals are refused at the core, so an
    /// onboarding answer can never be captured by the AI command channel
    /// and turned into an order / adjustment / payment proposal. This is
    /// structural: it holds for the admin UI, the built-in AI and MCP
    /// alike, because all of them go through create_proposal.
    fn require_onboarded(&self, db: &Connection, auth: &Auth, ptype: &str) -> R<()> {
        const BUSINESS: [&str; 15] = [
            "create_order",
            "adjust_stock",
            "update_sku",
            "create_partner",
            "create_item",
            "record_payment",
            "sync_books",
            "send_daily_close",
            "set_bom",
            "create_work_order",
            "issue_work_order",
            "set_work_order_costs",
            "complete_work_order",
            "cancel_work_order",
            "record_scrap",
        ];
        if !BUSINESS.contains(&ptype) {
            return Ok(());
        }
        let raw = self.setting_inner(db, auth, "config_profile")?;
        let profile: Value = raw
            .and_then(|r| serde_json::from_str::<Value>(&r).ok())
            .unwrap_or_else(|| json!({}));
        let region = profile["region"].as_str().unwrap_or("");
        if region.is_empty() {
            return err(
                409,
                "onboarding incomplete: business proposals are closed until the config profile is confirmed",
            );
        }
        Ok(())
    }

    fn create_proposal_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        ptype: &str,
        payload: &Value,
        idempotency_key: Option<&str>,
    ) -> R<Value> {
        self.require_onboarded(db, auth, ptype)?;
        // Production proposals are gated on the tenant's business type and
        // enriched here (BOM required lines, resolved warehouses, cost
        // previews), so the stored payload itself carries everything the
        // confirmation card and the executor need — for chat, REST and MCP
        // proposals alike.
        let payload = &self.prepare_production_proposal(db, auth, ptype, payload)?;
        let content_hash = hash_key(&format!("{ptype}:{}", payload));
        if let Some(key) = idempotency_key {
            if let Some(dup) = self.one(
                db,
                "SELECT * FROM proposals WHERE tenant_id=? AND idempotency_key=?",
                &[&auth.tenant_id, &key],
            )? {
                if dup["content_hash"].as_str() != Some(content_hash.as_str()) {
                    return err(409, "idempotency key already used with different content");
                }
                return Ok(
                    json!({"id": dup["id"], "type": dup["type"], "status": dup["status"],
                    "payload": serde_json::from_str::<Value>(dup["payload"].as_str().unwrap_or("{}")).unwrap_or(json!({}))}),
                );
            }
        }
        let pid = id();
        let data_version: i64 = db.query_row(
            "SELECT COUNT(*) FROM movements WHERE tenant_id=?",
            params![auth.tenant_id],
            |r| r.get(0),
        )?;
        db.execute(
            "INSERT INTO proposals VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                pid,
                auth.tenant_id,
                ptype,
                payload.to_string(),
                "pending",
                auth.actor,
                Option::<String>::None,
                Option::<String>::None,
                idempotency_key,
                content_hash,
                now_plus_days(7),
                data_version,
                now(),
                Option::<String>::None
            ],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "proposal.create",
            "proposal",
            &pid,
            Some(&json!({"type": ptype})),
        );
        Ok(json!({"id": pid, "type": ptype, "status": "pending", "payload": payload}))
    }
    pub fn list_proposals(&self, auth: &Auth, status: Option<&str>) -> R<Vec<Value>> {
        self.store
            .read(|db| self.list_proposals_inner(db, auth, status))
    }
    fn list_proposals_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        status: Option<&str>,
    ) -> R<Vec<Value>> {
        let rows = self.all(db, "SELECT * FROM proposals WHERE tenant_id=? AND (? IS NULL OR status=?) ORDER BY created_at DESC, rowid DESC",
            &[&auth.tenant_id, &status, &status])?;
        Ok(rows
            .into_iter()
            .map(|mut p| {
                p["payload"] = serde_json::from_str(p["payload"].as_str().unwrap_or("{}"))
                    .unwrap_or(json!({}));
                p
            })
            .collect())
    }
    pub fn get_proposal(&self, auth: &Auth, pid: &str) -> R<Value> {
        self.store.read(|db| self.get_proposal_inner(db, auth, pid))
    }
    fn get_proposal_inner(&self, db: &Connection, auth: &Auth, pid: &str) -> R<Value> {
        let mut p = self.must(
            self.one(
                db,
                "SELECT * FROM proposals WHERE id=? AND tenant_id=?",
                &[&pid, &auth.tenant_id],
            )?,
            "proposal",
        )?;
        p["payload"] =
            serde_json::from_str(p["payload"].as_str().unwrap_or("{}")).unwrap_or(json!({}));
        Ok(p)
    }
    pub fn decide_proposal(&self, auth: &Auth, pid: &str, approve: bool) -> R<Value> {
        self.store
            .write(|db| self.decide_proposal_inner(db, auth, pid, approve))
    }
    fn decide_proposal_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        pid: &str,
        approve: bool,
    ) -> R<Value> {
        let p = self.get_proposal_inner(db, auth, pid)?;
        if p["status"].as_str() != Some("pending") {
            return err(
                409,
                format!(
                    "proposal already {}",
                    p["status"].as_str().unwrap_or_default()
                ),
            );
        }
        if approve {
            // Same onboarding mutex on the confirm side: a pending business
            // proposal must not post while onboarding is incomplete.
            self.require_onboarded(db, auth, p["type"].as_str().unwrap_or_default())?;
            let expect = hash_key(&format!(
                "{}:{}",
                p["type"].as_str().unwrap_or_default(),
                p["payload"]
            ));
            if p["content_hash"].as_str() != Some(expect.as_str()) {
                return err(409, "proposal content was modified after submission");
            }
            if let Some(exp) = p["expires_at"].as_str() {
                if exp < now().as_str() {
                    return err(409, "proposal expired");
                }
            }
            let stock_affecting = matches!(
                p["type"].as_str(),
                Some("adjust_stock")
                    | Some("ship_order")
                    | Some("confirm_order")
                    | Some("issue_work_order")
                    | Some("complete_work_order")
                    | Some("record_scrap")
            );
            if stock_affecting {
                let current: i64 = db.query_row(
                    "SELECT COUNT(*) FROM movements WHERE tenant_id=?",
                    params![auth.tenant_id],
                    |r| r.get(0),
                )?;
                if p["data_version"].as_i64() != Some(current) {
                    return err(
                        409,
                        "stock data changed since proposal; re-propose with fresh data",
                    );
                }
            }
        }
        let result = if approve {
            Some(self.execute_proposal(
                db,
                auth,
                p["type"].as_str().unwrap_or_default(),
                &p["payload"],
            )?)
        } else {
            None
        };
        db.execute("UPDATE proposals SET status=?, decided_by=?, decided_at=?, result=? WHERE id=? AND tenant_id=?",
            params![if approve { "approved" } else { "rejected" }, auth.actor, now(),
                    result.as_ref().map(|r| r.to_string()), pid, auth.tenant_id])?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            if approve {
                "proposal.approve"
            } else {
                "proposal.reject"
            },
            "proposal",
            pid,
            Some(&json!({"type": p["type"]})),
        );
        Ok(
            json!({"id": pid, "status": if approve { "approved" } else { "rejected" }, "result": result}),
        )
    }
    fn execute_proposal(
        &self,
        db: &Connection,
        auth: &Auth,
        ptype: &str,
        payload: &Value,
    ) -> R<Value> {
        match ptype {
            "create_order" => self.create_order_inner(db, auth, payload),
            "confirm_order" => {
                self.confirm_order_inner(db, auth, payload["orderId"].as_str().unwrap_or_default())
            }
            "ship_order" => self.ship_order_inner(
                db,
                auth,
                payload["orderId"].as_str().unwrap_or_default(),
                None,
            ),
            "receive_order" => self.receive_order_inner(
                db,
                auth,
                payload["orderId"].as_str().unwrap_or_default(),
                None,
            ),
            "cancel_order" => self.cancel_order_inner(
                db,
                auth,
                payload["orderId"].as_str().unwrap_or_default(),
                payload["reason"].as_str().unwrap_or_default(),
            ),
            "update_warehouse" => self.update_warehouse_inner(
                db,
                auth,
                payload["warehouseId"].as_str().unwrap_or_default(),
                payload["name"].as_str().unwrap_or_default(),
            ),
            "update_sku" => self.update_sku_inner(
                db,
                auth,
                payload["skuId"].as_str().unwrap_or_default(),
                payload,
            ),
            "adjust_stock" => self.adjust_stock_inner(
                db,
                auth,
                payload["skuId"].as_str().unwrap_or_default(),
                payload["warehouseId"].as_str().unwrap_or_default(),
                Qty::from_units(payload["delta"].as_f64().unwrap_or(0.0)),
                payload["reason"].as_str().unwrap_or("proposal"),
            ),
            "set_price" => self.set_price_inner(
                db,
                auth,
                payload["priceListId"].as_str().unwrap_or_default(),
                payload["skuId"].as_str().unwrap_or_default(),
                payload["price"].as_f64().map(Money::from_dollars),
                payload["partnerId"].as_str(),
                payload["multiplier"].as_f64(),
            ),
            "create_partner" => {
                let roles: Vec<String> = payload["roles"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|r| r.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                self.create_partner_inner(
                    db,
                    auth,
                    payload["name"].as_str().unwrap_or_default(),
                    &roles,
                    payload,
                )
            }
            "create_item" => {
                let prod = self.create_product_inner(
                    db,
                    auth,
                    payload["name"].as_str().unwrap_or_default(),
                    payload["category"].as_str(),
                )?;
                let code = payload["code"]
                    .as_str()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| format!("ITEM-{}", id()[..8].to_uppercase()));
                let sku = self.create_sku_inner(
                    db,
                    auth,
                    prod["id"].as_str().unwrap_or_default(),
                    &code,
                    payload,
                )?;
                if let Some(price) = payload["price"].as_f64() {
                    let lists = self.all(
                        db,
                        "SELECT id FROM price_lists WHERE tenant_id=? ORDER BY created_at LIMIT 1",
                        &[&auth.tenant_id],
                    )?;
                    let list_id = match lists.first() {
                        Some(l) => l["id"].as_str().unwrap_or_default().to_string(),
                        None => self.create_price_list_inner(db, auth, "价格表", "USD")?["id"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    };
                    self.set_price_inner(
                        db,
                        auth,
                        &list_id,
                        sku["id"].as_str().unwrap_or_default(),
                        Some(Money::from_dollars(price)),
                        None,
                        None,
                    )?;
                }
                if let Some(opening) = payload["openingQty"].as_f64() {
                    if opening != 0.0 {
                        let whs = self.list_warehouses_inner(db, auth)?;
                        // Opening stock lands in the warehouse named by the
                        // proposal (warehouseId) when it is one of ours;
                        // otherwise the first warehouse, as before.
                        let named = payload["warehouseId"]
                            .as_str()
                            .and_then(|wid| whs.iter().find(|w| w["id"].as_str() == Some(wid)));
                        if let Some(w) = named.or_else(|| whs.first()) {
                            self.adjust_stock_inner(
                                db,
                                auth,
                                sku["id"].as_str().unwrap_or_default(),
                                w["id"].as_str().unwrap_or_default(),
                                Qty::from_units(opening),
                                "期初库存",
                            )?;
                        }
                    }
                }
                Ok(json!({"product": prod, "sku": sku, "code": code}))
            }
            "record_payment" => self.record_payment_inner(db, auth, payload),
            "set_bom" => self.set_bom_inner(db, auth, payload),
            "create_work_order" => self.create_work_order_inner(db, auth, payload),
            "issue_work_order" => self.issue_work_order_inner(db, auth, payload),
            "set_work_order_costs" => self.set_work_order_costs_inner(db, auth, payload),
            "complete_work_order" => self.complete_work_order_inner(db, auth, payload),
            "cancel_work_order" => self.cancel_work_order_inner(db, auth, payload),
            "record_scrap" => self.record_scrap_inner(db, auth, payload),
            "send_daily_close" => {
                // Approval only authorizes the push: the HTTP call to
                // OpenBizBooks must not run inside this write transaction
                // (it would hold the single writer on network I/O). The
                // server performs the push right after approval via
                // send_daily_close() and records the outcome on the close.
                let close_no = payload["closeNo"].as_str().unwrap_or_default();
                let close = self.get_daily_close_inner(db, auth, close_no)?;
                match close["status"].as_str() {
                    Some("draft") | Some("failed") => {}
                    Some("sent") => {
                        return err(409, format!("daily close {close_no} is already sent"))
                    }
                    other => {
                        return err(
                            409,
                            format!("daily close {close_no} cannot be sent from status {other:?}"),
                        )
                    }
                }
                if self.books_endpoint_inner(db, auth)?.is_none() {
                    return err(
                        409,
                        "OpenBizBooks is not connected yet: save its endpoint and key first",
                    );
                }
                Ok(json!({"closeNo": close_no, "date": close["date"],
                    "pushRequired": true}))
            }
            "sync_books" => {
                // Human confirmed: mark payment synced to the books. The books
                // side records the accounting entry; we only track the state.
                if let Some(pid) = payload["paymentId"].as_str() {
                    db.execute(
                        "UPDATE payments SET sync_status='synced' WHERE id=? AND tenant_id=?",
                        params![pid, auth.tenant_id],
                    )?;
                }
                self.audit(
                    db,
                    &auth.tenant_id,
                    &auth.actor,
                    "books.sync",
                    "payment",
                    payload["paymentId"].as_str().unwrap_or_default(),
                    Some(&json!({"externalRef": payload["externalRef"]})),
                );
                Ok(json!({"synced": true, "externalRef": payload["externalRef"]}))
            }
            other => err(400, format!("unknown proposal type: {other}")),
        }
    }

    // ---------- payments / receivables / reminders / books link ----------
    fn order_money_inner(&self, db: &Connection, auth: &Auth, oid: &str) -> R<(i64, i64)> {
        let total: i64 = db.query_row(
            "SELECT COALESCE(SUM(qty_milli*COALESCE(unit_price_cents,0)/1000),0) FROM order_lines WHERE order_id=? AND tenant_id=?",
            params![oid, auth.tenant_id], |r| r.get(0))?;
        let paid: i64 = db.query_row(
            "SELECT COALESCE(SUM(amount_cents),0) FROM payments WHERE order_id=? AND tenant_id=?",
            params![oid, auth.tenant_id],
            |r| r.get(0),
        )?;
        Ok((total, paid))
    }
    fn decorate_order(&self, db: &Connection, auth: &Auth, mut o: Value) -> R<Value> {
        let oid = o["id"].as_str().unwrap_or_default().to_string();
        let (total, paid) = self.order_money_inner(db, auth, &oid)?;
        o["total_cents"] = json!(total);
        o["paid_cents"] = json!(paid);
        o["due_cents"] = json!(total - paid);
        o["total"] = json!(Money(total).dollars());
        o["paid"] = json!(Money(paid).dollars());
        o["due"] = json!(Money(total - paid).dollars());
        if let Some(pid) = o["partner_id"].as_str() {
            if let Ok(Some(p)) = self.one(
                db,
                "SELECT name FROM partners WHERE id=? AND tenant_id=?",
                &[&pid, &auth.tenant_id],
            ) {
                o["partner_name"] = p["name"].clone();
            }
        }
        Ok(o)
    }
    pub fn record_payment(&self, auth: &Auth, input: &Value) -> R<Value> {
        self.store
            .write(|db| self.record_payment_inner(db, auth, input))
    }
    fn record_payment_inner(&self, db: &Connection, auth: &Auth, input: &Value) -> R<Value> {
        let oid = input["orderId"].as_str().unwrap_or_default();
        let order = self.get_order_inner(db, auth, oid)?;
        let amount = input["amount"]
            .as_f64()
            .map(Money::from_dollars)
            .ok_or_else(|| CoreError(400, "amount required".into()))?;
        if amount.0 <= 0 {
            return err(400, "amount must be positive");
        }
        let (total, paid) = self.order_money_inner(db, auth, oid)?;
        if total > 0 && paid + amount.0 > total {
            return err(
                409,
                format!(
                    "payment exceeds amount due ({})",
                    Money(total - paid).dollars()
                ),
            );
        }
        let connected = self.setting_inner(db, auth, "books_connected")?.as_deref() == Some("1");
        let pid = id();
        let ext = input["externalRef"]
            .as_str()
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("obs-pay-{pid}"));
        db.execute(
            "INSERT INTO payments VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            params![
                pid,
                auth.tenant_id,
                oid,
                order["partner_id"].as_str(),
                amount.0,
                input["method"].as_str(),
                input["note"].as_str(),
                ext,
                if connected {
                    "pending_sync"
                } else {
                    "not_connected"
                },
                auth.actor,
                now()
            ],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "payment.record",
            "order",
            oid,
            Some(&json!({"amountCents": amount.0, "externalRef": ext})),
        );
        // Books sync is a proposal: human confirms before anything is sent.
        let mut proposal_id = Value::Null;
        if connected {
            let prop = self.create_proposal_inner(
                db,
                auth,
                "sync_books",
                &json!({
                "paymentId": pid, "externalRef": ext, "orderId": oid,
                "partnerId": order["partner_id"], "amount": amount.dollars(),
                "method": input["method"], "kind": "payment_received"}),
                None,
            )?;
            proposal_id = prop["id"].clone();
        }
        let fresh = self.get_order_inner(db, auth, oid)?;
        Ok(
            json!({"id": pid, "orderId": oid, "amount": amount.dollars(),
            "externalRef": ext, "syncStatus": if connected {"pending_sync"} else {"not_connected"},
            "syncProposalId": proposal_id, "order": self.decorate_order(db, auth, fresh)?}),
        )
    }
    pub fn list_payments(&self, auth: &Auth, order_id: Option<&str>) -> R<Vec<Value>> {
        self.store.read(|db| self.all(db,
            "SELECT * FROM payments WHERE tenant_id=? AND (? IS NULL OR order_id=?) ORDER BY created_at DESC, rowid DESC",
            &[&auth.tenant_id, &order_id, &order_id]))
    }
    /// Who owes money and who still has goods unshipped, per partner.
    pub fn receivables(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| {
            let orders = self.list_orders_inner(db, auth, None, None)?;
            let mut by: std::collections::BTreeMap<String, Value> = Default::default();
            for o in orders {
                if o["status"].as_str() == Some("cancelled") {
                    continue;
                }
                let o = self.decorate_order(db, auth, o)?;
                let due = o["due_cents"].as_i64().unwrap_or(0);
                let unshipped = matches!(o["status"].as_str(), Some("draft") | Some("confirmed"));
                if due <= 0 && !unshipped {
                    continue;
                }
                let key = o["partner_id"].as_str().unwrap_or("").to_string();
                let e = by.entry(key).or_insert_with(|| {
                    json!({
                    "partner_id": o["partner_id"], "partner_name": o["partner_name"],
                    "due_cents": 0, "due": 0.0, "unshipped_orders": 0, "orders": []})
                });
                e["due_cents"] = json!(e["due_cents"].as_i64().unwrap_or(0) + due.max(0));
                if unshipped {
                    e["unshipped_orders"] = json!(e["unshipped_orders"].as_i64().unwrap_or(0) + 1);
                }
                if let Some(a) = e["orders"].as_array_mut() {
                    a.push(json!({
                    "id": o["id"], "status": o["status"], "type": o["type"],
                    "total": o["total"], "paid": o["paid"], "due": o["due"],
                    "created_at": o["created_at"]}));
                }
            }
            let mut out: Vec<Value> = by.into_values().collect();
            for e in &mut out {
                e["due"] = json!(Money(e["due_cents"].as_i64().unwrap_or(0)).dollars());
            }
            out.sort_by_key(|e| -e["due_cents"].as_i64().unwrap_or(0));
            Ok(out)
        })
    }
    /// Proactive reminders, most urgent first: ship, collect, restock, overstock.
    pub fn reminders(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| {
            let mut out: Vec<Value> = Vec::new();
            for o in self.list_orders_inner(db, auth, None, Some("confirmed"))? {
                let o = self.decorate_order(db, auth, o)?;
                out.push(json!({"kind": "ship", "priority": 1, "orderId": o["id"],
                    "title": format!("待发货：{}", o["partner_name"].as_str().unwrap_or("客户订单")),
                    "detail": "订单已确认，尚未发货。", "action": "ship"}));
            }
            for r in self.receivables_inner(db, auth)? {
                let due = r["due_cents"].as_i64().unwrap_or(0);
                if due > 0 {
                    out.push(json!({"kind": "collect", "priority": 2,
                        "partnerId": r["partner_id"],
                        "title": format!("待收款：{} 欠 {}", r["partner_name"].as_str().unwrap_or("客户"), Money(due).dollars()),
                        "detail": "发货后尚未收清，可登记收款。", "action": "collect", "due": Money(due).dollars()}));
                }
            }
            for a in self.alerts_inner(db, auth, 90)? {
                let (kind, pri) = match a["type"].as_str() {
                    Some("out_of_stock") => ("out_of_stock", 3),
                    Some("low_stock") => ("low_stock", 3),
                    Some("overstock") => ("overstock", 4),
                    _ => continue,
                };
                out.push(json!({"kind": kind, "priority": pri, "code": a["code"],
                    "title": format!("{}：{}", if kind == "overstock" { "库存积压" } else if kind == "out_of_stock" { "已经断货" } else { "库存偏低" }, a["code"].as_str().unwrap_or("")),
                    "detail": format!("在库 {}，可售 {}。", a["on_hand"], a["available"]),
                    "action": "restock"}));
            }
            out.sort_by_key(|r| r["priority"].as_i64().unwrap_or(9));
            Ok(out)
        })
    }
    fn receivables_inner(&self, db: &Connection, auth: &Auth) -> R<Vec<Value>> {
        // same computation as receivables(), inside an open read
        let orders = self.list_orders_inner(db, auth, None, None)?;
        let mut by: std::collections::BTreeMap<String, Value> = Default::default();
        for o in orders {
            if o["status"].as_str() == Some("cancelled") {
                continue;
            }
            if !matches!(o["status"].as_str(), Some("shipped") | Some("received")) {
                continue;
            }
            let o = self.decorate_order(db, auth, o)?;
            let due = o["due_cents"].as_i64().unwrap_or(0);
            if due <= 0 {
                continue;
            }
            let key = o["partner_id"].as_str().unwrap_or("").to_string();
            let e = by.entry(key).or_insert_with(|| {
                json!({
                "partner_id": o["partner_id"], "partner_name": o["partner_name"], "due_cents": 0})
            });
            e["due_cents"] = json!(e["due_cents"].as_i64().unwrap_or(0) + due);
        }
        Ok(by.into_values().collect())
    }
    fn setting_inner(&self, db: &Connection, auth: &Auth, key: &str) -> R<Option<String>> {
        let row = self.one(
            db,
            "SELECT value FROM tenant_settings WHERE tenant_id=? AND key=?",
            &[&auth.tenant_id, &key],
        )?;
        Ok(row.and_then(|r| r["value"].as_str().map(|s| s.to_string())))
    }
    pub fn books_status(&self, auth: &Auth) -> R<Value> {
        self.store.read(|db| {
            let connected =
                self.setting_inner(db, auth, "books_connected")?.as_deref() == Some("1");
            let pending: i64 = db.query_row(
                "SELECT COUNT(*) FROM payments WHERE tenant_id=? AND sync_status='pending_sync'",
                params![auth.tenant_id],
                |r| r.get(0),
            )?;
            let synced: i64 = db.query_row(
                "SELECT COUNT(*) FROM payments WHERE tenant_id=? AND sync_status='synced'",
                params![auth.tenant_id],
                |r| r.get(0),
            )?;
            Ok(
                json!({"connected": connected, "pendingSync": pending, "synced": synced,
                "booksName": self.setting_inner(db, auth, "books_name")?}),
            )
        })
    }
    pub fn set_books_link(&self, auth: &Auth, connected: bool, name: Option<&str>) -> R<Value> {
        self.store.write(|db| {
            for (k, v) in [("books_connected", if connected { "1" } else { "0" }),
                           ("books_name", name.unwrap_or("OpenBizBooks"))] {
                db.execute("INSERT INTO tenant_settings VALUES (?,?,?) ON CONFLICT(tenant_id,key) DO UPDATE SET value=excluded.value",
                    params![auth.tenant_id, k, v])?;
            }
            self.audit(db, &auth.tenant_id, &auth.actor, "books.link", "tenant", &auth.tenant_id,
                Some(&json!({"connected": connected})));
            Ok(json!({"connected": connected}))
        })
    }

    // ---------- daily close （日结单） -> OpenBizBooks ----------
    // One close per store per day aggregates that day's completed sales
    // orders and is pushed to OpenBizBooks (contract:
    // openbizstock.daily-close/v1). A sent close is immutable; orders
    // completed later for the same date go into a revision close
    // (DC-yyyymmdd-R1, -R2, ...) containing only the incremental orders.
    // Mart orders contribute their retained per-order segments
    // (order_amounts); other orders contribute goods from their lines
    // with zero delivery/tax segments, and the payload notes say so.
    fn tenant_tz_inner(&self, db: &Connection, auth: &Auth) -> R<(String, i64, bool)> {
        let profile: Value = self
            .setting_inner(db, auth, "config_profile")?
            .and_then(|r| serde_json::from_str(&r).ok())
            .unwrap_or(json!({}));
        let name = self
            .setting_inner(db, auth, "timezone")?
            .filter(|s| !s.is_empty())
            .or_else(|| {
                profile["timezone"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
            });
        let offset = self
            .setting_inner(db, auth, "tz_offset_minutes")?
            .and_then(|s| s.parse::<i64>().ok())
            .or_else(|| profile["utcOffsetMinutes"].as_i64());
        match offset {
            Some(o) => Ok((name.unwrap_or_else(|| "UTC".to_string()), o, true)),
            None => Ok(("UTC".to_string(), 0, false)),
        }
    }

    fn close_row(c: &Value) -> Value {
        let mut out = c.clone();
        out["payload"] =
            serde_json::from_str(c["payload"].as_str().unwrap_or("{}")).unwrap_or(json!({}));
        out["order_ids"] =
            serde_json::from_str(c["order_ids"].as_str().unwrap_or("[]")).unwrap_or(json!([]));
        out
    }
    fn get_daily_close_inner(&self, db: &Connection, auth: &Auth, close_no: &str) -> R<Value> {
        let row = self.must(
            self.one(
                db,
                "SELECT * FROM daily_closes WHERE tenant_id=? AND close_no=?",
                &[&auth.tenant_id, &close_no],
            )?,
            "daily close",
        )?;
        Ok(Self::close_row(&row))
    }
    pub fn get_daily_close(&self, auth: &Auth, close_no: &str) -> R<Value> {
        self.store
            .read(|db| self.get_daily_close_inner(db, auth, close_no))
    }
    pub fn list_daily_closes(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| {
            let rows = self.all(
                db,
                "SELECT * FROM daily_closes WHERE tenant_id=? ORDER BY date DESC, created_at DESC, rowid DESC",
                &[&auth.tenant_id],
            )?;
            Ok(rows.iter().map(Self::close_row).collect())
        })
    }

    pub fn build_daily_close(&self, auth: &Auth, date: Option<&str>) -> R<Value> {
        self.store
            .write(|db| self.build_daily_close_inner(db, auth, date))
    }
    fn build_daily_close_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        date: Option<&str>,
    ) -> R<Value> {
        let (tz_label, offset_min, tz_configured) = self.tenant_tz_inner(db, auth)?;
        let date = match date {
            Some(d) => {
                if parse_date(d).is_none() {
                    return err(400, format!("invalid date: {d} (want YYYY-MM-DD)"));
                }
                d.to_string()
            }
            None => local_date(&now(), offset_min).unwrap_or_else(|| now()[..10].to_string()),
        };
        let orders = self.all(
            db,
            "SELECT * FROM orders WHERE tenant_id=? AND type='sales' AND status='completed' \
             ORDER BY created_at ASC, rowid ASC",
            &[&auth.tenant_id],
        )?;
        let eligible: Vec<Value> = orders
            .into_iter()
            .filter(|o| {
                local_date(o["created_at"].as_str().unwrap_or_default(), offset_min).as_deref()
                    == Some(date.as_str())
            })
            .collect();
        let closes = self.all(
            db,
            "SELECT * FROM daily_closes WHERE tenant_id=? AND date=? \
             ORDER BY created_at ASC, rowid ASC",
            &[&auth.tenant_id, &date],
        )?;
        let mut sent_covered: Vec<String> = Vec::new();
        let mut sent_count: i64 = 0;
        let mut draft: Option<Value> = None;
        for c in &closes {
            let ids: Vec<String> =
                serde_json::from_str(c["order_ids"].as_str().unwrap_or("[]")).unwrap_or_default();
            match c["status"].as_str() {
                Some("sent") => {
                    sent_count += 1;
                    sent_covered.extend(ids);
                }
                Some("draft") | Some("failed") if draft.is_none() => {
                    draft = Some(c.clone());
                }
                Some("draft") | Some("failed") => {}
                _ => {}
            }
        }
        let new_orders: Vec<Value> = eligible
            .into_iter()
            .filter(|o| {
                let oid = o["id"].as_str().unwrap_or_default();
                !sent_covered.iter().any(|x| x == oid)
            })
            .collect();
        if draft.is_none() && new_orders.is_empty() && sent_count > 0 {
            // Nothing new to close: return the latest close for the date
            // unchanged (a sent close is never rebuilt).
            let latest = closes.last().cloned().unwrap_or(json!({}));
            return Ok(Self::close_row(&latest));
        }
        // Retained per-order segments (Mart slips), keyed by order id.
        let amount_rows = self.all(
            db,
            "SELECT * FROM order_amounts WHERE tenant_id=?",
            &[&auth.tenant_id],
        )?;
        let amounts: std::collections::HashMap<String, Value> = amount_rows
            .into_iter()
            .map(|r| (r["order_id"].as_str().unwrap_or_default().to_string(), r))
            .collect();
        // Production segment + per-line cost only exist for production /
        // mixed tenants (contract §3); a distribution tenant's payload is
        // byte-for-byte what it was before the production module.
        let production_enabled = self.business_type_inner(db, auth)?.as_str() != "distribution";
        let (mut goods, mut discount, mut delivery, mut tax, mut tip, mut total) =
            (0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
        let (mut mart_count, mut other_count, mut legacy_mart) = (0i64, 0i64, 0i64);
        let mut currencies: Vec<String> = Vec::new();
        let mut order_entries: Vec<Value> = Vec::new();
        let mut order_ids: Vec<String> = Vec::new();
        for o in &new_orders {
            let oid = o["id"].as_str().unwrap_or_default().to_string();
            let order_no = o["external_ref"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(&oid)
                .to_string();
            let is_mart = amounts.contains_key(&oid)
                || o["idempotency_key"]
                    .as_str()
                    .map(|k| k.starts_with("mart:"))
                    .unwrap_or(false);
            let (g, dsc, del, tx, tp, tot) = match amounts.get(&oid) {
                Some(a) => {
                    let seg = |k: &str| a[k].as_i64().unwrap_or(0);
                    let (g, del, tx, tp, tot) = (
                        seg("subtotal_cents"),
                        seg("delivery_fee_cents"),
                        seg("tax_cents"),
                        seg("tip_cents"),
                        seg("total_cents"),
                    );
                    // Per-order integrity assertion: never close a day
                    // whose segments do not reconcile with the charged
                    // total; fail the whole build instead of closing
                    // silently wrong numbers.
                    if g + del + tx + tp != tot {
                        return err(
                            422,
                            format!(
                                "order {order_no} amounts do not add up: goods {g} + delivery {del} + tax {tx} + tip {tp} != total {tot}"
                            ),
                        );
                    }
                    let cur = a["currency"].as_str().unwrap_or_default().to_string();
                    if !cur.is_empty() && !currencies.contains(&cur) {
                        currencies.push(cur);
                    }
                    (g, seg("discount_cents"), del, tx, tp, tot)
                }
                None => {
                    // No retained segments (offline order, or a Mart order
                    // received before amount retention existed): goods
                    // from the lines, every other segment zero.
                    let (line_total, _) = self.order_money_inner(db, auth, &oid)?;
                    if is_mart {
                        legacy_mart += 1;
                    }
                    (line_total, 0, 0, 0, 0, line_total)
                }
            };
            if is_mart {
                mart_count += 1;
            } else {
                other_count += 1;
            }
            goods += g;
            discount += dsc;
            delivery += del;
            tax += tx;
            tip += tp;
            total += tot;
            let mut entry = json!({"order_no": order_no, "total_cents": tot});
            if production_enabled {
                entry["lines"] = json!(self.close_order_lines_inner(db, auth, &oid)?);
            }
            order_entries.push(entry);
            order_ids.push(oid);
        }
        if goods + delivery + tax + tip != total {
            return err(422, "daily close amounts do not add up");
        }
        if currencies.len() > 1 {
            return err(
                422,
                format!(
                    "daily close mixes currencies ({}); split the books by currency first",
                    currencies.join(", ")
                ),
            );
        }
        let profile: Value = self
            .setting_inner(db, auth, "config_profile")?
            .and_then(|r| serde_json::from_str(&r).ok())
            .unwrap_or(json!({}));
        let currency = currencies.into_iter().next().unwrap_or_else(|| {
            profile["currency"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("USD")
                .to_string()
        });
        let mut notes: Vec<String> = Vec::new();
        if tz_configured {
            let sign = if offset_min < 0 { "-" } else { "+" };
            let abs = offset_min.abs();
            notes.push(format!(
                "按租户时区 {tz_label}（UTC{sign}{:02}:{:02}）汇总当日已完成销售订单。",
                abs / 60,
                abs % 60
            ));
        } else {
            notes.push("租户未配置时区，按 UTC 口径汇总当日已完成销售订单。".to_string());
        }
        if discount != 0 {
            notes.push(format!(
                "优惠额 {discount} 分按 Mart 出单表原始字段汇总；Mart 口径下商品小计与商品行合计一致，优惠未在日结总额中重复扣减（总额 = 商品小计 + 配送费 + 税额 + 小费）。"
            ));
        }
        if other_count > 0 {
            notes.push(format!(
                "其中 {other_count} 单为非线上订单，无配送费与税额拆分，税额以 Mart 线上订单实收税额为准。"
            ));
        }
        if legacy_mart > 0 {
            notes.push(format!(
                "其中 {legacy_mart} 单为金额留存上线前接收的线上订单，仅有商品额（按订单行汇总），配送费与税额按 0 计。"
            ));
        }
        let ymd = date.replace('-', "");
        let close_no = match &draft {
            Some(d) => d["close_no"].as_str().unwrap_or_default().to_string(),
            None if sent_count == 0 => format!("DC-{ymd}"),
            None => format!("DC-{ymd}-R{sent_count}"),
        };
        if sent_count > 0 && draft.is_none() {
            notes.push("修订单：仅含先前日结单送达后新增的订单，不重复计入已结订单。".to_string());
        }
        let tenant_name: String = db
            .query_row(
                "SELECT name FROM tenants WHERE id=?",
                params![auth.tenant_id],
                |r| r.get(0),
            )
            .unwrap_or_default();
        let idem = format!("stock:{}:{}", auth.tenant_id, close_no);
        let mut payload = json!({
            "schema": "openbizstock.daily-close/v1",
            "close_no": close_no,
            "idempotency_key": idem,
            "store": {"name": tenant_name, "tenant_ref": auth.tenant_id},
            "period": {"date": date, "timezone": tz_label},
            "currency": currency,
            "amounts": {
                "goods_subtotal_cents": goods, "discount_cents": discount,
                "delivery_fee_cents": delivery, "tax_cents": tax,
                "tip_cents": tip, "total_cents": total},
            "order_count": order_ids.len(), "mart_order_count": mart_count,
            "other_order_count": other_count,
            "orders": order_entries,
            "notes": notes,
            "generated_at": now(),
        });
        if production_enabled {
            payload["production"] =
                self.daily_close_production_inner(db, auth, &date, offset_min)?;
        }
        let order_ids_json = json!(order_ids).to_string();
        match &draft {
            Some(d) => {
                db.execute(
                    "UPDATE daily_closes SET payload=?, order_ids=?, status='draft', \
                     last_error=NULL, updated_at=? WHERE id=? AND tenant_id=?",
                    params![
                        payload.to_string(),
                        order_ids_json,
                        now(),
                        d["id"].as_str().unwrap_or_default(),
                        auth.tenant_id
                    ],
                )?;
            }
            None => {
                db.execute(
                    "INSERT INTO daily_closes VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                    params![
                        id(),
                        auth.tenant_id,
                        close_no,
                        date,
                        "draft",
                        payload.to_string(),
                        order_ids_json,
                        Option::<String>::None,
                        Option::<String>::None,
                        idem,
                        now(),
                        now(),
                        Option::<String>::None
                    ],
                )?;
            }
        }
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "daily_close.build",
            "daily_close",
            &close_no,
            Some(&json!({"date": date, "orderCount": order_ids.len(),
                "totalCents": total})),
        );
        self.get_daily_close_inner(db, auth, &close_no)
    }

    // ---- OpenBizBooks connection for daily closes. The API key is
    // write-only: it is stored in tenant_settings, never returned by any
    // read, never logged and never part of a daily-close payload. ----
    fn books_endpoint_inner(&self, db: &Connection, auth: &Auth) -> R<Option<String>> {
        Ok(self
            .setting_inner(db, auth, "books.endpoint")?
            .filter(|s| !s.is_empty()))
    }
    pub fn set_books_config(&self, auth: &Auth, endpoint: &str, api_key: Option<&str>) -> R<Value> {
        let endpoint = endpoint.trim().trim_end_matches('/');
        if !(endpoint.starts_with("https://") || endpoint.starts_with("http://")) {
            return err(400, "books endpoint must be an http(s) URL");
        }
        let endpoint = endpoint.to_string();
        self.store.write(|db| {
            let upsert = |key: &str, value: &str| -> R<()> {
                db.execute(
                    "INSERT INTO tenant_settings VALUES (?,?,?) \
                     ON CONFLICT(tenant_id,key) DO UPDATE SET value=excluded.value",
                    params![auth.tenant_id, key, value],
                )?;
                Ok(())
            };
            upsert("books.endpoint", &endpoint)?;
            if let Some(k) = api_key.filter(|k| !k.is_empty()) {
                upsert("books.api_key", k)?;
            }
            // Keep the legacy books link state coherent for books_status.
            upsert("books_connected", "1")?;
            upsert("books_name", "OpenBizBooks")?;
            let configured = self
                .setting_inner(db, auth, "books.api_key")?
                .map(|s| !s.is_empty())
                .unwrap_or(false);
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                "books.config",
                "tenant",
                &auth.tenant_id,
                Some(&json!({"endpoint": endpoint, "apiKeyConfigured": configured})),
            );
            Ok(json!({"endpoint": endpoint, "apiKeyConfigured": configured}))
        })
    }
    pub fn books_config(&self, auth: &Auth) -> R<Value> {
        self.store.read(|db| {
            Ok(json!({
                "endpoint": self.books_endpoint_inner(db, auth)?,
                "apiKeyConfigured": self
                    .setting_inner(db, auth, "books.api_key")?
                    .map(|s| !s.is_empty())
                    .unwrap_or(false),
            }))
        })
    }
    /// Push one daily close to OpenBizBooks and record the outcome on the
    /// close row. Synchronous (blocking HTTP): callers on async runtimes
    /// must run it on a blocking thread. A close already marked sent is
    /// not pushed again; the stored receipt is reported as a duplicate.
    pub fn send_daily_close(&self, auth: &Auth, close_no: &str) -> R<Value> {
        let close = self.get_daily_close(auth, close_no)?;
        if close["status"].as_str() == Some("sent") {
            return Ok(json!({"ok": true, "duplicate": true, "close_no": close_no,
                "receipt_id": close["books_receipt_id"]}));
        }
        if !matches!(close["status"].as_str(), Some("draft") | Some("failed")) {
            return err(
                409,
                format!(
                    "daily close {close_no} cannot be sent from status {}",
                    close["status"].as_str().unwrap_or_default()
                ),
            );
        }
        let (endpoint, api_key) = self.store.read(|db| {
            let ep = self.books_endpoint_inner(db, auth)?.ok_or_else(|| {
                CoreError(
                    409,
                    "OpenBizBooks is not connected yet: save its endpoint and key first".into(),
                )
            })?;
            let key = self
                .setting_inner(db, auth, "books.api_key")?
                .filter(|s| !s.is_empty())
                .ok_or_else(|| CoreError(409, "OpenBizBooks api key is not configured".into()))?;
            Ok((ep, key))
        })?;
        let url = format!("{}/api/inbound/daily-close", endpoint.trim_end_matches('/'));
        match push_to_books(&url, &api_key, &close["payload"]) {
            Ok((receipt_id, duplicate)) => {
                let rid = receipt_id.clone();
                self.store.write(|db| {
                    db.execute(
                        "UPDATE daily_closes SET status='sent', books_receipt_id=?, \
                         last_error=NULL, sent_at=?, updated_at=? \
                         WHERE tenant_id=? AND close_no=?",
                        params![rid, now(), now(), auth.tenant_id, close_no],
                    )?;
                    self.audit(
                        db,
                        &auth.tenant_id,
                        &auth.actor,
                        "daily_close.send",
                        "daily_close",
                        close_no,
                        Some(&json!({"receiptId": rid, "duplicate": duplicate})),
                    );
                    Ok(())
                })?;
                Ok(
                    json!({"ok": true, "duplicate": duplicate, "close_no": close_no,
                    "receipt_id": receipt_id}),
                )
            }
            Err(msg) => {
                let m = msg.clone();
                let _ = self.store.write(|db| {
                    db.execute(
                        "UPDATE daily_closes SET status='failed', last_error=?, updated_at=? \
                         WHERE tenant_id=? AND close_no=?",
                        params![m, now(), auth.tenant_id, close_no],
                    )?;
                    self.audit(
                        db,
                        &auth.tenant_id,
                        &auth.actor,
                        "daily_close.send_failed",
                        "daily_close",
                        close_no,
                        Some(&json!({"error": m})),
                    );
                    Ok(())
                });
                err(502, format!("books push failed: {msg}"))
            }
        }
    }

    // ---- Config profile: the structured truth source for per-customer
    // configuration (region/currency/tax/language/pricing/...). Fixed UI
    // options are only shortcuts; any country can be configured, unknown
    // rule packs are stored as user-confirmed drafts marked unverified.
    // Historical documents keep their own price snapshots and are never
    // rewritten when the profile changes.
    pub fn config_profile(&self, auth: &Auth) -> R<Value> {
        self.store.read(|db| {
            let raw = self.setting_inner(db, auth, "config_profile")?;
            Ok(raw
                .and_then(|r| serde_json::from_str::<Value>(&r).ok())
                .unwrap_or_else(|| json!({})))
        })
    }
    pub fn set_config_profile(&self, auth: &Auth, profile: &Value) -> R<Value> {
        if !profile.is_object() {
            return err(400, "config profile must be an object");
        }
        // business_type gates the production module (contract §1):
        // distribution (default) | production | mixed.
        if let Some(bt) = profile.get("business_type") {
            match bt.as_str() {
                Some("distribution") | Some("production") | Some("mixed") => {}
                _ => {
                    return err(
                        400,
                        "business_type must be distribution, production or mixed",
                    )
                }
            }
        }
        let mut merged = self.config_profile(auth)?;
        if let (Some(dst), Some(src)) = (merged.as_object_mut(), profile.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        merged["updatedAt"] = json!(now());
        let text = merged.to_string();
        self.store.write(|db| {
            db.execute(
                "INSERT INTO tenant_settings VALUES (?,?,?) \
                 ON CONFLICT(tenant_id,key) DO UPDATE SET value=excluded.value",
                params![auth.tenant_id, "config_profile", text],
            )?;
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                "config_profile.update",
                "tenant",
                &auth.tenant_id,
                Some(&merged),
            );
            Ok(merged.clone())
        })
    }

    // ---- Country rule packs (L1): versioned, dated, sourced. The config
    // profile references a pack version. A policy check never edits a pack:
    // the AI searches the web (official tax authority first), submits the
    // evidence here, and this core computes the diff and stores it as a
    // pending proposal card. Only an explicit human confirmation promotes
    // it to a new pack version (+1). Unconfirmed proposals stay drafts
    // marked unverified and never reach live documents. Historical orders
    // keep the rule snapshot stamped at creation time.
    pub fn rule_packs() -> Vec<Value> {
        vec![
            json!({"countryCode":"SG","country":"新加坡","version":1,"status":"verified",
                "taxName":"消费税（GST）","taxRate":9,"currency":"SGD",
                "registrationThreshold":1000000,"registrationThresholdCurrency":"SGD",
                "invoiceNowRequirement":"自愿登记且设立未满 6 个月的公司，自 2025 年 11 月 1 日起须经 InvoiceNow 向税务局传送发票数据",
                "effectiveDate":"2024-01-01",
                "sources":[{"publisher":"新加坡税务局（IRAS）《消费税企业通用指南》第 17 版（2026 年 1 月 30 日），经 LookupTax 核对",
                    "url":"https://www.lookuptax.com/tax-map/singapore","publishedDate":"2026-01-30"}]}),
            json!({"countryCode":"CA-ON","country":"加拿大·安大略省","version":1,"status":"verified",
                "taxName":"统一销售税（HST）","taxRate":13,"currency":"CAD",
                "registrationThreshold":30000,"registrationThresholdCurrency":"CAD",
                "effectiveDate":"2010-07-01",
                "sources":[{"publisher":"加拿大税务局（CRA）消费税／统一销售税税率表",
                    "url":"https://www.canada.ca/en/revenue-agency/services/tax/businesses/topics/gst-hst-businesses/charge-collect-which-rate/calculator.html","publishedDate":"2025-04-01"}]}),
        ]
    }
    fn pack_field_label(field: &str) -> String {
        match field {
            "taxRate" => "税率（%）".to_string(),
            "taxName" => "税种".to_string(),
            "currency" => "币种".to_string(),
            "registrationThreshold" => "强制登记门槛".to_string(),
            "invoiceNowRequirement" => "电子发票（InvoiceNow）要求".to_string(),
            other => other.to_string(),
        }
    }
    /// The pack currently in force for this tenant: a confirmed tenant pack
    /// if one exists, else the curated registry pack for the profile's
    /// country, else a draft marker (never silently invented numbers).
    pub fn active_rule_pack(&self, auth: &Auth) -> R<Value> {
        self.store.read(|db| self.active_rule_pack_inner(db, auth))
    }
    fn active_rule_pack_inner(&self, db: &Connection, auth: &Auth) -> R<Value> {
        if let Some(raw) = self.setting_inner(db, auth, "rule_pack_active")? {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                return Ok(v);
            }
        }
        let profile = self.config_profile(auth)?;
        let code = profile["rulePackCountry"].as_str().unwrap_or("");
        let by_name = Self::rule_packs()
            .into_iter()
            .find(|p| p["countryCode"] == json!(code) || p["country"] == profile["region"]);
        Ok(by_name.unwrap_or_else(|| {
            json!({"countryCode": code, "country": profile["region"], "version": 0,
            "status":"draft-unverified","taxName": profile["taxName"], "taxRate": profile["taxRate"],
            "currency": profile["currency"], "effectiveDate": null, "sources": []})
        }))
    }
    fn save_setting(&self, db: &Connection, auth: &Auth, key: &str, value: &Value) -> R<()> {
        db.execute(
            "INSERT INTO tenant_settings VALUES (?,?,?) \
             ON CONFLICT(tenant_id,key) DO UPDATE SET value=excluded.value",
            params![auth.tenant_id, key, value.to_string()],
        )?;
        Ok(())
    }
    fn get_setting_json(&self, db: &Connection, auth: &Auth, key: &str) -> R<Value> {
        let raw = self.setting_inner(db, auth, key)?;
        Ok(raw
            .and_then(|r| serde_json::from_str::<Value>(&r).ok())
            .unwrap_or(json!(null)))
    }
    /// Policy check, step 1: the AI (or the user pasting AI results) submits
    /// freshly searched evidence. Every proposed change must cite a source
    /// URL that is listed in `sources`; key numbers without retrieval
    /// evidence are rejected outright — model memory may not set tax rates.
    /// Returns the proposal card (diff vs the active pack). Nothing is
    /// applied at this stage.
    pub fn policy_check(&self, auth: &Auth, input: &Value) -> R<Value> {
        let country = input["countryCode"].as_str().unwrap_or("");
        if country.is_empty() {
            return err(400, "countryCode is required");
        }
        let sources = input["sources"].as_array().cloned().unwrap_or_default();
        if sources.is_empty() {
            return err(
                400,
                "政策检索必须附来源出处：没有检索证据，不能提出规则变更",
            );
        }
        let mut urls: Vec<String> = Vec::new();
        for s in &sources {
            let u = s["url"].as_str().unwrap_or("");
            if !u.starts_with("https://") {
                return err(400, "每个来源都必须给出可打开的 https 链接");
            }
            urls.push(u.to_string());
        }
        let effective = input["effectiveDate"].as_str().unwrap_or("");
        if effective.len() != 10 {
            return err(400, "必须给出政策生效日期（YYYY-MM-DD）");
        }
        let changes = input["changes"].as_array().cloned().unwrap_or_default();
        if changes.is_empty() {
            return err(400, "没有差异点：检索结论与现行规则一致时无需提议");
        }
        let active = self.active_rule_pack(auth)?;
        if active["countryCode"].as_str() != Some(country) {
            return err(400, "检索的国家与当前配置档案的国家不一致");
        }
        let mut diff = Vec::new();
        for c in &changes {
            let field = c["field"].as_str().unwrap_or("");
            let src = c["sourceUrl"].as_str().unwrap_or("");
            if field.is_empty() || c["newValue"].is_null() {
                return err(400, "每项变更必须写明字段与新值");
            }
            if !urls.iter().any(|u| u == src) {
                return err(
                    400,
                    "关键数字必须有检索证据：变更项的来源链接不在来源清单中，已拒绝",
                );
            }
            let from = active[field].clone();
            if from == c["newValue"] {
                continue; // searched, but identical to current pack: not a diff
            }
            diff.push(
                json!({"field": field, "label": Self::pack_field_label(field),
                "from": from, "to": c["newValue"], "fact": c["fact"],
                "sourceUrl": src}),
            );
        }
        if diff.is_empty() {
            return Ok(json!({"status":"no_change","countryCode": country,
                "message":"检索证据显示现行规则包与最新政策一致，无需更新",
                "activeVersion": active["version"], "sources": sources}));
        }
        let proposal = json!({
            "id": id(), "status": "pending_confirmation",
            "countryCode": country, "query": input["query"],
            "summary": input["summary"], "sources": sources,
            "publishedDate": input["publishedDate"], "effectiveDate": effective,
            "baseVersion": active["version"], "diff": diff,
            "createdAt": now(),
            "notice": "未确认前不生效：现行单据仍按旧版规则包处理，历史单据保留当时快照、不回溯改动；确认后新版仅适用于生效日起的新单据。"});
        let text = proposal.clone();
        self.store.write(|db| {
            self.save_setting(db, auth, "rule_pack_proposal", &text)?;
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                "rule_pack.policy_check",
                "rule_pack",
                country,
                Some(&text),
            );
            Ok(proposal.clone())
        })
    }
    pub fn rule_pack_proposal(&self, auth: &Auth) -> R<Value> {
        self.store.read(|db| {
            let p = self.get_setting_json(db, auth, "rule_pack_proposal")?;
            let h = self.get_setting_json(db, auth, "rule_pack_history")?;
            Ok(json!({"proposal": p, "history": h, "active": self.active_rule_pack_inner(db, auth)?}))
        })
    }
    /// Policy check, step 2a: keep the proposal as an unverified draft.
    /// Explicitly does NOT touch the active pack or the profile.
    pub fn keep_rule_pack_draft(&self, auth: &Auth, proposal_id: &str) -> R<Value> {
        let pid = proposal_id.to_string();
        self.store.write(|db| {
            let mut p = self.get_setting_json(db, auth, "rule_pack_proposal")?;
            if p["id"].as_str() != Some(pid.as_str()) {
                return err(404, "proposal not found");
            }
            p["status"] = json!("draft_unverified");
            p["keptAt"] = json!(now());
            self.save_setting(db, auth, "rule_pack_proposal", &p)?;
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                "rule_pack.keep_draft",
                "rule_pack",
                p["countryCode"].as_str().unwrap_or(""),
                Some(&p),
            );
            Ok(p)
        })
    }
    /// Policy check, step 2b: human confirmation promotes the proposal to a
    /// new pack version (+1), stamps the confirmation time, and points the
    /// config profile at the new version. Only fields in the confirmed diff
    /// change; historical orders keep their creation-time snapshot.
    pub fn confirm_rule_pack(&self, auth: &Auth, proposal_id: &str) -> R<Value> {
        let pid = proposal_id.to_string();
        self.store.write(|db| {
            let mut p = self.get_setting_json(db, auth, "rule_pack_proposal")?;
            if p["id"].as_str() != Some(pid.as_str()) {
                return err(404, "proposal not found");
            }
            if p["status"].as_str() != Some("pending_confirmation") {
                return err(409, "该提议已处理，不能重复确认");
            }
            let mut pack = self.active_rule_pack_inner(db, auth)?;
            let base = pack["version"].as_i64().unwrap_or(0);
            if p["baseVersion"].as_i64() != Some(base) {
                return err(409, "规则包已更新，该提议基于旧版本，请重新检索核对");
            }
            for d in p["diff"].as_array().cloned().unwrap_or_default() {
                if let Some(f) = d["field"].as_str() {
                    pack[f] = d["to"].clone();
                }
            }
            pack["version"] = json!(base + 1);
            pack["status"] = json!("verified");
            pack["effectiveDate"] = p["effectiveDate"].clone();
            pack["sources"] = p["sources"].clone();
            pack["confirmedAt"] = json!(now());
            pack["confirmedFromProposal"] = json!(pid);
            self.save_setting(db, auth, "rule_pack_active", &pack)?;
            let mut hist = self
                .get_setting_json(db, auth, "rule_pack_history")?
                .as_array()
                .cloned()
                .unwrap_or_default();
            hist.push(pack.clone());
            self.save_setting(db, auth, "rule_pack_history", &json!(hist))?;
            p["status"] = json!("confirmed");
            p["confirmedAt"] = pack["confirmedAt"].clone();
            p["newVersion"] = json!(base + 1);
            self.save_setting(db, auth, "rule_pack_proposal", &p)?;
            // Point the config profile at the new pack version. Read it on
            // this same connection: opening a nested read inside the write
            // transaction would lock the settings table.
            let mut profile = self.get_setting_json(db, auth, "config_profile")?;
            if !profile.is_object() {
                profile = json!({});
            }
            profile["rulePackCountry"] = pack["countryCode"].clone();
            profile["rulePackVersion"] = json!(base + 1);
            profile["rulePackEffectiveDate"] = pack["effectiveDate"].clone();
            profile["packSource"] = json!("verified-rule-pack");
            profile["taxVerified"] = json!(true);
            if !pack["taxRate"].is_null() {
                profile["taxRate"] = pack["taxRate"].clone();
            }
            if !pack["taxName"].is_null() {
                profile["taxName"] = pack["taxName"].clone();
            }
            self.save_setting(db, auth, "config_profile", &profile)?;
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                "rule_pack.confirm",
                "rule_pack",
                pack["countryCode"].as_str().unwrap_or(""),
                Some(&pack),
            );
            Ok(json!({"pack": pack, "profile": profile}))
        })
    }

    // ---- AI memory: stored in the customer's own tenant archive ----
    pub fn ai_memories(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| self.ai_memories_inner(db, auth))
    }
    fn ai_memories_inner(&self, db: &Connection, auth: &Auth) -> R<Vec<Value>> {
        self.all(
            db,
            "SELECT id,kind,subject,content,source,created_at,updated_at \
            FROM ai_memories WHERE tenant_id=? ORDER BY kind, subject",
            &[&auth.tenant_id],
        )
    }
    pub fn upsert_ai_memory(
        &self,
        auth: &Auth,
        kind: &str,
        subject: &str,
        content: &str,
        source: &str,
    ) -> R<Value> {
        const KINDS: [&str; 7] = [
            "preference",
            "frequent_partner",
            "frequent_item",
            "price_habit",
            "reminder_pref",
            "context",
            "note",
        ];
        if !KINDS.contains(&kind) {
            return err(400, "unknown memory kind");
        }
        if subject.trim().is_empty() || content.trim().is_empty() {
            return err(400, "memory subject and content are required");
        }
        let (kind, subject, content, source) = (
            kind.to_string(),
            subject.trim().to_string(),
            content.trim().chars().take(500).collect::<String>(),
            source.to_string(),
        );
        self.store.write(|db| {
            db.execute(
                "INSERT INTO ai_memories VALUES (?,?,?,?,?,?,?,?) \
                ON CONFLICT(tenant_id,kind,subject) DO UPDATE SET \
                content=excluded.content, source=excluded.source, updated_at=excluded.updated_at",
                params![
                    id(),
                    auth.tenant_id,
                    kind,
                    subject,
                    content,
                    source,
                    now(),
                    now()
                ],
            )?;
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                "ai_memory.upsert",
                "ai_memory",
                &subject,
                Some(&json!({"kind": kind})),
            );
            Ok(json!({"ok": true, "kind": kind, "subject": subject}))
        })
    }
    pub fn delete_ai_memory(&self, auth: &Auth, mem_id: &str) -> R<Value> {
        let mem_id = mem_id.to_string();
        self.store.write(|db| {
            let n = db.execute(
                "DELETE FROM ai_memories WHERE tenant_id=? AND id=?",
                params![auth.tenant_id, mem_id],
            )?;
            if n == 0 {
                return err(404, "memory not found");
            }
            self.audit(
                db,
                &auth.tenant_id,
                &auth.actor,
                "ai_memory.delete",
                "ai_memory",
                &mem_id,
                None,
            );
            Ok(json!({"ok": true}))
        })
    }
    pub fn import_ai_memories(&self, auth: &Auth, items: &[Value]) -> R<Value> {
        let mut n = 0;
        for m in items {
            let (k, subj, c) = (
                m["kind"].as_str().unwrap_or("note"),
                m["subject"].as_str().unwrap_or(""),
                m["content"].as_str().unwrap_or(""),
            );
            if !subj.is_empty() && !c.is_empty() {
                self.upsert_ai_memory(auth, k, subj, c, "sync")?;
                n += 1;
            }
        }
        Ok(json!({"imported": n}))
    }
    /// Proactive briefing from real tenant data only; nothing invented.
    pub fn ai_briefing(&self, auth: &Auth) -> R<Value> {
        self.store.read(|db| {
            let count = |sql: &str| -> R<i64> {
                Ok(db.query_row(sql, params![auth.tenant_id], |r| r.get(0))?)
            };
            let ship =
                count("SELECT COUNT(*) FROM orders WHERE tenant_id=? AND status='confirmed'")?;
            let due_cents: i64 = self
                .receivables_inner(db, auth)?
                .iter()
                .map(|r| r["due_cents"].as_i64().unwrap_or(0))
                .sum();
            let alerts = self.alerts_inner(db, auth, 90)?;
            let low = alerts
                .iter()
                .filter(|a| matches!(a["type"].as_str(), Some("low_stock") | Some("out_of_stock")))
                .count();
            let pending =
                count("SELECT COUNT(*) FROM proposals WHERE tenant_id=? AND status='pending'")?;
            let memories = self.ai_memories_inner(db, auth)?;
            let context = memories
                .iter()
                .find(|m| m["kind"].as_str() == Some("context"))
                .and_then(|m| m["content"].as_str().map(|s| s.to_string()));
            let mut lines: Vec<String> = Vec::new();
            if ship > 0 {
                lines.push(format!("待发货订单 {ship} 单"));
            }
            if due_cents > 0 {
                lines.push(format!("待收款 {}", Money(due_cents).dollars()));
            }
            if low > 0 {
                lines.push(format!("库存偏低或断货 {low} 种"));
            }
            if pending > 0 {
                lines.push(format!("待您确认的 AI 建议 {pending} 条"));
            }
            let greeting = if lines.is_empty() {
                "您好。今日暂无待发货、待收款及库存预警事项。".to_string()
            } else {
                format!("您好。今日待办：{}。", lines.join("；"))
            };
            Ok(
                json!({"greeting": greeting, "ship": ship, "dueCents": due_cents,
                "lowStock": low, "pendingProposals": pending,
                "memoryCount": memories.len(), "lastContext": context,
                "memories": memories}),
            )
        })
    }
    pub fn audit_log(&self, auth: &Auth, limit: i64) -> R<Vec<Value>> {
        self.store.read(|db| self.audit_log_inner(db, auth, limit))
    }
    fn audit_log_inner(&self, db: &Connection, auth: &Auth, limit: i64) -> R<Vec<Value>> {
        self.all(db, "SELECT * FROM audit_log WHERE tenant_id=? ORDER BY created_at DESC, rowid DESC LIMIT ?",
            &[&auth.tenant_id, &limit])
    }
    pub fn export_all(&self, auth: &Auth) -> R<Value> {
        self.store.read(|db| self.export_all_inner(db, auth))
    }
    fn export_all_inner(&self, db: &Connection, auth: &Auth) -> R<Value> {
        let dump = |table: &str| {
            self.all(
                db,
                &format!("SELECT * FROM {table} WHERE tenant_id=?"),
                &[&auth.tenant_id],
            )
        };
        Ok(json!({
            "exportedAt": now(),
            "tenant": self.one(db, "SELECT * FROM tenants WHERE id=?", &[&auth.tenant_id])?,
            "users": self.all(db, "SELECT id,name,email,role,created_at FROM users WHERE tenant_id=?", &[&auth.tenant_id])?,
            "partners": dump("partners")?, "products": dump("products")?, "skus": dump("skus")?,
            "warehouses": dump("warehouses")?, "locations": dump("locations")?,
            "priceLists": dump("price_lists")?, "priceItems": dump("price_items")?,
            "orders": dump("orders")?, "orderLines": dump("order_lines")?,
            "movements": dump("movements")?, "proposals": dump("proposals")?,
            "payments": dump("payments")?, "auditLog": dump("audit_log")?, "unitConversions": dump("unit_conversions")?,
            "boms": dump("boms")?, "bomLines": dump("bom_lines")?, "skuCosts": dump("sku_costs")?,
            "workOrders": dump("work_orders")?, "workOrderIssues": dump("work_order_issues")?,
            "scrapRecords": dump("scrap_records")?,
            "aiMemories": dump("ai_memories")?,
            "configProfile": self.setting_inner(db, auth, "config_profile")?
                .and_then(|r| serde_json::from_str::<Value>(&r).ok()).unwrap_or_else(|| json!({})),
            "rulePack": self.active_rule_pack_inner(db, auth)?,
            "rulePackHistory": self.get_setting_json(db, auth, "rule_pack_history")?,
            "rulePackProposal": self.get_setting_json(db, auth, "rule_pack_proposal")?,
        }))
    }
}

// ================= production module v1 =================
// Contract: docs/production-v1-contract.md. Same kernel, no fork: the
// tenant's config_profile.business_type decides whether any of this
// exists. Distribution tenants never reach these functions — production
// proposals are refused at creation with an explicit message, and the
// daily close payload stays byte-for-byte the pre-production shape.
// All production actions run through the proposal -> confirm mechanism;
// nothing here moves stock before a human confirms.
impl<S: Store> Core<S> {
    fn business_type_inner(&self, db: &Connection, auth: &Auth) -> R<String> {
        let profile: Value = self
            .setting_inner(db, auth, "config_profile")?
            .and_then(|r| serde_json::from_str(&r).ok())
            .unwrap_or(json!({}));
        Ok(match profile["business_type"].as_str() {
            Some("production") => "production".to_string(),
            Some("mixed") => "mixed".to_string(),
            _ => "distribution".to_string(),
        })
    }
    pub fn business_type(&self, auth: &Auth) -> R<String> {
        self.store.read(|db| self.business_type_inner(db, auth))
    }
    fn require_production(&self, db: &Connection, auth: &Auth) -> R<()> {
        if self.business_type_inner(db, auth)?.as_str() == "distribution" {
            return err(403, "本店是经销型，未开通生产");
        }
        Ok(())
    }

    // ---------- unit-cost basis ----------
    fn set_sku_cost_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        sku_id: &str,
        unit_cost_cents: i64,
        basis: &str,
    ) -> R<()> {
        db.execute(
            "INSERT INTO sku_costs VALUES (?,?,?,?,?) \
             ON CONFLICT(tenant_id, sku_id) DO UPDATE SET \
             unit_cost_cents=excluded.unit_cost_cents, basis=excluded.basis, \
             updated_at=excluded.updated_at",
            params![auth.tenant_id, sku_id, unit_cost_cents, basis, now()],
        )?;
        Ok(())
    }
    /// Cost basis resolution (contract §2): the latest real purchase
    /// order line price wins; otherwise the stored sku_costs basis
    /// (manual fallback or a finished-goods completion write-back).
    fn sku_cost_inner(&self, db: &Connection, auth: &Auth, sku_id: &str) -> R<Value> {
        let sku = self.get_sku_inner(db, auth, sku_id)?;
        let code = sku["code"].as_str().unwrap_or_default().to_string();
        if let Some(r) = self.one(
            db,
            "SELECT ol.unit_price_cents FROM order_lines ol \
             JOIN orders o ON o.id=ol.order_id \
             WHERE ol.tenant_id=? AND ol.sku_id=? AND o.type='purchase' \
             AND o.status NOT IN ('draft','cancelled') \
             AND ol.unit_price_cents IS NOT NULL \
             ORDER BY o.created_at DESC, ol.rowid DESC LIMIT 1",
            &[&auth.tenant_id, &sku_id],
        )? {
            if let Some(c) = r["unit_price_cents"].as_i64() {
                return Ok(json!({"skuId": sku_id, "skuCode": code,
                    "unitCostCents": c, "source": "purchase"}));
            }
        }
        if let Some(r) = self.one(
            db,
            "SELECT unit_cost_cents, basis FROM sku_costs WHERE tenant_id=? AND sku_id=?",
            &[&auth.tenant_id, &sku_id],
        )? {
            return Ok(json!({"skuId": sku_id, "skuCode": code,
                "unitCostCents": r["unit_cost_cents"], "source": r["basis"]}));
        }
        Ok(json!({"skuId": sku_id, "skuCode": code,
            "unitCostCents": Value::Null, "source": Value::Null}))
    }
    fn unit_cost_cents_inner(&self, db: &Connection, auth: &Auth, sku_id: &str) -> R<Option<i64>> {
        Ok(self.sku_cost_inner(db, auth, sku_id)?["unitCostCents"].as_i64())
    }
    pub fn sku_cost(&self, auth: &Auth, sku_id: &str) -> R<Value> {
        self.store.read(|db| self.sku_cost_inner(db, auth, sku_id))
    }

    // ---------- shared production helpers ----------
    fn resolve_sku_ref_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        id_v: &Value,
        code_v: &Value,
    ) -> R<Value> {
        if let Some(sid) = id_v.as_str().filter(|s| !s.is_empty()) {
            return self.get_sku_inner(db, auth, sid);
        }
        if let Some(code) = code_v.as_str().filter(|s| !s.is_empty()) {
            return self.sku_by_code_inner(db, auth, code);
        }
        err(400, "skuId or skuCode is required")
    }
    /// Warehouse a SKU lives in by current stock (largest on-hand), else
    /// the tenant's first warehouse — the existing placement convention.
    fn default_warehouse_for_sku_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        sku_id: &str,
    ) -> R<Option<String>> {
        let rows = self.stock_inner(db, auth, Some(sku_id), None)?;
        let mut best: Option<(i64, String)> = None;
        for r in &rows {
            let on = r["on_hand_milli"].as_i64().unwrap_or(0);
            let wid = r["warehouse_id"].as_str().unwrap_or_default().to_string();
            if best.as_ref().map(|(b, _)| on > *b).unwrap_or(true) {
                best = Some((on, wid));
            }
        }
        let whs = self.list_warehouses_inner(db, auth)?;
        if let Some((on, wid)) = &best {
            if *on > 0 {
                return Ok(Some(wid.clone()));
            }
        }
        // No stock placement yet (e.g. a brand-new finished SKU that has
        // never been stocked): the all-zero tie used to fall through to
        // the first warehouse, so finished goods landed in the raw
        // warehouse while the chat card said 「入成品仓」. Mirror the
        // admin console's category -> warehouse-class placement instead:
        // finished categories prefer a 成品/finished-named warehouse,
        // any other categorised SKU prefers a 原料/raw-named one.
        let cat = self
            .one(
                db,
                "SELECT p.category category FROM skus s \
                 JOIN products p ON p.id=s.product_id \
                 WHERE s.id=? AND s.tenant_id=?",
                &[&sku_id, &auth.tenant_id],
            )?
            .and_then(|r| {
                r["category"]
                    .as_str()
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty())
            });
        if let Some(cat) = cat {
            let finished = ["成品", "门板", "见光板", "台面", "线条", "柜体", "家具"]
                .iter()
                .any(|k| cat.contains(k));
            let named = |w: &Value| -> bool {
                let n = w["name"].as_str().unwrap_or_default();
                if finished {
                    n.contains("成品") || n.to_lowercase().contains("finished")
                } else {
                    n.contains("原料") || n.contains("材料") || n.to_lowercase().contains("raw")
                }
            };
            if let Some(w) = whs.iter().find(|w| named(w)) {
                return Ok(w["id"].as_str().map(|s| s.to_string()));
            }
        }
        if let Some((_, wid)) = best {
            return Ok(Some(wid));
        }
        Ok(whs
            .first()
            .and_then(|w| w["id"].as_str().map(|s| s.to_string())))
    }
    fn payload_qty_milli(v: &Value, milli_key: &str, units_key: &str) -> Option<i64> {
        v[milli_key]
            .as_i64()
            .or_else(|| v[units_key].as_f64().map(|u| Qty::from_units(u).0))
    }

    // ---------- BOM ----------
    fn get_bom_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        finished_sku_id: &str,
    ) -> R<Option<Value>> {
        let sku = self.get_sku_inner(db, auth, finished_sku_id)?;
        let bom = self.one(
            db,
            "SELECT * FROM boms WHERE tenant_id=? AND finished_sku_id=?",
            &[&auth.tenant_id, &finished_sku_id],
        )?;
        let Some(bom) = bom else { return Ok(None) };
        let bom_id = bom["id"].as_str().unwrap_or_default().to_string();
        let lines = self.all(
            db,
            "SELECT bl.material_sku_id, bl.qty_per_unit_milli, s.code material_code, s.unit \
             FROM bom_lines bl JOIN skus s ON s.id=bl.material_sku_id \
             WHERE bl.bom_id=? AND bl.tenant_id=? ORDER BY s.code",
            &[&bom_id, &auth.tenant_id],
        )?;
        let lines: Vec<Value> = lines
            .into_iter()
            .map(|l| {
                json!({"materialSkuId": l["material_sku_id"],
                    "materialSkuCode": l["material_code"], "unit": l["unit"],
                    "qtyPerUnitMilli": l["qty_per_unit_milli"],
                    "qtyPerUnit": Qty(l["qty_per_unit_milli"].as_i64().unwrap_or(0)).units()})
            })
            .collect();
        Ok(Some(
            json!({"id": bom["id"], "finishedSkuId": finished_sku_id,
            "finishedSkuCode": sku["code"], "lines": lines,
            "createdAt": bom["created_at"], "updatedAt": bom["updated_at"]}),
        ))
    }
    pub fn get_bom(&self, auth: &Auth, finished_sku_id: &str) -> R<Value> {
        self.store.read(|db| {
            self.require_production(db, auth)?;
            self.get_bom_inner(db, auth, finished_sku_id)?
                .ok_or_else(|| CoreError(404, "bom not found".into()))
        })
    }
    pub fn list_boms(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| {
            self.require_production(db, auth)?;
            let rows = self.all(
                db,
                "SELECT finished_sku_id FROM boms WHERE tenant_id=?",
                &[&auth.tenant_id],
            )?;
            let mut out = Vec::new();
            for r in rows {
                if let Some(b) =
                    self.get_bom_inner(db, auth, r["finished_sku_id"].as_str().unwrap_or(""))?
                {
                    out.push(b);
                }
            }
            Ok(out)
        })
    }
    fn set_bom_inner(&self, db: &Connection, auth: &Auth, payload: &Value) -> R<Value> {
        self.require_production(db, auth)?;
        let finished_id = payload["finishedSkuId"].as_str().unwrap_or_default();
        self.get_sku_inner(db, auth, finished_id)?;
        let lines = payload["lines"].as_array().cloned().unwrap_or_default();
        if lines.is_empty() {
            return err(400, "bom needs at least one material line");
        }
        let bom_id = match self.one(
            db,
            "SELECT id FROM boms WHERE tenant_id=? AND finished_sku_id=?",
            &[&auth.tenant_id, &finished_id],
        )? {
            Some(b) => {
                let bid = b["id"].as_str().unwrap_or_default().to_string();
                db.execute(
                    "DELETE FROM bom_lines WHERE bom_id=? AND tenant_id=?",
                    params![bid, auth.tenant_id],
                )?;
                db.execute(
                    "UPDATE boms SET updated_at=? WHERE id=? AND tenant_id=?",
                    params![now(), bid, auth.tenant_id],
                )?;
                bid
            }
            None => {
                let bid = id();
                db.execute(
                    "INSERT INTO boms VALUES (?,?,?,?,?)",
                    params![bid, auth.tenant_id, finished_id, now(), now()],
                )?;
                bid
            }
        };
        for l in &lines {
            let mid = l["materialSkuId"].as_str().unwrap_or_default();
            self.get_sku_inner(db, auth, mid)?;
            let per = l["qtyPerUnitMilli"].as_i64().unwrap_or(0);
            if per <= 0 {
                return err(400, "bom line qty per unit must be positive");
            }
            db.execute(
                "INSERT INTO bom_lines VALUES (?,?,?,?,?)",
                params![id(), auth.tenant_id, bom_id, mid, per],
            )?;
        }
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "bom.set",
            "sku",
            finished_id,
            Some(payload),
        );
        self.get_bom_inner(db, auth, finished_id)?
            .ok_or_else(|| CoreError(500, "bom vanished after write".into()))
    }

    // ---------- work orders ----------
    fn work_order_row_inner(&self, db: &Connection, auth: &Auth, id_or_no: &str) -> R<Value> {
        let row = self.one(
            db,
            "SELECT * FROM work_orders WHERE tenant_id=? AND (id=? OR work_order_no=?)",
            &[&auth.tenant_id, &id_or_no, &id_or_no],
        )?;
        self.must(row, "work order")
    }
    fn issued_totals_inner(&self, db: &Connection, auth: &Auth, wo_id: &str) -> R<Vec<Value>> {
        // Per-material issued totals with costed value at issue-time prices.
        let rows = self.all(
            db,
            "SELECT i.material_sku_id, s.code material_code, s.unit, \
             SUM(i.issued_milli) issued_milli, \
             SUM(i.issued_milli * i.unit_cost_cents / 1000) cost_cents \
             FROM work_order_issues i JOIN skus s ON s.id=i.material_sku_id \
             WHERE i.tenant_id=? AND i.work_order_id=? \
             GROUP BY i.material_sku_id ORDER BY s.code",
            &[&auth.tenant_id, &wo_id],
        )?;
        Ok(rows
            .into_iter()
            .map(|r| {
                json!({"materialSkuId": r["material_sku_id"],
                    "materialSkuCode": r["material_code"], "unit": r["unit"],
                    "issuedMilli": r["issued_milli"],
                    "issuedQty": Qty(r["issued_milli"].as_i64().unwrap_or(0)).units(),
                    "costCents": r["cost_cents"]})
            })
            .collect())
    }
    fn work_order_view_inner(&self, db: &Connection, auth: &Auth, row: &Value) -> R<Value> {
        let wo_id = row["id"].as_str().unwrap_or_default().to_string();
        let sku = self.get_sku_inner(db, auth, row["finished_sku_id"].as_str().unwrap_or(""))?;
        let required: Vec<Value> =
            serde_json::from_str(row["required_lines"].as_str().unwrap_or("[]"))
                .unwrap_or_default();
        let issued = self.issued_totals_inner(db, auth, &wo_id)?;
        let issued_cost: i64 = issued
            .iter()
            .map(|i| i["costCents"].as_i64().unwrap_or(0))
            .sum();
        Ok(json!({
            "id": wo_id, "workOrderNo": row["work_order_no"],
            "finishedSkuId": row["finished_sku_id"], "finishedSkuCode": sku["code"],
            "plannedMilli": row["planned_milli"],
            "plannedQty": Qty(row["planned_milli"].as_i64().unwrap_or(0)).units(),
            "completedMilli": row["completed_milli"],
            "completedQty": Qty(row["completed_milli"].as_i64().unwrap_or(0)).units(),
            "status": row["status"],
            "materialWarehouseId": row["material_warehouse_id"],
            "finishedWarehouseId": row["finished_warehouse_id"],
            "laborCents": row["labor_cents"], "overheadCents": row["overhead_cents"],
            "materialsCostCents": row["materials_cost_cents"],
            "totalCostCents": row["total_cost_cents"],
            "unitCostCents": row["unit_cost_cents"],
            "issuedMaterialsCostCents": issued_cost,
            "requiredLines": required, "issuedLines": issued,
            "createdAt": row["created_at"], "updatedAt": row["updated_at"],
            "completedAt": row["completed_at"],
        }))
    }
    pub fn list_work_orders(&self, auth: &Auth, status: Option<&str>) -> R<Vec<Value>> {
        self.store.read(|db| {
            self.require_production(db, auth)?;
            let rows = self.all(
                db,
                "SELECT * FROM work_orders WHERE tenant_id=? AND (? IS NULL OR status=?) \
                 ORDER BY created_at DESC, rowid DESC",
                &[&auth.tenant_id, &status, &status],
            )?;
            rows.iter()
                .map(|r| self.work_order_view_inner(db, auth, r))
                .collect()
        })
    }
    pub fn get_work_order(&self, auth: &Auth, id_or_no: &str) -> R<Value> {
        self.store.read(|db| {
            self.require_production(db, auth)?;
            let row = self.work_order_row_inner(db, auth, id_or_no)?;
            self.work_order_view_inner(db, auth, &row)
        })
    }
    fn create_work_order_inner(&self, db: &Connection, auth: &Auth, payload: &Value) -> R<Value> {
        self.require_production(db, auth)?;
        let finished_id = payload["finishedSkuId"].as_str().unwrap_or_default();
        self.get_sku_inner(db, auth, finished_id)?;
        let planned = payload["plannedMilli"].as_i64().unwrap_or(0);
        if planned <= 0 {
            return err(400, "work order planned qty must be positive");
        }
        let ymd = now()[..10].replace('-', "");
        let prefix = format!("WO-{ymd}-");
        let count: i64 = db.query_row(
            "SELECT COUNT(*) FROM work_orders WHERE tenant_id=? AND work_order_no LIKE ?",
            params![auth.tenant_id, format!("{prefix}%")],
            |r| r.get(0),
        )?;
        let wo_no = format!("{prefix}{}", count + 1);
        let wo_id = id();
        let required = payload["requiredLines"].clone();
        db.execute(
            "INSERT INTO work_orders (id, tenant_id, work_order_no, finished_sku_id, \
             planned_milli, completed_milli, status, material_warehouse_id, \
             finished_warehouse_id, labor_cents, overhead_cents, required_lines, \
             created_at, updated_at) VALUES (?,?,?,?,?,0,'draft',?,?,0,0,?,?,?)",
            params![
                wo_id,
                auth.tenant_id,
                wo_no,
                finished_id,
                planned,
                payload["materialWarehouseId"].as_str(),
                payload["finishedWarehouseId"].as_str(),
                required.to_string(),
                now(),
                now()
            ],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "work_order.create",
            "work_order",
            &wo_id,
            Some(&json!({"workOrderNo": wo_no, "plannedMilli": planned})),
        );
        let row = self.work_order_row_inner(db, auth, &wo_id)?;
        self.work_order_view_inner(db, auth, &row)
    }
    fn issue_work_order_inner(&self, db: &Connection, auth: &Auth, payload: &Value) -> R<Value> {
        self.require_production(db, auth)?;
        let row = self.work_order_row_inner(
            db,
            auth,
            payload["workOrderId"].as_str().unwrap_or_default(),
        )?;
        let status = row["status"].as_str().unwrap_or_default().to_string();
        if !matches!(status.as_str(), "draft" | "open" | "issued") {
            return err(
                409,
                format!(
                    "work order {} cannot issue materials from status {status}",
                    row["work_order_no"].as_str().unwrap_or_default()
                ),
            );
        }
        let wo_id = row["id"].as_str().unwrap_or_default().to_string();
        let wo_no = row["work_order_no"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let lines = payload["lines"].as_array().cloned().unwrap_or_default();
        let mut out_lines: Vec<Value> = Vec::new();
        let mut differences: Vec<Value> = Vec::new();
        for l in &lines {
            let mid = l["materialSkuId"].as_str().unwrap_or_default();
            let sku = self.get_sku_inner(db, auth, mid)?;
            let planned = l["plannedMilli"].as_i64().unwrap_or(0);
            let issued = l["issuedMilli"].as_i64().unwrap_or(0);
            let wid = l["warehouseId"]
                .as_str()
                .map(|s| s.to_string())
                .or_else(|| row["material_warehouse_id"].as_str().map(|s| s.to_string()))
                .ok_or_else(|| CoreError(400, "no warehouse for material issue".into()))?;
            let unit_cost = self.unit_cost_cents_inner(db, auth, mid)?.unwrap_or(0);
            if issued != 0 {
                self.move_stock(
                    db,
                    auth,
                    mid,
                    &wid,
                    Bucket::OnHand,
                    Qty(-issued),
                    "production_issue",
                    Some(&wo_id),
                    Some(&format!("工单 {wo_no} 领料")),
                    None,
                )?;
                db.execute(
                    "INSERT INTO work_order_issues VALUES (?,?,?,?,?,?,?,?,?)",
                    params![
                        id(),
                        auth.tenant_id,
                        wo_id,
                        mid,
                        wid,
                        planned,
                        issued,
                        unit_cost,
                        now()
                    ],
                )?;
            }
            let diff = issued - planned;
            if diff != 0 {
                differences.push(json!({"materialSkuCode": sku["code"],
                    "plannedQty": Qty(planned).units(), "issuedQty": Qty(issued).units(),
                    "diffQty": Qty(diff).units(),
                    "note": if diff > 0 { "实领多于应领" } else { "实领少于应领" }}));
            }
            out_lines.push(json!({"materialSkuId": mid, "materialSkuCode": sku["code"],
                "plannedMilli": planned, "issuedMilli": issued,
                "plannedQty": Qty(planned).units(), "issuedQty": Qty(issued).units(),
                "diffQty": Qty(diff).units(), "unitCostCents": unit_cost,
                "costCents": issued * unit_cost / 1000, "warehouseId": wid}));
        }
        db.execute(
            "UPDATE work_orders SET status='issued', updated_at=? WHERE id=? AND tenant_id=?",
            params![now(), wo_id, auth.tenant_id],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "work_order.issue",
            "work_order",
            &wo_id,
            Some(&json!({"workOrderNo": wo_no, "lines": out_lines})),
        );
        Ok(
            json!({"workOrderId": wo_id, "workOrderNo": wo_no, "status": "issued",
            "lines": out_lines, "differences": differences,
            "hasDifferences": !differences.is_empty()}),
        )
    }
    fn set_work_order_costs_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        payload: &Value,
    ) -> R<Value> {
        self.require_production(db, auth)?;
        let row = self.work_order_row_inner(
            db,
            auth,
            payload["workOrderId"].as_str().unwrap_or_default(),
        )?;
        let status = row["status"].as_str().unwrap_or_default();
        if matches!(status, "completed" | "cancelled") {
            return err(409, format!("work order is {status}; costs are closed"));
        }
        let labor = payload["laborCents"]
            .as_i64()
            .unwrap_or_else(|| row["labor_cents"].as_i64().unwrap_or(0));
        let overhead = payload["overheadCents"]
            .as_i64()
            .unwrap_or_else(|| row["overhead_cents"].as_i64().unwrap_or(0));
        if labor < 0 || overhead < 0 {
            return err(400, "work order costs must not be negative");
        }
        // Recording costs on a draft means work has started: draft -> open.
        let new_status = if status == "draft" { "open" } else { status };
        db.execute(
            "UPDATE work_orders SET labor_cents=?, overhead_cents=?, status=?, updated_at=? \
             WHERE id=? AND tenant_id=?",
            params![
                labor,
                overhead,
                new_status,
                now(),
                row["id"].as_str().unwrap_or_default(),
                auth.tenant_id
            ],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "work_order.costs",
            "work_order",
            row["id"].as_str().unwrap_or_default(),
            Some(&json!({"laborCents": labor, "overheadCents": overhead})),
        );
        let row = self.work_order_row_inner(db, auth, row["id"].as_str().unwrap_or_default())?;
        self.work_order_view_inner(db, auth, &row)
    }
    fn complete_work_order_inner(&self, db: &Connection, auth: &Auth, payload: &Value) -> R<Value> {
        self.require_production(db, auth)?;
        let row = self.work_order_row_inner(
            db,
            auth,
            payload["workOrderId"].as_str().unwrap_or_default(),
        )?;
        if row["status"].as_str() != Some("issued") {
            return err(409, "工单还没有领料，先领料再完工（状态须为 issued）");
        }
        let wo_id = row["id"].as_str().unwrap_or_default().to_string();
        let wo_no = row["work_order_no"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let completed = payload["completedMilli"].as_i64().unwrap_or(0);
        if completed <= 0 {
            return err(400, "completed qty must be positive");
        }
        // Material cost is what was ACTUALLY issued (not the BOM plan),
        // priced at the issue-time unit-cost snapshots.
        let issued = self.issued_totals_inner(db, auth, &wo_id)?;
        let materials: i64 = issued
            .iter()
            .map(|i| i["costCents"].as_i64().unwrap_or(0))
            .sum();
        let labor = row["labor_cents"].as_i64().unwrap_or(0);
        let overhead = row["overhead_cents"].as_i64().unwrap_or(0);
        let total = materials + labor + overhead;
        let unit_cost = (total * 1000 + completed / 2) / completed;
        let finished_id = row["finished_sku_id"].as_str().unwrap_or_default();
        let wid = row["finished_warehouse_id"]
            .as_str()
            .map(|s| s.to_string())
            .or_else(|| {
                self.default_warehouse_for_sku_inner(db, auth, finished_id)
                    .ok()
                    .flatten()
            })
            .ok_or_else(|| CoreError(400, "no finished-goods warehouse".into()))?;
        self.move_stock(
            db,
            auth,
            finished_id,
            &wid,
            Bucket::OnHand,
            Qty(completed),
            "production_in",
            Some(&wo_id),
            Some(&format!("工单 {wo_no} 完工入库")),
            None,
        )?;
        // Completion writes the finished SKU's cost basis (contract §2).
        self.set_sku_cost_inner(
            db,
            auth,
            finished_id,
            unit_cost,
            &format!("work_order:{wo_no}"),
        )?;
        db.execute(
            "UPDATE work_orders SET status='completed', completed_milli=?, \
             materials_cost_cents=?, total_cost_cents=?, unit_cost_cents=?, \
             completed_at=?, updated_at=? WHERE id=? AND tenant_id=?",
            params![
                completed,
                materials,
                total,
                unit_cost,
                now(),
                now(),
                wo_id,
                auth.tenant_id
            ],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "work_order.complete",
            "work_order",
            &wo_id,
            Some(
                &json!({"workOrderNo": wo_no, "materialsCostCents": materials,
                "laborCents": labor, "overheadCents": overhead,
                "totalCostCents": total, "unitCostCents": unit_cost}),
            ),
        );
        let row = self.work_order_row_inner(db, auth, &wo_id)?;
        self.work_order_view_inner(db, auth, &row)
    }
    fn cancel_work_order_inner(&self, db: &Connection, auth: &Auth, payload: &Value) -> R<Value> {
        self.require_production(db, auth)?;
        let row = self.work_order_row_inner(
            db,
            auth,
            payload["workOrderId"].as_str().unwrap_or_default(),
        )?;
        let status = row["status"].as_str().unwrap_or_default();
        match status {
            "draft" | "open" => {}
            "issued" => return err(409, "工单已领料，不能直接取消；已领物料请按损耗或调账处理"),
            other => return err(409, format!("work order is {other}; cannot cancel")),
        }
        db.execute(
            "UPDATE work_orders SET status='cancelled', updated_at=? WHERE id=? AND tenant_id=?",
            params![
                now(),
                row["id"].as_str().unwrap_or_default(),
                auth.tenant_id
            ],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "work_order.cancel",
            "work_order",
            row["id"].as_str().unwrap_or_default(),
            Some(&json!({"workOrderNo": row["work_order_no"]})),
        );
        let row = self.work_order_row_inner(db, auth, row["id"].as_str().unwrap_or_default())?;
        self.work_order_view_inner(db, auth, &row)
    }

    // ---------- scrap ----------
    fn record_scrap_inner(&self, db: &Connection, auth: &Auth, payload: &Value) -> R<Value> {
        self.require_production(db, auth)?;
        let sku_id = payload["skuId"].as_str().unwrap_or_default();
        let sku = self.get_sku_inner(db, auth, sku_id)?;
        let qty = payload["qtyMilli"].as_i64().unwrap_or(0);
        if qty <= 0 {
            return err(400, "scrap qty must be positive");
        }
        let wid = payload["warehouseId"]
            .as_str()
            .map(|s| s.to_string())
            .or_else(|| {
                self.default_warehouse_for_sku_inner(db, auth, sku_id)
                    .ok()
                    .flatten()
            })
            .ok_or_else(|| CoreError(400, "no warehouse for scrap".into()))?;
        let unit_cost = self.unit_cost_cents_inner(db, auth, sku_id)?.unwrap_or(0);
        let cost = qty * unit_cost / 1000;
        let reason = payload["reason"].as_str().unwrap_or("生产损耗");
        let wo_ref = payload["workOrderId"].as_str().map(|s| s.to_string());
        if let Some(w) = &wo_ref {
            self.work_order_row_inner(db, auth, w)?;
        }
        self.move_stock(
            db,
            auth,
            sku_id,
            &wid,
            Bucket::OnHand,
            Qty(-qty),
            "production_scrap",
            wo_ref.as_deref(),
            Some(reason),
            None,
        )?;
        let sid = id();
        db.execute(
            "INSERT INTO scrap_records VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                sid,
                auth.tenant_id,
                sku_id,
                wid,
                wo_ref,
                qty,
                cost,
                reason,
                now()
            ],
        )?;
        self.audit(
            db,
            &auth.tenant_id,
            &auth.actor,
            "production.scrap",
            "sku",
            sku_id,
            Some(&json!({"qtyMilli": qty, "costCents": cost, "reason": reason})),
        );
        Ok(json!({"id": sid, "skuId": sku_id, "skuCode": sku["code"],
            "qtyMilli": qty, "qty": Qty(qty).units(), "costCents": cost,
            "unitCostCents": unit_cost, "reason": reason, "warehouseId": wid,
            "workOrderId": wo_ref}))
    }
    pub fn list_scrap_records(&self, auth: &Auth) -> R<Vec<Value>> {
        self.store.read(|db| {
            self.require_production(db, auth)?;
            let rows = self.all(
                db,
                "SELECT sr.*, s.code sku_code FROM scrap_records sr \
                 JOIN skus s ON s.id=sr.sku_id WHERE sr.tenant_id=? \
                 ORDER BY sr.created_at DESC, sr.rowid DESC",
                &[&auth.tenant_id],
            )?;
            Ok(rows
                .into_iter()
                .map(|mut r| {
                    r["qty"] = json!(Qty(r["qty_milli"].as_i64().unwrap_or(0)).units());
                    r
                })
                .collect())
        })
    }

    // ---------- work in progress ----------
    fn wip_inner(&self, db: &Connection, auth: &Auth) -> R<Value> {
        let rows = self.all(
            db,
            "SELECT * FROM work_orders WHERE tenant_id=? AND status IN ('draft','open','issued') \
             ORDER BY created_at ASC, rowid ASC",
            &[&auth.tenant_id],
        )?;
        let mut total: i64 = 0;
        let mut out: Vec<Value> = Vec::new();
        for r in &rows {
            let v = self.work_order_view_inner(db, auth, r)?;
            let wip = v["issuedMaterialsCostCents"].as_i64().unwrap_or(0)
                + v["laborCents"].as_i64().unwrap_or(0)
                + v["overheadCents"].as_i64().unwrap_or(0);
            total += wip;
            out.push(
                json!({"workOrderNo": v["workOrderNo"], "status": v["status"],
                "finishedSkuCode": v["finishedSkuCode"], "plannedQty": v["plannedQty"],
                "issuedMaterialsCostCents": v["issuedMaterialsCostCents"],
                "laborCents": v["laborCents"], "overheadCents": v["overheadCents"],
                "wipCents": wip}),
            );
        }
        Ok(json!({"totalWipCents": total, "workOrders": out}))
    }
    pub fn work_in_progress(&self, auth: &Auth) -> R<Value> {
        self.store.read(|db| {
            self.require_production(db, auth)?;
            self.wip_inner(db, auth)
        })
    }

    // ---------- proposal preparation: gate + validate + enrich ----------
    // Runs inside create_proposal_inner for every production type, so the
    // stored payload is normalized (ids resolved, quantities in milli,
    // BOM required lines snapshotted) no matter which surface proposed it.
    fn prepare_production_proposal(
        &self,
        db: &Connection,
        auth: &Auth,
        ptype: &str,
        payload: &Value,
    ) -> R<Value> {
        const PRODUCTION: [&str; 7] = [
            "set_bom",
            "create_work_order",
            "issue_work_order",
            "set_work_order_costs",
            "complete_work_order",
            "cancel_work_order",
            "record_scrap",
        ];
        if !PRODUCTION.contains(&ptype) {
            return Ok(payload.clone());
        }
        self.require_production(db, auth)?;
        match ptype {
            "set_bom" => {
                let finished = self.resolve_sku_ref_inner(
                    db,
                    auth,
                    &payload["finishedSkuId"],
                    &payload["finishedSkuCode"],
                )?;
                let fid = finished["id"].as_str().unwrap_or_default().to_string();
                let mut lines: Vec<Value> = Vec::new();
                for l in payload["lines"].as_array().cloned().unwrap_or_default() {
                    let m = self.resolve_sku_ref_inner(
                        db,
                        auth,
                        &l["materialSkuId"],
                        &l["materialSkuCode"],
                    )?;
                    if m["id"].as_str() == Some(fid.as_str()) {
                        return err(400, "a finished sku cannot be its own material");
                    }
                    let per =
                        Self::payload_qty_milli(&l, "qtyPerUnitMilli", "qtyPerUnit").unwrap_or(0);
                    if per <= 0 {
                        return err(400, "bom line qty per unit must be positive");
                    }
                    lines.push(json!({"materialSkuId": m["id"],
                        "materialSkuCode": m["code"], "qtyPerUnitMilli": per,
                        "qtyPerUnit": Qty(per).units()}));
                }
                if lines.is_empty() {
                    return err(400, "bom needs at least one material line");
                }
                Ok(
                    json!({"finishedSkuId": fid, "finishedSkuCode": finished["code"],
                    "lines": lines}),
                )
            }
            "create_work_order" => {
                let finished = self.resolve_sku_ref_inner(
                    db,
                    auth,
                    &payload["finishedSkuId"],
                    &payload["finishedSkuCode"],
                )?;
                let fid = finished["id"].as_str().unwrap_or_default().to_string();
                let planned = Self::payload_qty_milli(payload, "plannedMilli", "qty").unwrap_or(0);
                if planned <= 0 {
                    return err(400, "work order planned qty must be positive");
                }
                let bom = self.get_bom_inner(db, auth, &fid)?.ok_or_else(|| {
                    CoreError(
                        400,
                        format!(
                            "成品「{}」还没有配方，请先建配方",
                            finished["code"].as_str().unwrap_or_default()
                        ),
                    )
                })?;
                if bom["lines"]
                    .as_array()
                    .map(|a| a.is_empty())
                    .unwrap_or(true)
                {
                    return err(400, "配方为空，请先建配方");
                }
                let mat_wh = payload["materialWarehouseId"]
                    .as_str()
                    .map(|s| s.to_string());
                let mut required: Vec<Value> = Vec::new();
                for l in bom["lines"].as_array().cloned().unwrap_or_default() {
                    let per = l["qtyPerUnitMilli"].as_i64().unwrap_or(0);
                    let mid = l["materialSkuId"].as_str().unwrap_or_default();
                    let wid = mat_wh
                        .clone()
                        .or_else(|| {
                            self.default_warehouse_for_sku_inner(db, auth, mid)
                                .ok()
                                .flatten()
                        })
                        .ok_or_else(|| CoreError(400, "no warehouse for materials".into()))?;
                    required.push(json!({"materialSkuId": mid,
                        "materialSkuCode": l["materialSkuCode"], "unit": l["unit"],
                        "qtyPerUnitMilli": per, "requiredMilli": per * planned / 1000,
                        "requiredQty": Qty(per * planned / 1000).units(),
                        "warehouseId": wid}));
                }
                let fin_wh = payload["finishedWarehouseId"]
                    .as_str()
                    .map(|s| s.to_string())
                    .or_else(|| {
                        self.default_warehouse_for_sku_inner(db, auth, &fid)
                            .ok()
                            .flatten()
                    })
                    .ok_or_else(|| CoreError(400, "no finished-goods warehouse".into()))?;
                Ok(
                    json!({"finishedSkuId": fid, "finishedSkuCode": finished["code"],
                    "qty": Qty(planned).units(), "plannedMilli": planned,
                    "requiredLines": required,
                    "materialWarehouseId": mat_wh, "finishedWarehouseId": fin_wh}),
                )
            }
            "issue_work_order" => {
                let row = self.work_order_row_inner(
                    db,
                    auth,
                    payload["workOrderId"]
                        .as_str()
                        .or_else(|| payload["workOrderNo"].as_str())
                        .unwrap_or_default(),
                )?;
                let status = row["status"].as_str().unwrap_or_default();
                if !matches!(status, "draft" | "open" | "issued") {
                    return err(
                        409,
                        format!("work order cannot issue materials from status {status}"),
                    );
                }
                // Actuals keyed by material; anything not mentioned is
                // issued at the BOM-planned quantity.
                let mut actuals: std::collections::HashMap<String, i64> =
                    std::collections::HashMap::new();
                for l in payload["lines"].as_array().cloned().unwrap_or_default() {
                    let m = self.resolve_sku_ref_inner(
                        db,
                        auth,
                        &l["materialSkuId"],
                        &l["materialSkuCode"],
                    )?;
                    let q = Self::payload_qty_milli(&l, "issuedMilli", "qty").unwrap_or(0);
                    if q < 0 {
                        return err(400, "issued qty must not be negative");
                    }
                    actuals.insert(m["id"].as_str().unwrap_or_default().to_string(), q);
                }
                let required: Vec<Value> =
                    serde_json::from_str(row["required_lines"].as_str().unwrap_or("[]"))
                        .unwrap_or_default();
                let mut lines: Vec<Value> = Vec::new();
                let mut seen: Vec<String> = Vec::new();
                for r in &required {
                    let mid = r["materialSkuId"].as_str().unwrap_or_default().to_string();
                    let planned_r = r["requiredMilli"].as_i64().unwrap_or(0);
                    let issued = actuals.get(&mid).copied().unwrap_or(planned_r);
                    seen.push(mid.clone());
                    lines.push(json!({"materialSkuId": mid,
                        "materialSkuCode": r["materialSkuCode"],
                        "plannedMilli": planned_r, "issuedMilli": issued,
                        "warehouseId": r["warehouseId"]}));
                }
                for (mid, q) in &actuals {
                    if !seen.contains(mid) {
                        let m = self.get_sku_inner(db, auth, mid)?;
                        let wid = self
                            .default_warehouse_for_sku_inner(db, auth, mid)?
                            .ok_or_else(|| CoreError(400, "no warehouse for materials".into()))?;
                        lines.push(json!({"materialSkuId": mid,
                            "materialSkuCode": m["code"], "plannedMilli": 0,
                            "issuedMilli": q, "warehouseId": wid}));
                    }
                }
                Ok(
                    json!({"workOrderId": row["id"], "workOrderNo": row["work_order_no"],
                    "lines": lines}),
                )
            }
            "set_work_order_costs" => {
                let row = self.work_order_row_inner(
                    db,
                    auth,
                    payload["workOrderId"]
                        .as_str()
                        .or_else(|| payload["workOrderNo"].as_str())
                        .unwrap_or_default(),
                )?;
                let labor = payload["laborCents"]
                    .as_i64()
                    .or_else(|| payload["labor"].as_f64().map(|d| Money::from_dollars(d).0));
                let overhead = payload["overheadCents"].as_i64().or_else(|| {
                    payload["overhead"]
                        .as_f64()
                        .map(|d| Money::from_dollars(d).0)
                });
                if labor.is_none() && overhead.is_none() {
                    return err(400, "give labor and/or overhead amounts");
                }
                if labor.unwrap_or(0) < 0 || overhead.unwrap_or(0) < 0 {
                    return err(400, "work order costs must not be negative");
                }
                let mut out = json!({"workOrderId": row["id"],
                    "workOrderNo": row["work_order_no"]});
                if let Some(v) = labor {
                    out["laborCents"] = json!(v);
                }
                if let Some(v) = overhead {
                    out["overheadCents"] = json!(v);
                }
                Ok(out)
            }
            "complete_work_order" => {
                let row = self.work_order_row_inner(
                    db,
                    auth,
                    payload["workOrderId"]
                        .as_str()
                        .or_else(|| payload["workOrderNo"].as_str())
                        .unwrap_or_default(),
                )?;
                if row["status"].as_str() != Some("issued") {
                    return err(409, "工单还没有领料，先领料再完工（状态须为 issued）");
                }
                let completed = Self::payload_qty_milli(payload, "completedMilli", "completedQty")
                    .unwrap_or_else(|| row["planned_milli"].as_i64().unwrap_or(0));
                if completed <= 0 {
                    return err(400, "completed qty must be positive");
                }
                Ok(
                    json!({"workOrderId": row["id"], "workOrderNo": row["work_order_no"],
                    "completedQty": Qty(completed).units(), "completedMilli": completed}),
                )
            }
            "cancel_work_order" => {
                let row = self.work_order_row_inner(
                    db,
                    auth,
                    payload["workOrderId"]
                        .as_str()
                        .or_else(|| payload["workOrderNo"].as_str())
                        .unwrap_or_default(),
                )?;
                Ok(json!({"workOrderId": row["id"], "workOrderNo": row["work_order_no"]}))
            }
            "record_scrap" => {
                let sku =
                    self.resolve_sku_ref_inner(db, auth, &payload["skuId"], &payload["skuCode"])?;
                let qty = Self::payload_qty_milli(payload, "qtyMilli", "qty").unwrap_or(0);
                if qty <= 0 {
                    return err(400, "scrap qty must be positive");
                }
                let mut wo_id: Option<String> = None;
                let mut wo_wh: Option<String> = None;
                if let Some(w) = payload["workOrderId"]
                    .as_str()
                    .or_else(|| payload["workOrderNo"].as_str())
                    .filter(|s| !s.is_empty())
                {
                    let row = self.work_order_row_inner(db, auth, w)?;
                    wo_id = row["id"].as_str().map(|s| s.to_string());
                    wo_wh = row["material_warehouse_id"].as_str().map(|s| s.to_string());
                }
                let wid = payload["warehouseId"]
                    .as_str()
                    .map(|s| s.to_string())
                    .or(wo_wh)
                    .or_else(|| {
                        self.default_warehouse_for_sku_inner(
                            db,
                            auth,
                            sku["id"].as_str().unwrap_or_default(),
                        )
                        .ok()
                        .flatten()
                    })
                    .ok_or_else(|| CoreError(400, "no warehouse for scrap".into()))?;
                Ok(json!({"skuId": sku["id"], "skuCode": sku["code"],
                    "qty": Qty(qty).units(), "qtyMilli": qty, "warehouseId": wid,
                    "reason": payload["reason"].as_str().unwrap_or("生产损耗"),
                    "workOrderId": wo_id}))
            }
            _ => Ok(payload.clone()),
        }
    }

    // ---------- daily close: production segment + line costs ----------
    fn close_order_lines_inner(&self, db: &Connection, auth: &Auth, oid: &str) -> R<Vec<Value>> {
        let rows = self.all(
            db,
            "SELECT ol.sku_id, ol.qty_milli, s.code sku_code FROM order_lines ol \
             JOIN skus s ON s.id=ol.sku_id WHERE ol.order_id=? AND ol.tenant_id=? \
             ORDER BY s.code",
            &[&oid, &auth.tenant_id],
        )?;
        let mut out: Vec<Value> = Vec::new();
        for r in rows {
            let qty = r["qty_milli"].as_i64().unwrap_or(0);
            // Finished-goods COGS for Books: qty x the SKU's cost basis.
            // SKUs without a cost basis keep line_cost_cents null (the
            // contract's "empty/default for non-production sources").
            let line_cost = match self.unit_cost_cents_inner(
                db,
                auth,
                r["sku_id"].as_str().unwrap_or_default(),
            )? {
                Some(c) => json!(qty * c / 1000),
                None => Value::Null,
            };
            out.push(json!({"sku_code": r["sku_code"], "qty": Qty(qty).units(),
                "line_cost_cents": line_cost}));
        }
        Ok(out)
    }
    fn daily_close_production_inner(
        &self,
        db: &Connection,
        auth: &Auth,
        date: &str,
        offset_min: i64,
    ) -> R<Value> {
        let wos = self.all(
            db,
            "SELECT * FROM work_orders WHERE tenant_id=? AND status='completed' \
             ORDER BY completed_at ASC, rowid ASC",
            &[&auth.tenant_id],
        )?;
        let mut completed: Vec<Value> = Vec::new();
        for w in &wos {
            if local_date(w["completed_at"].as_str().unwrap_or_default(), offset_min).as_deref()
                != Some(date)
            {
                continue;
            }
            let view = self.work_order_view_inner(db, auth, w)?;
            let (m, l, o, t) = (
                view["materialsCostCents"].as_i64().unwrap_or(0),
                view["laborCents"].as_i64().unwrap_or(0),
                view["overheadCents"].as_i64().unwrap_or(0),
                view["totalCostCents"].as_i64().unwrap_or(0),
            );
            // Same reconciliation style as the order segments above: a
            // work order whose cost parts do not add up fails the build.
            if m + l + o != t {
                return err(
                    422,
                    format!(
                        "work order {} costs do not add up: materials {m} + labor {l} + overhead {o} != total {t}",
                        view["workOrderNo"].as_str().unwrap_or_default()
                    ),
                );
            }
            completed.push(json!({"work_order_no": view["workOrderNo"],
                "finished_sku_code": view["finishedSkuCode"],
                "qty": view["completedQty"], "materials_cost_cents": m,
                "labor_cents": l, "overhead_cents": o, "total_cost_cents": t,
                "unit_cost_cents": view["unitCostCents"]}));
        }
        let scraps = self.all(
            db,
            "SELECT sr.*, s.code sku_code FROM scrap_records sr \
             JOIN skus s ON s.id=sr.sku_id WHERE sr.tenant_id=? \
             ORDER BY sr.created_at ASC, sr.rowid ASC",
            &[&auth.tenant_id],
        )?;
        let mut scrap: Vec<Value> = Vec::new();
        for s in &scraps {
            if local_date(s["created_at"].as_str().unwrap_or_default(), offset_min).as_deref()
                != Some(date)
            {
                continue;
            }
            scrap.push(json!({"sku_code": s["sku_code"],
                "qty": Qty(s["qty_milli"].as_i64().unwrap_or(0)).units(),
                "cost_cents": s["cost_cents"], "reason": s["reason"]}));
        }
        Ok(json!({"completed": completed, "scrap": scrap}))
    }
}
