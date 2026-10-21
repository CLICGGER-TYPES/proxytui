use anyhow::{Context, Result};
use pt_core::model::{Group, Node, NodeSource, Subscription};
use pt_core::settings::Settings;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;

pub struct Store {
    conn: Connection,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct MergeStats {
    pub added: usize,
    pub updated: usize,
    pub preserved: usize,
    pub removed: usize,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建数据目录失败: {}", parent.display()))?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS nodes (
                id TEXT PRIMARY KEY,
                sub_id TEXT,
                name TEXT NOT NULL,
                protocol TEXT NOT NULL,
                server TEXT NOT NULL,
                port INTEGER NOT NULL,
                data TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_nodes_sub ON nodes(sub_id);
            CREATE INDEX IF NOT EXISTS idx_nodes_name ON nodes(name);

            CREATE TABLE IF NOT EXISTS subscriptions (
                id TEXT PRIMARY KEY,
                data TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS groups (
                id TEXT PRIMARY KEY,
                data TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS traffic_stats (
                day TEXT NOT NULL,
                node_id TEXT NOT NULL,
                sub_id TEXT,
                up INTEGER NOT NULL DEFAULT 0,
                down INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(day, node_id)
            );

            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        )?;
        Ok(())
    }

    // ------------------------------------------------------------ nodes

    pub fn nodes(&self) -> Result<Vec<Node>> {
        let mut stmt = self
            .conn
            .prepare("SELECT data FROM nodes ORDER BY name COLLATE NOCASE")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            let text = row?;
            out.push(serde_json::from_str(&text)?);
        }
        Ok(out)
    }

