use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentRecord {
    pub idx: i64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub paragraph_idx: i64,
    pub raw_text: String,
    pub edited_text: String,
}

fn default_origin() -> String {
    "ui".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub task_id: String,
    pub file_name: String,
    pub is_archived: bool,
    pub state: String,
    pub idx: i64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub snippet: String,
    pub match_source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRecord {
    pub id: String,
    pub parent_task_id: Option<String>,
    pub file_name: String,
    pub source_path: String,
    pub source_dir: String,
    pub file_size_bytes: i64,
    pub duration_ms: i64,
    pub state: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub total_segments: i64,
    pub done_segments: i64,
    pub elapsed_ms: i64,
    pub model_id: String,
    pub hotwords: Option<Vec<String>>,
    pub waveform: Vec<f32>,
    pub saved_paths: Vec<String>,
    pub cache_dir: Option<String>,
    pub is_archived: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub char_count: i64,
    pub vad_segments: Option<Vec<[i64; 2]>>,
    #[serde(default = "default_origin")]
    pub origin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDetail {
    pub task: TaskRecord,
    pub segments: Vec<SegmentRecord>,
}

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建数据库目录失败: {}", e))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("打开 SQLite 失败: {}", e))?;
        conn.execute_batch(
            "
            PRAGMA busy_timeout = 5000;
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS tasks (
              id               TEXT PRIMARY KEY,
              parent_task_id   TEXT REFERENCES tasks(id) ON DELETE SET NULL,
              file_name        TEXT NOT NULL,
              source_path      TEXT NOT NULL,
              source_dir       TEXT NOT NULL,
              file_size_bytes  INTEGER NOT NULL,
              duration_ms      INTEGER NOT NULL,
              state            TEXT NOT NULL CHECK (state IN ('wait','audio','vad','asr','done','paused','cancel','error')),
              error_code       TEXT,
              error_message    TEXT,
              total_segments   INTEGER NOT NULL DEFAULT 0,
              done_segments    INTEGER NOT NULL DEFAULT 0,
              elapsed_ms       INTEGER NOT NULL DEFAULT 0,
              model_id         TEXT NOT NULL DEFAULT 'fun-asr-nano',
              hotwords_json    TEXT,
              waveform_json    TEXT,
              saved_paths_json TEXT NOT NULL DEFAULT '[]',
              cache_dir        TEXT,
              is_archived      INTEGER NOT NULL DEFAULT 0,
              sort_order       INTEGER NOT NULL DEFAULT 0,
              created_at       INTEGER NOT NULL,
              updated_at       INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS segments (
              id            INTEGER PRIMARY KEY AUTOINCREMENT,
              task_id       TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
              idx           INTEGER NOT NULL,
              start_ms      INTEGER NOT NULL,
              end_ms        INTEGER NOT NULL,
              paragraph_idx INTEGER NOT NULL DEFAULT 0,
              raw_text      TEXT NOT NULL,
              edited_text   TEXT NOT NULL,
              UNIQUE(task_id, idx)
            );

            CREATE INDEX IF NOT EXISTS idx_tasks_archived_created ON tasks(is_archived, sort_order DESC, created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_segments_task_idx ON segments(task_id, idx);

            CREATE VIRTUAL TABLE IF NOT EXISTS segments_fts USING fts5(
              task_id UNINDEXED,
              file_name,
              content,
              tokenize = 'unicode61'
            );
            ",
        )
        .map_err(|e| format!("初始化数据库结构失败: {}", e))?;

        // Smooth schema migration for existing v0.1.0 databases missing tasks.model_id / origin / idempotency_key
        let cols: Vec<String> = {
            let mut stmt = conn
                .prepare("PRAGMA table_info(tasks)")
                .map_err(|e| e.to_string())?;
            let out: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|e| e.to_string())?
                .filter_map(|r| r.ok())
                .collect();
            out
        };
        if !cols.iter().any(|c| c == "model_id") {
            conn.execute(
                "ALTER TABLE tasks ADD COLUMN model_id TEXT NOT NULL DEFAULT 'fun-asr-nano'",
                [],
            )
            .map_err(|e| format!("迁移数据库 model_id 列失败: {}", e))?;
        }
        if !cols.iter().any(|c| c == "origin") {
            conn.execute(
                "ALTER TABLE tasks ADD COLUMN origin TEXT NOT NULL DEFAULT 'ui'",
                [],
            )
            .map_err(|e| format!("迁移数据库 origin 列失败: {}", e))?;
        }
        if !cols.iter().any(|c| c == "idempotency_key") {
            conn.execute("ALTER TABLE tasks ADD COLUMN idempotency_key TEXT", [])
                .map_err(|e| format!("迁移数据库 idempotency_key 列失败: {}", e))?;
        }
        conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_tasks_idempotency_key ON tasks(idempotency_key) WHERE idempotency_key IS NOT NULL",
            [],
        )
        .map_err(|e| format!("创建幂等索引失败: {}", e))?;

        // Mark any previously interrupted active tasks as paused and unarchive any non-done tasks on restart
        let now = now_ms();
        let _ = conn.execute(
            "UPDATE tasks SET is_archived = 0, state = 'paused', updated_at = ?1 WHERE state IN ('audio', 'vad', 'asr')",
            params![now],
        );
        let _ = conn.execute(
            "UPDATE tasks SET is_archived = 0, updated_at = ?1 WHERE is_archived = 1 AND state != 'done'",
            params![now],
        );

        Ok(Self { conn })
    }

    pub fn open_readonly(path: &Path) -> Result<Self, String> {
        use rusqlite::OpenFlags;
        if !path.is_file() {
            return Err("历史数据库尚未创建".to_string());
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)
            .map_err(|e| format!("以只读模式打开 SQLite 失败: {}", e))?;
        conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA query_only = ON;")
            .map_err(|e| format!("设置只读模式失败: {}", e))?;
        Ok(Self { conn })
    }

    pub fn insert_task(&self, task: &TaskRecord) -> Result<(), String> {
        self.insert_task_with_idempotency(task, None)
    }

    pub fn insert_task_with_idempotency(
        &self,
        task: &TaskRecord,
        idempotency_key: Option<&str>,
    ) -> Result<(), String> {
        let hotwords_json = task
            .hotwords
            .as_ref()
            .map(|h| serde_json::to_string(h).unwrap_or_else(|_| "[]".to_string()));
        let waveform_json = if task.waveform.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&task.waveform).unwrap_or_else(|_| "[]".to_string()))
        };
        let saved_json = serde_json::to_string(&task.saved_paths).unwrap_or_else(|_| "[]".to_string());
        let origin = if task.origin.trim().is_empty() {
            "ui"
        } else {
            task.origin.trim()
        };
        self.conn
            .execute(
                "INSERT INTO tasks (
                    id, parent_task_id, file_name, source_path, source_dir,
                    file_size_bytes, duration_ms, state, error_code, error_message,
                    total_segments, done_segments, elapsed_ms, model_id, hotwords_json,
                    waveform_json, saved_paths_json, cache_dir, is_archived,
                    sort_order, created_at, updated_at, origin, idempotency_key
                ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24)",
                params![
                    task.id,
                    task.parent_task_id,
                    task.file_name,
                    task.source_path,
                    task.source_dir,
                    task.file_size_bytes,
                    task.duration_ms,
                    task.state,
                    task.error_code,
                    task.error_message,
                    task.total_segments,
                    task.done_segments,
                    task.elapsed_ms,
                    crate::models::normalize_model_id(&task.model_id),
                    hotwords_json,
                    waveform_json,
                    saved_json,
                    task.cache_dir,
                    if task.is_archived { 1 } else { 0 },
                    task.created_at,
                    task.created_at,
                    task.updated_at,
                    origin,
                    idempotency_key.filter(|s| !s.trim().is_empty()),
                ],
            )
            .map_err(|e| format!("插入任务失败: {}", e))?;
        Ok(())
    }

    fn has_column(&self, table: &str, col: &str) -> bool {
        let sql = format!("PRAGMA table_info({})", table);
        let Ok(mut stmt) = self.conn.prepare(&sql) else {
            return false;
        };
        let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1)) else {
            return false;
        };
        let found = rows.filter_map(|r| r.ok()).any(|c| c == col);
        found
    }

    pub fn list_tasks(&self, archived: bool, query: Option<&str>) -> Result<Vec<TaskRecord>, String> {
        let q = query.map(|s| s.trim().to_lowercase()).unwrap_or_default();
        let arch_int = if archived { 1 } else { 0 };
        let origin_expr = if self.has_column("tasks", "origin") {
            "COALESCE(t.origin, 'ui')"
        } else {
            "'ui'"
        };
        let model_expr = if self.has_column("tasks", "model_id") {
            "t.model_id"
        } else {
            "'fun-asr-nano'"
        };

        let sql = if q.is_empty() {
            format!(
                "SELECT t.id, t.parent_task_id, t.file_name, t.source_path, t.source_dir,
                        t.file_size_bytes, t.duration_ms, t.state, t.error_code, t.error_message,
                        t.total_segments, t.done_segments, t.elapsed_ms, t.hotwords_json,
                        t.waveform_json, t.saved_paths_json, t.cache_dir, t.is_archived,
                        t.created_at, t.updated_at,
                        COALESCE((SELECT SUM(LENGTH(REPLACE(REPLACE(REPLACE(s.edited_text,' ',''),'\n',''),'\r',''))) FROM segments s WHERE s.task_id = t.id), 0),
                        {},
                        {}
                 FROM tasks t
                 WHERE t.is_archived = ?1
                 ORDER BY t.sort_order DESC, t.created_at DESC",
                model_expr, origin_expr
            )
        } else {
            format!(
                "SELECT DISTINCT t.id, t.parent_task_id, t.file_name, t.source_path, t.source_dir,
                        t.file_size_bytes, t.duration_ms, t.state, t.error_code, t.error_message,
                        t.total_segments, t.done_segments, t.elapsed_ms, t.hotwords_json,
                        t.waveform_json, t.saved_paths_json, t.cache_dir, t.is_archived,
                        t.created_at, t.updated_at,
                        COALESCE((SELECT SUM(LENGTH(REPLACE(REPLACE(REPLACE(s2.edited_text,' ',''),'\n',''),'\r',''))) FROM segments s2 WHERE s2.task_id = t.id), 0),
                        {},
                        {}
                 FROM tasks t
                 LEFT JOIN segments s ON s.task_id = t.id
                 WHERE t.is_archived = ?1
                   AND (LOWER(t.file_name) LIKE ?2 OR LOWER(s.edited_text) LIKE ?2)
                 ORDER BY t.sort_order DESC, t.created_at DESC",
                model_expr, origin_expr
            )
        };
        let mut stmt = self.conn.prepare(&sql).map_err(|e| e.to_string())?;

        let mapper = |row: &rusqlite::Row<'_>| -> rusqlite::Result<TaskRecord> {
            let hotwords_json: Option<String> = row.get(13)?;
            let waveform_json: Option<String> = row.get(14)?;
            let saved_json: String = row.get(15)?;
            let model_raw: String = row.get(21)?;
            let origin: String = row.get(22)?;
            Ok(TaskRecord {
                id: row.get(0)?,
                parent_task_id: row.get(1)?,
                file_name: row.get(2)?,
                source_path: row.get(3)?,
                source_dir: row.get(4)?,
                file_size_bytes: row.get(5)?,
                duration_ms: row.get(6)?,
                state: row.get(7)?,
                error_code: row.get(8)?,
                error_message: row.get(9)?,
                total_segments: row.get(10)?,
                done_segments: row.get(11)?,
                elapsed_ms: row.get(12)?,
                model_id: crate::models::normalize_model_id(&model_raw),
                hotwords: hotwords_json.and_then(|s| serde_json::from_str(&s).ok()),
                waveform: waveform_json
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default(),
                saved_paths: serde_json::from_str(&saved_json).unwrap_or_default(),
                cache_dir: row.get(16)?,
                is_archived: row.get::<_, i64>(17)? != 0,
                created_at: row.get(18)?,
                updated_at: row.get(19)?,
                char_count: row.get(20)?,
                vad_segments: None,
                origin,
            })
        };

        let rows = if q.is_empty() {
            stmt.query_map(params![arch_int], mapper)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        } else {
            let like = format!("%{}%", q);
            stmt.query_map(params![arch_int, like], mapper)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        Ok(rows)
    }

    pub fn get_task(&self, task_id: &str) -> Result<Option<TaskRecord>, String> {
        let origin_expr = if self.has_column("tasks", "origin") {
            "COALESCE(t.origin, 'ui')"
        } else {
            "'ui'"
        };
        let model_expr = if self.has_column("tasks", "model_id") {
            "t.model_id"
        } else {
            "'fun-asr-nano'"
        };
        let sql = format!(
            "SELECT t.id, t.parent_task_id, t.file_name, t.source_path, t.source_dir,
                    t.file_size_bytes, t.duration_ms, t.state, t.error_code, t.error_message,
                    t.total_segments, t.done_segments, t.elapsed_ms, t.hotwords_json,
                    t.waveform_json, t.saved_paths_json, t.cache_dir, t.is_archived,
                    t.created_at, t.updated_at,
                    COALESCE((SELECT SUM(LENGTH(REPLACE(REPLACE(REPLACE(s.edited_text,' ',''),'\n',''),'\r',''))) FROM segments s WHERE s.task_id = t.id), 0),
                    {},
                    {}
             FROM tasks t
             WHERE t.id = ?1",
            model_expr, origin_expr
        );
        let row = self
            .conn
            .query_row(
                &sql,
                params![task_id],
                |row| {
                    let hotwords_json: Option<String> = row.get(13)?;
                    let waveform_json: Option<String> = row.get(14)?;
                    let saved_json: String = row.get(15)?;
                    let model_raw: String = row.get(21)?;
                    let origin: String = row.get(22)?;
                    Ok(TaskRecord {
                        id: row.get(0)?,
                        parent_task_id: row.get(1)?,
                        file_name: row.get(2)?,
                        source_path: row.get(3)?,
                        source_dir: row.get(4)?,
                        file_size_bytes: row.get(5)?,
                        duration_ms: row.get(6)?,
                        state: row.get(7)?,
                        error_code: row.get(8)?,
                        error_message: row.get(9)?,
                        total_segments: row.get(10)?,
                        done_segments: row.get(11)?,
                        elapsed_ms: row.get(12)?,
                        model_id: crate::models::normalize_model_id(&model_raw),
                        hotwords: hotwords_json.and_then(|s| serde_json::from_str(&s).ok()),
                        waveform: waveform_json
                            .and_then(|s| serde_json::from_str(&s).ok())
                            .unwrap_or_default(),
                        saved_paths: serde_json::from_str(&saved_json).unwrap_or_default(),
                        cache_dir: row.get(16)?,
                        is_archived: row.get::<_, i64>(17)? != 0,
                        created_at: row.get(18)?,
                        updated_at: row.get(19)?,
                        char_count: row.get(20)?,
                        vad_segments: None,
                        origin,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(row)
    }

    pub fn find_task_by_idempotency_key(&self, key: &str) -> Result<Option<TaskRecord>, String> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM tasks WHERE idempotency_key = ?1 LIMIT 1",
                params![trimmed],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match id {
            Some(tid) => self.get_task(&tid),
            None => Ok(None),
        }
    }

    pub fn find_active_task_by_source_path(&self, path: &str) -> Result<Option<TaskRecord>, String> {
        let target = normalize_win_path_key(path);
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, source_path FROM tasks
                 WHERE is_archived = 0 AND state IN ('wait', 'audio', 'vad', 'asr')
                 ORDER BY created_at DESC",
            )
            .map_err(|e| e.to_string())?;
        let matches: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        for (id, sp) in matches {
            if normalize_win_path_key(&sp) == target {
                return self.get_task(&id);
            }
        }
        Ok(None)
    }

    pub fn count_queue_tasks(&self) -> Result<usize, String> {
        let cnt: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE is_archived = 0",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(cnt.max(0) as usize)
    }

    pub fn has_pending_queue_tasks(&self) -> Result<bool, String> {
        let cnt: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE is_archived = 0 AND state IN ('wait', 'audio', 'vad', 'asr')",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(cnt > 0)
    }

    pub fn list_tasks_filtered(
        &self,
        archived: Option<bool>,
        state: Option<&str>,
        query: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<TaskRecord>, String> {
        let mut all = match archived {
            Some(a) => self.list_tasks(a, query)?,
            None => {
                let mut q_list = self.list_tasks(false, query)?;
                let h_list = self.list_tasks(true, query)?;
                q_list.extend(h_list);
                q_list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
                q_list
            }
        };
        if let Some(st) = state.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            all.retain(|t| t.state == st);
        }
        let lim = limit.clamp(1, 200);
        Ok(all.into_iter().skip(offset).take(lim).collect())
    }

    pub fn search_segments(
        &self,
        query: &str,
        archived: Option<bool>,
        limit: usize,
        snippet_chars: usize,
    ) -> Result<Vec<SearchHit>, String> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 100);
        let snip_len = snippet_chars.clamp(40, 400);
        let mut hits: Vec<SearchHit> = Vec::new();

        // 1. Try FTS5 first (safe quoted literal query)
        let fts_escaped = format!("\"{}\"", q.replace('"', "\"\""));
        let fts_sql = match archived {
            Some(true) => "SELECT t.id, t.file_name, t.is_archived, t.state FROM segments_fts f JOIN tasks t ON t.id = f.task_id WHERE t.is_archived = 1 AND segments_fts MATCH ?1 LIMIT ?2",
            Some(false) => "SELECT t.id, t.file_name, t.is_archived, t.state FROM segments_fts f JOIN tasks t ON t.id = f.task_id WHERE t.is_archived = 0 AND segments_fts MATCH ?1 LIMIT ?2",
            None => "SELECT t.id, t.file_name, t.is_archived, t.state FROM segments_fts f JOIN tasks t ON t.id = f.task_id WHERE segments_fts MATCH ?1 LIMIT ?2",
        };
        let mut fts_task_ids: Vec<(String, String, bool, String)> = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(fts_sql) {
            if let Ok(rows) = stmt.query_map(params![fts_escaped, lim as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? != 0,
                    row.get::<_, String>(3)?,
                ))
            }) {
                for r in rows.flatten() {
                    if !fts_task_ids.iter().any(|x| x.0 == r.0) {
                        fts_task_ids.push(r);
                    }
                }
            }
        }

        let q_lower = q.to_lowercase();
        for (tid, fname, is_arch, st) in fts_task_ids {
            if hits.len() >= lim {
                break;
            }
            if let Ok(segs) = self.get_segments(&tid) {
                let matched = segs
                    .into_iter()
                    .find(|s| s.edited_text.to_lowercase().contains(&q_lower));
                if let Some(seg) = matched {
                    hits.push(SearchHit {
                        task_id: tid,
                        file_name: fname,
                        is_archived: is_arch,
                        state: st,
                        idx: seg.idx,
                        start_ms: seg.start_ms,
                        end_ms: seg.end_ms,
                        snippet: make_snippet(&seg.edited_text, q, snip_len),
                        match_source: "fts".to_string(),
                    });
                }
            }
        }

        // 2. Fallback to substring LIKE scan (essential for CJK phrases under unicode61)
        if hits.is_empty() {
            let like = format!("%{}%", q_lower);
            let like_sql = match archived {
                Some(true) => "SELECT t.id, t.file_name, t.is_archived, t.state, s.idx, s.start_ms, s.end_ms, s.edited_text FROM segments s JOIN tasks t ON t.id = s.task_id WHERE t.is_archived = 1 AND LOWER(s.edited_text) LIKE ?1 ORDER BY t.created_at DESC, s.idx ASC LIMIT ?2",
                Some(false) => "SELECT t.id, t.file_name, t.is_archived, t.state, s.idx, s.start_ms, s.end_ms, s.edited_text FROM segments s JOIN tasks t ON t.id = s.task_id WHERE t.is_archived = 0 AND LOWER(s.edited_text) LIKE ?1 ORDER BY t.created_at DESC, s.idx ASC LIMIT ?2",
                None => "SELECT t.id, t.file_name, t.is_archived, t.state, s.idx, s.start_ms, s.end_ms, s.edited_text FROM segments s JOIN tasks t ON t.id = s.task_id WHERE LOWER(s.edited_text) LIKE ?1 ORDER BY t.created_at DESC, s.idx ASC LIMIT ?2",
            };
            let mut stmt = self.conn.prepare(like_sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![like, lim as i64], |row| {
                    let text: String = row.get(7)?;
                    Ok(SearchHit {
                        task_id: row.get(0)?,
                        file_name: row.get(1)?,
                        is_archived: row.get::<_, i64>(2)? != 0,
                        state: row.get(3)?,
                        idx: row.get(4)?,
                        start_ms: row.get(5)?,
                        end_ms: row.get(6)?,
                        snippet: make_snippet(&text, q, snip_len),
                        match_source: "like".to_string(),
                    })
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            hits = rows;
        }

        // Also match file names if still empty
        if hits.is_empty() {
            let like = format!("%{}%", q_lower);
            let fn_sql = match archived {
                Some(true) => "SELECT id, file_name, is_archived, state FROM tasks WHERE is_archived = 1 AND LOWER(file_name) LIKE ?1 ORDER BY created_at DESC LIMIT ?2",
                Some(false) => "SELECT id, file_name, is_archived, state FROM tasks WHERE is_archived = 0 AND LOWER(file_name) LIKE ?1 ORDER BY created_at DESC LIMIT ?2",
                None => "SELECT id, file_name, is_archived, state FROM tasks WHERE LOWER(file_name) LIKE ?1 ORDER BY created_at DESC LIMIT ?2",
            };
            let mut stmt = self.conn.prepare(fn_sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![like, lim as i64], |row| {
                    let fname: String = row.get(1)?;
                    Ok(SearchHit {
                        task_id: row.get(0)?,
                        file_name: fname.clone(),
                        is_archived: row.get::<_, i64>(2)? != 0,
                        state: row.get(3)?,
                        idx: -1,
                        start_ms: 0,
                        end_ms: 0,
                        snippet: fname,
                        match_source: "filename".to_string(),
                    })
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            hits = rows;
        }

        Ok(hits)
    }

    pub fn get_task_detail(&self, task_id: &str) -> Result<Option<TaskDetail>, String> {
        let Some(task) = self.get_task(task_id)? else {
            return Ok(None);
        };
        let segments = self.get_segments(task_id)?;
        Ok(Some(TaskDetail { task, segments }))
    }

    pub fn get_segments(&self, task_id: &str) -> Result<Vec<SegmentRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT idx, start_ms, end_ms, paragraph_idx, raw_text, edited_text
                 FROM segments
                 WHERE task_id = ?1
                 ORDER BY idx ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![task_id], |row| {
                Ok(SegmentRecord {
                    idx: row.get(0)?,
                    start_ms: row.get(1)?,
                    end_ms: row.get(2)?,
                    paragraph_idx: row.get(3)?,
                    raw_text: row.get(4)?,
                    edited_text: row.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn get_last_segment_info(&self, task_id: &str) -> Result<Option<(i64, i64, i64, String)>, String> {
        self.conn
            .query_row(
                "SELECT idx, end_ms, paragraph_idx, edited_text
                 FROM segments
                 WHERE task_id = ?1
                 ORDER BY idx DESC
                 LIMIT 1",
                params![task_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn paragraph_char_len(&self, task_id: &str, paragraph_idx: i64) -> Result<usize, String> {
        let len: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(edited_text)), 0) FROM segments WHERE task_id = ?1 AND paragraph_idx = ?2",
                params![task_id, paragraph_idx],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(len as usize)
    }

    pub fn insert_segments_batch(
        &mut self,
        task_id: &str,
        items: &[SegmentRecord],
        elapsed_ms: i64,
    ) -> Result<i64, String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO segments (task_id, idx, start_ms, end_ms, paragraph_idx, raw_text, edited_text)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(task_id, idx) DO UPDATE SET
                        start_ms = excluded.start_ms,
                        end_ms = excluded.end_ms,
                        paragraph_idx = excluded.paragraph_idx,
                        raw_text = excluded.raw_text,
                        edited_text = excluded.edited_text",
                )
                .map_err(|e| e.to_string())?;
            for seg in items {
                stmt.execute(params![
                    task_id,
                    seg.idx,
                    seg.start_ms,
                    seg.end_ms,
                    seg.paragraph_idx,
                    seg.raw_text,
                    seg.edited_text,
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        let done_count: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM segments WHERE task_id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE tasks SET done_segments = ?1, elapsed_ms = ?2, updated_at = ?3 WHERE id = ?4",
            params![done_count, elapsed_ms, now_ms(), task_id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        self.refresh_fts(task_id)?;
        Ok(done_count)
    }

    pub fn update_segment_text(
        &self,
        task_id: &str,
        idx: i64,
        new_text: &str,
    ) -> Result<i64, String> {
        self.conn
            .execute(
                "UPDATE segments SET edited_text = ?1 WHERE task_id = ?2 AND idx = ?3",
                params![new_text, task_id, idx],
            )
            .map_err(|e| format!("更新单句文本失败: {}", e))?;
        self.conn
            .execute(
                "UPDATE tasks SET updated_at = ?1 WHERE id = ?2",
                params![now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        self.refresh_fts(task_id)?;
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(REPLACE(REPLACE(REPLACE(edited_text,' ',''),'\n',''),'\r',''))), 0)
                 FROM segments WHERE task_id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(count)
    }

    pub fn update_segments_batch(
        &mut self,
        task_id: &str,
        updates: &[(i64, String)],
    ) -> Result<(usize, i64), String> {
        if self.get_task(task_id)?.is_none() {
            return Err("任务不存在".to_string());
        }
        if updates.is_empty() {
            let count: i64 = self
                .conn
                .query_row(
                    "SELECT COALESCE(SUM(LENGTH(REPLACE(REPLACE(REPLACE(edited_text,' ',''),'\n',''),'\r',''))), 0)
                     FROM segments WHERE task_id = ?1",
                    params![task_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            return Ok((0, count));
        }

        let now = now_ms();
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        for (idx, new_text) in updates {
            let affected = tx
                .execute(
                    "UPDATE segments SET edited_text = ?1 WHERE task_id = ?2 AND idx = ?3",
                    params![new_text, task_id, idx],
                )
                .map_err(|e| format!("更新分段文本失败: {}", e))?;
            if affected == 0 {
                return Err(format!("分段不存在: idx={}", idx));
            }
        }
        let count: i64 = tx
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(REPLACE(REPLACE(REPLACE(edited_text,' ',''),'\n',''),'\r',''))), 0)
                 FROM segments WHERE task_id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE tasks SET updated_at = ?1 WHERE id = ?2",
            params![now, task_id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;

        self.refresh_fts(task_id)?;
        Ok((updates.len(), count))
    }

    fn refresh_fts(&self, task_id: &str) -> Result<(), String> {
        let file_name: Option<String> = self
            .conn
            .query_row("SELECT file_name FROM tasks WHERE id = ?1", params![task_id], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(name) = file_name else {
            return Ok(());
        };
        let content: String = self
            .conn
            .query_row(
                "SELECT COALESCE(GROUP_CONCAT(edited_text, ' '), '') FROM (SELECT edited_text FROM segments WHERE task_id = ?1 ORDER BY idx ASC)",
                params![task_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let _ = self
            .conn
            .execute("DELETE FROM segments_fts WHERE task_id = ?1", params![task_id]);
        let _ = self.conn.execute(
            "INSERT INTO segments_fts (task_id, file_name, content) VALUES (?1, ?2, ?3)",
            params![task_id, name, content],
        );
        Ok(())
    }

    pub fn update_task_state(
        &self,
        task_id: &str,
        state: &str,
        error_code: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE tasks SET state = ?1, error_code = ?2, error_message = ?3, updated_at = ?4 WHERE id = ?5",
                params![state, error_code, error_message, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_task_waveform_and_cache(
        &self,
        task_id: &str,
        duration_ms: i64,
        waveform: &[f32],
        cache_dir: &str,
    ) -> Result<(), String> {
        let wf = serde_json::to_string(waveform).unwrap_or_else(|_| "[]".to_string());
        self.conn
            .execute(
                "UPDATE tasks SET duration_ms = ?1, waveform_json = ?2, cache_dir = ?3, updated_at = ?4 WHERE id = ?5",
                params![duration_ms, wf, cache_dir, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_task_total_segments(&self, task_id: &str, total: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE tasks SET total_segments = ?1, updated_at = ?2 WHERE id = ?3",
                params![total, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_task_elapsed(&self, task_id: &str, elapsed_ms: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE tasks SET elapsed_ms = ?1, updated_at = ?2 WHERE id = ?3",
                params![elapsed_ms, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_task_saved_paths(&self, task_id: &str, paths: &[String]) -> Result<(), String> {
        let json = serde_json::to_string(paths).unwrap_or_else(|_| "[]".to_string());
        self.conn
            .execute(
                "UPDATE tasks SET saved_paths_json = ?1, updated_at = ?2 WHERE id = ?3",
                params![json, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_task_hotwords(&self, task_id: &str, hotwords: &[String]) -> Result<(), String> {
        let json = serde_json::to_string(hotwords).unwrap_or_else(|_| "[]".to_string());
        self.conn
            .execute(
                "UPDATE tasks SET hotwords_json = ?1, updated_at = ?2 WHERE id = ?3",
                params![json, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_task_model_id(&self, task_id: &str, model_id: &str) -> Result<(), String> {
        let norm = crate::models::normalize_model_id(model_id);
        self.conn
            .execute(
                "UPDATE tasks SET model_id = ?1, updated_at = ?2 WHERE id = ?3",
                params![norm, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn move_task_to_top(&self, task_id: &str) -> Result<(), String> {
        let max_order: i64 = self
            .conn
            .query_row("SELECT COALESCE(MAX(sort_order), 0) FROM tasks", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let next_order = max_order.max(now_ms()) + 1;
        self.conn
            .execute(
                "UPDATE tasks SET sort_order = ?1, updated_at = ?2 WHERE id = ?3",
                params![next_order, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn reorder_queue_tasks(&mut self, ordered_ids: &[String]) -> Result<Vec<String>, String> {
        let current_ids = self.list_task_ids_by_archived(false)?;
        if current_ids.is_empty() {
            return Ok(Vec::new());
        }
        let current_set: std::collections::HashSet<String> = current_ids.iter().cloned().collect();
        let mut seen = std::collections::HashSet::new();
        let mut final_order: Vec<String> = Vec::with_capacity(current_ids.len());

        for raw in ordered_ids {
            let id = raw.trim();
            if !id.is_empty() && current_set.contains(id) && seen.insert(id.to_string()) {
                final_order.push(id.to_string());
            }
        }
        for id in current_ids {
            if seen.insert(id.clone()) {
                final_order.push(id);
            }
        }

        let now = now_ms();
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let max_order: i64 = tx
            .query_row("SELECT COALESCE(MAX(sort_order), 0) FROM tasks", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let top = max_order.max(now) + final_order.len() as i64 + 10;
        for (i, id) in final_order.iter().enumerate() {
            tx.execute(
                "UPDATE tasks SET sort_order = ?1, updated_at = ?2 WHERE id = ?3",
                params![top - i as i64, now, id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(final_order)
    }

    pub fn set_task_archived(&self, task_id: &str, archived: bool) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE tasks SET is_archived = ?1, updated_at = ?2 WHERE id = ?3",
                params![if archived { 1 } else { 0 }, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn reset_task_for_restart(&mut self, task_id: &str, new_model_id: Option<&str>) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM segments WHERE task_id = ?1", params![task_id])
            .map_err(|e| e.to_string())?;
        let _ = tx.execute("DELETE FROM segments_fts WHERE task_id = ?1", params![task_id]);
        if let Some(mid) = new_model_id {
            let norm = crate::models::normalize_model_id(mid);
            tx.execute(
                "UPDATE tasks
                 SET state = 'wait', error_code = NULL, error_message = NULL,
                     done_segments = 0, elapsed_ms = 0, saved_paths_json = '[]',
                     model_id = ?1, is_archived = 0, updated_at = ?2
                 WHERE id = ?3",
                params![norm, now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        } else {
            tx.execute(
                "UPDATE tasks
                 SET state = 'wait', error_code = NULL, error_message = NULL,
                     done_segments = 0, elapsed_ms = 0, saved_paths_json = '[]',
                     is_archived = 0, updated_at = ?1
                 WHERE id = ?2",
                params![now_ms(), task_id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_queue_task_ids_by_states(&self, states: &[&str]) -> Result<Vec<String>, String> {
        if states.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; states.len()].join(",");
        let sql = format!(
            "SELECT id FROM tasks WHERE is_archived = 0 AND state IN ({}) ORDER BY sort_order DESC, created_at DESC",
            placeholders
        );
        let mut stmt = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let params_vec: Vec<&dyn rusqlite::ToSql> = states.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let rows = stmt
            .query_map(params_vec.as_slice(), |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn list_task_ids_by_archived(&self, archived: bool) -> Result<Vec<String>, String> {
        let arch_int = if archived { 1 } else { 0 };
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM tasks WHERE is_archived = ?1 ORDER BY sort_order DESC, created_at DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![arch_int], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn delete_tasks_by_ids(&mut self, ids: &[String]) -> Result<Vec<String>, String> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut candidate_caches = std::collections::HashSet::new();
        for id in ids {
            let cache: Option<String> = tx
                .query_row("SELECT cache_dir FROM tasks WHERE id = ?1", params![id], |r| r.get(0))
                .optional()
                .map_err(|e| e.to_string())?
                .flatten();
            if let Some(dir) = cache {
                if !dir.trim().is_empty() {
                    candidate_caches.insert(dir);
                }
            }
        }
        for id in ids {
            let _ = tx.execute("DELETE FROM segments_fts WHERE task_id = ?1", params![id]);
            tx.execute("DELETE FROM tasks WHERE id = ?1", params![id])
                .map_err(|e| e.to_string())?;
        }
        let mut orphan_caches = Vec::new();
        for dir in candidate_caches {
            let ref_count: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM tasks WHERE cache_dir = ?1",
                    params![&dir],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if ref_count == 0 {
                orphan_caches.push(dir);
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(orphan_caches)
    }

    pub fn next_waiting_task(&self) -> Result<Option<TaskRecord>, String> {
        let id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM tasks WHERE is_archived = 0 AND state = 'wait' ORDER BY sort_order DESC, created_at ASC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(id) = id {
            self.get_task(&id)
        } else {
            Ok(None)
        }
    }
}

fn normalize_win_path_key(path: &str) -> String {
    let trimmed = path.trim();
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    stripped.replace('/', "\\").to_lowercase()
}

fn make_snippet(text: &str, query: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    let q_lower = query.to_lowercase();
    let lower_text = text.to_lowercase();
    let byte_pos = lower_text.find(&q_lower).unwrap_or(0);
    let char_pos = lower_text[..byte_pos].chars().count();
    let q_len = query.chars().count();
    let half = max_chars.saturating_sub(q_len) / 2;
    let start = char_pos.saturating_sub(half);
    let end = (start + max_chars).min(chars.len());
    let start = end.saturating_sub(max_chars);
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for c in &chars[start..end] {
        out.push(*c);
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn compute_paragraph_idx(
    prev_end_ms: Option<i64>,
    prev_para_idx: i64,
    prev_para_chars: usize,
    prev_text: &str,
    curr_start_ms: i64,
) -> i64 {
    let Some(prev_end) = prev_end_ms else {
        return 0;
    };
    let gap = curr_start_ms - prev_end;
    if gap >= 1500 {
        return prev_para_idx + 1;
    }
    let last_char = prev_text.trim_end().chars().last();
    let is_sentence_end = matches!(last_char, Some('。' | '！' | '？' | '.' | '!' | '?'));
    if prev_para_chars >= 180 && is_sentence_end {
        return prev_para_idx + 1;
    }
    prev_para_idx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_segment_edit_preserves_raw_and_search() {
        let dir = std::env::temp_dir().join(format!("voiceink_db_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("history.db");
        let mut db = Database::open(&db_file).unwrap();

        let task = TaskRecord {
            id: "t1".into(),
            parent_task_id: None,
            file_name: "UE5_demo.mp4".into(),
            source_path: r"D:\Videos\UE5_demo.mp4".into(),
            source_dir: r"D:\Videos".into(),
            file_size_bytes: 1024,
            duration_ms: 10_000,
            state: "done".into(),
            error_code: None,
            error_message: None,
            total_segments: 2,
            done_segments: 2,
            elapsed_ms: 1200,
            model_id: "fun-asr-nano".into(),
            hotwords: None,
            waveform: vec![0.2, 0.8],
            saved_paths: vec![],
            cache_dir: None,
            is_archived: true,
            created_at: 1000,
            updated_at: 1000,
            char_count: 0,
            vad_segments: None,
            origin: "ui".into(),
        };
        db.insert_task(&task).unwrap();

        let segs = vec![
            SegmentRecord {
                idx: 0,
                start_ms: 100,
                end_ms: 2000,
                paragraph_idx: 0,
                raw_text: "原始识别文本".into(),
                edited_text: "原始识别文本".into(),
            },
            SegmentRecord {
                idx: 1,
                start_ms: 4000,
                end_ms: 6000,
                paragraph_idx: 1,
                raw_text: "Unreal Engine 材质".into(),
                edited_text: "Unreal Engine 材质".into(),
            },
        ];
        let done = db.insert_segments_batch("t1", &segs, 1200).unwrap();
        assert_eq!(done, 2);

        db.update_segment_text("t1", 0, "校对后文本").unwrap();
        let detail = db.get_task_detail("t1").unwrap().unwrap();
        assert_eq!(detail.segments[0].raw_text, "原始识别文本");
        assert_eq!(detail.segments[0].edited_text, "校对后文本");

        let hits = db.list_tasks(true, Some("校对后")).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "t1");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paragraph_grouping_rules() {
        assert_eq!(compute_paragraph_idx(None, 0, 0, "", 500), 0);
        assert_eq!(compute_paragraph_idx(Some(1000), 0, 20, "你好。", 2000), 0);
        assert_eq!(compute_paragraph_idx(Some(1000), 0, 20, "你好。", 2500), 1);
        assert_eq!(compute_paragraph_idx(Some(1000), 1, 185, "说完这一句。", 1200), 2);
        assert_eq!(compute_paragraph_idx(Some(1000), 1, 185, "还没说完，", 1200), 1);
    }

    #[test]
    fn restart_clears_segments_and_preserves_cache() {
        let dir = std::env::temp_dir().join(format!("voiceink_restart_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("history.db");
        let mut db = Database::open(&db_file).unwrap();

        let task = TaskRecord {
            id: "r1".into(),
            parent_task_id: None,
            file_name: "clip.mp4".into(),
            source_path: r"D:\Videos\clip.mp4".into(),
            source_dir: r"D:\Videos".into(),
            file_size_bytes: 2048,
            duration_ms: 12_000,
            state: "cancel".into(),
            error_code: Some("ERR".into()),
            error_message: Some("boom".into()),
            total_segments: 3,
            done_segments: 1,
            elapsed_ms: 500,
            model_id: "fun-asr-nano".into(),
            hotwords: Some(vec!["VoiceInk".into()]),
            waveform: vec![0.1, 0.5, 0.9],
            saved_paths: vec![r"D:\Videos\clip.txt".into()],
            cache_dir: Some(r"C:\Cache\r1".into()),
            is_archived: false,
            created_at: 1000,
            updated_at: 1000,
            char_count: 0,
            vad_segments: None,
            origin: "ui".into(),
        };
        db.insert_task(&task).unwrap();
        db.insert_segments_batch(
            "r1",
            &[SegmentRecord {
                idx: 0,
                start_ms: 0,
                end_ms: 1000,
                paragraph_idx: 0,
                raw_text: "半截文字".into(),
                edited_text: "半截文字".into(),
            }],
            500,
        )
        .unwrap();

        db.reset_task_for_restart("r1", Some("sensevoice-small")).unwrap();
        let detail = db.get_task_detail("r1").unwrap().unwrap();
        assert_eq!(detail.task.state, "wait");
        assert_eq!(detail.task.done_segments, 0);
        assert_eq!(detail.task.elapsed_ms, 0);
        assert_eq!(detail.task.model_id, "sensevoice-small");
        assert_eq!(detail.task.error_code, None);
        assert_eq!(detail.task.error_message, None);
        assert!(detail.task.saved_paths.is_empty());
        assert!(!detail.task.is_archived);
        assert!(detail.segments.is_empty());
        assert_eq!(detail.task.cache_dir.as_deref(), Some(r"C:\Cache\r1"));
        assert_eq!(detail.task.waveform, vec![0.1, 0.5, 0.9]);
        assert_eq!(detail.task.hotwords, Some(vec!["VoiceInk".to_string()]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shared_cache_refcount_protects_sibling() {
        let dir = std::env::temp_dir().join(format!("voiceink_cache_rc_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("history.db");
        let mut db = Database::open(&db_file).unwrap();

        let shared_cache = r"C:\Cache\shared".to_string();
        for id in ["p1", "c1"] {
            let task = TaskRecord {
                id: id.into(),
                parent_task_id: if id == "c1" { Some("p1".into()) } else { None },
                file_name: format!("{}.mp4", id),
                source_path: format!(r"D:\Videos\{}.mp4", id),
                source_dir: r"D:\Videos".into(),
                file_size_bytes: 100,
                duration_ms: 1000,
                state: "done".into(),
                error_code: None,
                error_message: None,
                total_segments: 0,
                done_segments: 0,
                elapsed_ms: 0,
                model_id: "fun-asr-nano".into(),
                hotwords: None,
                waveform: vec![],
                saved_paths: vec![],
                cache_dir: Some(shared_cache.clone()),
                is_archived: true,
                created_at: 1000,
                updated_at: 1000,
                char_count: 0,
                vad_segments: None,
                origin: "ui".into(),
            };
            db.insert_task(&task).unwrap();
        }

        let orphans_after_first = db.delete_tasks_by_ids(&["p1".to_string()]).unwrap();
        assert!(orphans_after_first.is_empty());

        let orphans_after_second = db.delete_tasks_by_ids(&["c1".to_string()]).unwrap();
        assert_eq!(orphans_after_second, vec![shared_cache]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_recovery_unarchives_non_done_tasks() {
        let dir = std::env::temp_dir().join(format!("voiceink_recover_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("history.db");

        {
            let db = Database::open(&db_file).unwrap();
            let active_bad = TaskRecord {
                id: "stuck_asr".into(),
                parent_task_id: None,
                file_name: "stuck.mp4".into(),
                source_path: r"D:\Videos\stuck.mp4".into(),
                source_dir: r"D:\Videos".into(),
                file_size_bytes: 100,
                duration_ms: 1000,
                state: "asr".into(),
                error_code: None,
                error_message: None,
                total_segments: 10,
                done_segments: 0,
                elapsed_ms: 0,
                model_id: "fun-asr-nano".into(),
                hotwords: None,
                waveform: vec![],
                saved_paths: vec![],
                cache_dir: None,
                is_archived: true,
                created_at: 1000,
                updated_at: 1000,
                char_count: 0,
                vad_segments: None,
                origin: "ui".into(),
            };
            let genuine_done = TaskRecord {
                id: "real_done".into(),
                state: "done".into(),
                is_archived: true,
                file_name: "done.mp4".into(),
                source_path: r"D:\Videos\done.mp4".into(),
                ..active_bad.clone()
            };
            db.insert_task(&active_bad).unwrap();
            db.insert_task(&genuine_done).unwrap();
        }

        let db = Database::open(&db_file).unwrap();
        let stuck = db.get_task("stuck_asr").unwrap().unwrap();
        assert_eq!(stuck.state, "paused");
        assert!(!stuck.is_archived);

        let done = db.get_task("real_done").unwrap().unwrap();
        assert_eq!(done.state, "done");
        assert!(done.is_archived);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_legacy_tasks_table_adding_model_id() {
        let dir = std::env::temp_dir().join(format!("voiceink_migrate_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("history.db");

        {
            let conn = Connection::open(&db_file).unwrap();
            conn.execute_batch(
                "CREATE TABLE tasks (
                    id TEXT PRIMARY KEY,
                    parent_task_id TEXT,
                    file_name TEXT NOT NULL,
                    source_path TEXT NOT NULL,
                    source_dir TEXT NOT NULL,
                    file_size_bytes INTEGER NOT NULL,
                    duration_ms INTEGER NOT NULL,
                    state TEXT NOT NULL,
                    error_code TEXT,
                    error_message TEXT,
                    total_segments INTEGER NOT NULL DEFAULT 0,
                    done_segments INTEGER NOT NULL DEFAULT 0,
                    elapsed_ms INTEGER NOT NULL DEFAULT 0,
                    hotwords_json TEXT,
                    waveform_json TEXT,
                    saved_paths_json TEXT NOT NULL DEFAULT '[]',
                    cache_dir TEXT,
                    is_archived INTEGER NOT NULL DEFAULT 0,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE segments (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    task_id TEXT NOT NULL,
                    idx INTEGER NOT NULL,
                    start_ms INTEGER NOT NULL,
                    end_ms INTEGER NOT NULL,
                    paragraph_idx INTEGER NOT NULL DEFAULT 0,
                    raw_text TEXT NOT NULL,
                    edited_text TEXT NOT NULL
                );
                INSERT INTO tasks (id, file_name, source_path, source_dir, file_size_bytes, duration_ms, state, is_archived, created_at, updated_at)
                VALUES ('old1', 'legacy.mp4', 'D:\\legacy.mp4', 'D:\\', 100, 1000, 'done', 1, 100, 100);"
            ).unwrap();
        }

        // Verify read-only access succeeds even BEFORE migration on legacy schema
        {
            let ro_legacy = Database::open_readonly(&db_file).unwrap();
            let list = ro_legacy.list_tasks(true, None).unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].origin, "ui");
            assert_eq!(list[0].model_id, "fun-asr-nano");
            assert_eq!(ro_legacy.get_task("old1").unwrap().unwrap().origin, "ui");
        }

        let db = Database::open(&db_file).unwrap();
        let t = db.get_task("old1").unwrap().unwrap();
        assert_eq!(t.model_id, "fun-asr-nano");
        db.update_task_model_id("old1", "sensevoice-small").unwrap();
        assert_eq!(db.get_task("old1").unwrap().unwrap().model_id, "sensevoice-small");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn readonly_open_idempotency_and_cjk_search_fallback() {
        let dir = std::env::temp_dir().join(format!("voiceink_ai_db_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("history.db");

        {
            let mut db = Database::open(&db_file).unwrap();
            let t = TaskRecord {
                id: "ai_1".into(),
                parent_task_id: None,
                file_name: "色彩讲座.mp4".into(),
                source_path: r"D:\Videos\色彩讲座.mp4".into(),
                source_dir: r"D:\Videos".into(),
                file_size_bytes: 2048,
                duration_ms: 5000,
                state: "done".into(),
                error_code: None,
                error_message: None,
                total_segments: 1,
                done_segments: 1,
                elapsed_ms: 100,
                model_id: "fun-asr-nano".into(),
                hotwords: None,
                waveform: vec![0.1, 0.2],
                saved_paths: vec![],
                cache_dir: None,
                is_archived: true,
                created_at: 1000,
                updated_at: 1000,
                char_count: 0,
                vad_segments: None,
                origin: "ai".into(),
            };
            db.insert_task_with_idempotency(&t, Some("idem-1")).unwrap();
            assert!(db.insert_task_with_idempotency(&t, Some("idem-1")).is_err());
            db.insert_segments_batch(
                "ai_1",
                &[SegmentRecord {
                    idx: 0,
                    start_ms: 0,
                    end_ms: 3000,
                    paragraph_idx: 0,
                    raw_text: "今天主要讨论画面里的冷暖关系和色质变化。".into(),
                    edited_text: "今天主要讨论画面里的冷暖关系和色质变化。".into(),
                }],
                100,
            )
            .unwrap();
        }

        let ro = Database::open_readonly(&db_file).unwrap();
        assert!(ro.find_task_by_idempotency_key("idem-1").unwrap().is_some());
        let hits = ro.search_segments("冷暖关系", Some(true), 10, 80).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].task_id, "ai_1");
        assert!(hits[0].snippet.contains("冷暖关系"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reorder_queue_and_batch_update_segments() {
        let dir = std::env::temp_dir().join(format!("voiceink_reorder_seg_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("history.db");
        let mut db = Database::open(&db_file).unwrap();

        for (i, id) in ["q1", "q2", "q3"].iter().enumerate() {
            let t = TaskRecord {
                id: (*id).into(),
                parent_task_id: None,
                file_name: format!("{}.mp4", id),
                source_path: format!(r"D:\Videos\{}.mp4", id),
                source_dir: r"D:\Videos".into(),
                file_size_bytes: 100,
                duration_ms: 1000,
                state: "wait".into(),
                error_code: None,
                error_message: None,
                total_segments: 2,
                done_segments: 2,
                elapsed_ms: 10,
                model_id: "fun-asr-nano".into(),
                hotwords: None,
                waveform: vec![],
                saved_paths: vec![],
                cache_dir: None,
                is_archived: false,
                created_at: 100 + i as i64,
                updated_at: 100 + i as i64,
                char_count: 0,
                vad_segments: None,
                origin: "ui".into(),
            };
            db.insert_task(&t).unwrap();
        }

        // Partial reorder puts q2 first, ignores nonexistent ID, keeps remaining relative order (q3, q1)
        let final_order = db
            .reorder_queue_tasks(&["q2".into(), "missing".into(), "q2".into()])
            .unwrap();
        assert_eq!(final_order, vec!["q2", "q3", "q1"]);
        assert_eq!(db.next_waiting_task().unwrap().unwrap().id, "q2");

        db.insert_segments_batch(
            "q1",
            &[
                SegmentRecord {
                    idx: 0,
                    start_ms: 0,
                    end_ms: 1000,
                    paragraph_idx: 0,
                    raw_text: "马提斯的色彩".into(),
                    edited_text: "马提斯的色彩".into(),
                },
                SegmentRecord {
                    idx: 1,
                    start_ms: 1000,
                    end_ms: 2000,
                    paragraph_idx: 0,
                    raw_text: "色制变化".into(),
                    edited_text: "色制变化".into(),
                },
            ],
            10,
        )
        .unwrap();

        // Missing idx must roll back earlier update in batch
        assert!(db
            .update_segments_batch(
                "q1",
                &[(0, "不应保存".into()), (99, "不存在".into())]
            )
            .is_err());
        assert_eq!(db.get_segments("q1").unwrap()[0].edited_text, "马提斯的色彩");

        // Valid batch update refreshes char_count and FTS
        let (cnt, chars) = db
            .update_segments_batch(
                "q1",
                &[(0, "马蒂斯的色彩".into()), (1, "色质变化".into())],
            )
            .unwrap();
        assert_eq!(cnt, 2);
        assert_eq!(chars, 10);
        assert_eq!(db.get_task("q1").unwrap().unwrap().char_count, 10);
        let hits = db.search_segments("马蒂斯", Some(false), 10, 80).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].task_id, "q1");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