    pub fn node(&self, id: Uuid) -> Result<Option<Node>> {
        let text: Option<String> = self
            .conn
            .query_row("SELECT data FROM nodes WHERE id = ?1", params![id.to_string()], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(match text {
            Some(t) => Some(serde_json::from_str(&t)?),
            None => None,
        })
    }

    pub fn upsert_node(&self, n: &Node) -> Result<()> {
        let data = serde_json::to_string(n)?;
        let sub_id = match &n.source {
            NodeSource::Subscription { sub_id, .. } => Some(sub_id.to_string()),
            NodeSource::Local => None,
        };
        self.conn.execute(
            r#"INSERT INTO nodes(id, sub_id, name, protocol, server, port, data, updated_at)
               VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
               ON CONFLICT(id) DO UPDATE SET
                 sub_id=excluded.sub_id, name=excluded.name, protocol=excluded.protocol,
                 server=excluded.server, port=excluded.port, data=excluded.data,
                 updated_at=excluded.updated_at"#,
            params![
                n.id.to_string(),
                sub_id,
                n.name,
                n.protocol.scheme(),
                n.server,
                n.port,
                data,
                now()
            ],
        )?;
        Ok(())
    }

    pub fn delete_node(&self, id: Uuid) -> Result<()> {
        self.conn
            .execute("DELETE FROM nodes WHERE id = ?1", params![id.to_string()])?;
        Ok(())
    }

    // ------------------------------------------------------ subscriptions

    pub fn subscriptions(&self) -> Result<Vec<Subscription>> {
        let mut stmt = self
            .conn
            .prepare("SELECT data FROM subscriptions ORDER BY updated_at DESC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out: Vec<Subscription> = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    pub fn upsert_subscription(&self, s: &Subscription) -> Result<()> {
        let data = serde_json::to_string(s)?;
        self.conn.execute(
            r#"INSERT INTO subscriptions(id, data, updated_at) VALUES(?1, ?2, ?3)
               ON CONFLICT(id) DO UPDATE SET data=excluded.data, updated_at=excluded.updated_at"#,
            params![s.id.to_string(), data, now()],
        )?;
        Ok(())
    }

    pub fn delete_subscription(&self, id: Uuid) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM nodes WHERE sub_id = ?1",
            params![id.to_string()],
        )?;
        tx.execute(
            "DELETE FROM subscriptions WHERE id = ?1",
            params![id.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 应用一次订阅更新。
    ///
    /// 保护策略：节点 `overrides` 非空（用户手动编辑过）时整体保留旧值，
    /// 订阅里消失的已编辑节点也不删除；其余节点按指纹匹配后覆盖。
    pub fn apply_subscription(
        &mut self,
        sub: &Subscription,
        incoming: Vec<Node>,
    ) -> Result<MergeStats> {
        let tx = self.conn.transaction()?;
        // 订阅里可能存在指纹相同的重复节点（例如机场的信息占位节点），
        // 用 Vec + 索引而不是 HashMap，避免重复项被覆盖后漏删。
        let mut existing: Vec<Node> = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT data FROM nodes WHERE sub_id = ?1")?;
            let rows = stmt.query_map(params![sub.id.to_string()], |r| r.get::<_, String>(0))?;
            for row in rows {
                existing.push(serde_json::from_str(&row?)?);
            }
        }
        let mut index: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, n) in existing.iter().enumerate() {
            index.entry(n.fingerprint()).or_default().push(i);
        }

        let mut stats = MergeStats::default();
        let mut seen: HashSet<String> = HashSet::new();
        let mut used: HashSet<usize> = HashSet::new();

        for mut n in incoming {
            let fp = n.fingerprint();
            seen.insert(fp.clone());
            n.source = NodeSource::Subscription {
                sub_id: sub.id,
                hash: fp.clone(),
            };

            let matched = index
                .get(&fp)
                .and_then(|list| list.iter().copied().find(|i| !used.contains(i)));
            if let Some(idx) = matched {
                used.insert(idx);
                let old = &existing[idx];
                if !old.overrides.is_empty() {
                    stats.preserved += 1;
                    continue;
                }
                n.id = old.id;
                stats.updated += 1;
            } else {
                stats.added += 1;
            }

            let data = serde_json::to_string(&n)?;
            tx.execute(
                r#"INSERT INTO nodes(id, sub_id, name, protocol, server, port, data, updated_at)
                   VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                   ON CONFLICT(id) DO UPDATE SET
                     sub_id=excluded.sub_id, name=excluded.name, protocol=excluded.protocol,
                     server=excluded.server, port=excluded.port, data=excluded.data,
                     updated_at=excluded.updated_at"#,
                params![
                    n.id.to_string(),
                    Some(sub.id.to_string()),
                    n.name,
                    n.protocol.scheme(),
                    n.server,
                    n.port,
                    data,
                    now()
                ],
            )?;
        }

        for (i, old) in existing.iter().enumerate() {
            if !used.contains(&i) && old.overrides.is_empty() {
                tx.execute("DELETE FROM nodes WHERE id = ?1", params![old.id.to_string()])?;
                stats.removed += 1;
            }
        }

        tx.commit()?;
        Ok(stats)
    }

    // ------------------------------------------------------------ groups

    pub fn groups(&self) -> Result<Vec<Group>> {
        let mut stmt = self.conn.prepare("SELECT data FROM groups ORDER BY updated_at DESC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out: Vec<Group> = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    pub fn upsert_group(&self, g: &Group) -> Result<()> {
        let data = serde_json::to_string(g)?;
        self.conn.execute(
            r#"INSERT INTO groups(id, data, updated_at) VALUES(?1, ?2, ?3)
               ON CONFLICT(id) DO UPDATE SET data=excluded.data, updated_at=excluded.updated_at"#,
            params![g.id.to_string(), data, now()],
        )?;
        Ok(())
    }

    pub fn delete_group(&self, id: Uuid) -> Result<()> {
        self.conn
            .execute("DELETE FROM groups WHERE id = ?1", params![id.to_string()])?;
        Ok(())
    }

    // ---------------------------------------------------------- settings

    pub fn settings(&self) -> Result<Settings> {
        let text: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'settings'", [], |r| r.get(0))
            .optional()?;
        Ok(match text {
            Some(t) => serde_json::from_str(&t)?,
            None => Settings::default(),
        })
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        let data = serde_json::to_string(s)?;
        self.conn.execute(
            r#"INSERT INTO meta(key, value) VALUES('settings', ?1)
               ON CONFLICT(key) DO UPDATE SET value=excluded.value"#,
            params![data],
        )?;
        Ok(())
    }

    /// SQLite 在线备份（包含 WAL 中的数据）。
    pub fn backup_to(&self, path: &std::path::Path) -> Result<()> {
        self.conn.execute("VACUUM INTO ?1", params![path.to_string_lossy()])?;
        Ok(())
    }

    pub fn add_traffic(
        &self,
        day: &str,
        node_id: Uuid,
        sub_id: Option<Uuid>,
        up: u64,
        down: u64,
    ) -> Result<()> {
        self.conn.execute(
            r#"INSERT INTO traffic_stats(day, node_id, sub_id, up, down)
               VALUES(?1, ?2, ?3, ?4, ?5)
               ON CONFLICT(day, node_id) DO UPDATE SET
                 up = up + excluded.up,
                 down = down + excluded.down,
                 sub_id = excluded.sub_id"#,
            params![
                day,
                node_id.to_string(),
                sub_id.map(|u| u.to_string()),
                up as i64,
                down as i64
            ],
        )?;
        Ok(())
    }

    /// 指定日期（UTC，YYYY-MM-DD）每节点流量
    pub fn traffic_by_day(
        &self,
        day: &str,
    ) -> Result<std::collections::HashMap<Uuid, (u64, u64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT node_id, up, down FROM traffic_stats WHERE day = ?1")?;
        let rows = stmt.query_map(params![day], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (id, up, down) = row?;
            if let Ok(id) = Uuid::parse_str(&id) {
                out.insert(id, (up.max(0) as u64, down.max(0) as u64));
            }
        }
        Ok(out)
    }

    pub fn traffic_node_totals(&self) -> Result<std::collections::HashMap<Uuid, (u64, u64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT node_id, SUM(up), SUM(down) FROM traffic_stats GROUP BY node_id")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (id, up, down) = row?;
            if let Ok(id) = Uuid::parse_str(&id) {
                out.insert(id, (up.max(0) as u64, down.max(0) as u64));
            }
        }
        Ok(out)
    }

    pub fn traffic_sub_totals(&self) -> Result<std::collections::HashMap<Uuid, (u64, u64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT sub_id, SUM(up), SUM(down) FROM traffic_stats WHERE sub_id IS NOT NULL GROUP BY sub_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (id, up, down) = row?;
            if let Ok(id) = Uuid::parse_str(&id) {
                out.insert(id, (up.max(0) as u64, down.max(0) as u64));
            }
        }
        Ok(out)
    }

    pub fn meta_get(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get(0))
            .optional()?)
    }

    pub fn meta_set(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            r#"INSERT INTO meta(key, value) VALUES(?1, ?2)
               ON CONFLICT(key) DO UPDATE SET value=excluded.value"#,
            params![key, value],
        )?;
        Ok(())
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open(":memory:").unwrap()
    }

    fn sample(name: &str, port: u16) -> Node {
        let mut n = Node::new(name, pt_core::Protocol::Shadowsocks, "1.2.3.4", port);
        n.cipher = Some("aes-256-gcm".into());
        n.password = Some("pw".into());
        n
    }

    #[test]
    fn node_roundtrip() {
        let s = store();
        let n = sample("a", 1);
        s.upsert_node(&n).unwrap();
        let got = s.node(n.id).unwrap().unwrap();
        assert_eq!(got.name, "a");
        assert_eq!(s.nodes().unwrap().len(), 1);
    }

    #[test]
    fn subscription_merge_protects_edits() {
        let mut s = store();
        let sub = Subscription::new("sub", "https://example.com/sub");
        s.upsert_subscription(&sub).unwrap();

        let n1 = sample("n1", 111);
        let n2 = sample("n2", 222);
        let stats = s.apply_subscription(&sub, vec![n1.clone(), n2.clone()]).unwrap();
        assert_eq!(stats.added, 2);

        // 用户编辑 n1
        let mut edited = s
            .nodes()
            .unwrap()
            .into_iter()
            .find(|n| n.name == "n1")
            .unwrap();
        edited.name = "my-n1".into();
        edited.overrides.insert("name".into());
        s.upsert_node(&edited).unwrap();

        // 订阅更新：n1 改名、n2 保持
        let mut n1b = n1.clone();
        n1b.name = "n1-v2".into();
        let stats = s.apply_subscription(&sub, vec![n1b, n2]).unwrap();
        assert_eq!(stats.preserved, 1);

        let names: Vec<String> = s.nodes().unwrap().into_iter().map(|n| n.name).collect();
        assert!(names.contains(&"my-n1".to_string()));
    }

    #[test]
    fn subscription_removes_disappeared() {
        let mut s = store();
        let sub = Subscription::new("sub", "u");
        s.apply_subscription(&sub, vec![sample("a", 1), sample("b", 2)])
            .unwrap();
        let stats = s.apply_subscription(&sub, vec![sample("a", 1)]).unwrap();
        assert_eq!(stats.removed, 1);
        assert_eq!(s.nodes().unwrap().len(), 1);
    }
}
