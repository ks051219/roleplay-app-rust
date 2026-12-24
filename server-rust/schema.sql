CREATE TABLE app_settings (
          key        TEXT PRIMARY KEY,
          value      TEXT NOT NULL,
          updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
        );

CREATE TABLE chapter_summaries (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL DEFAULT '前情提要',
  content      TEXT NOT NULL CHECK (length(trim(content)) > 0),
  source       TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual', 'ai')),
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE character_addresses (
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  stage        TEXT NOT NULL CHECK (stage IN ('初识', '熟悉', '亲近', '信任', '依赖')),
  term         TEXT NOT NULL DEFAULT '',
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  PRIMARY KEY (character_id, stage)
);

CREATE TABLE character_album (
  id                TEXT PRIMARY KEY,
  character_id      TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title             TEXT NOT NULL DEFAULT '名场面',
  content           TEXT NOT NULL CHECK (length(trim(content)) > 0),
  source_message_id TEXT,
  created_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE character_conflicts (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 120),
  detail       TEXT NOT NULL DEFAULT '',
  status       TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'resolved')),
  resolution   TEXT NOT NULL DEFAULT '',
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  resolved_at  TEXT,
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE character_diaries (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL DEFAULT '角色日记',
  content      TEXT NOT NULL CHECK (length(trim(content)) > 0),
  mood         TEXT NOT NULL DEFAULT '',
  source       TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual', 'ai')),
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  auto_generated INTEGER NOT NULL DEFAULT 0,
  diary_day    TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS character_diary_settings (
  character_id TEXT PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
  auto_enabled INTEGER NOT NULL DEFAULT 1,
  last_diary_day TEXT NOT NULL DEFAULT '',
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE character_invitations (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 120),
  detail       TEXT NOT NULL DEFAULT '',
  kind         TEXT NOT NULL DEFAULT 'invite' CHECK (kind IN ('invite', 'event')),
  due_at       TEXT,
  status       TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'done', 'cancelled')),
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE character_milestones (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 80),
  date_text    TEXT NOT NULL CHECK (date_text GLOB '????-??-??'),
  recurring    INTEGER NOT NULL DEFAULT 1 CHECK (recurring IN (0, 1)),
  note         TEXT NOT NULL DEFAULT '',
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE character_openings (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL DEFAULT '',
  content      TEXT NOT NULL CHECK (length(trim(content)) > 0),
  sort_order   INTEGER NOT NULL DEFAULT 0,
  source       TEXT NOT NULL DEFAULT 'manual',
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX idx_character_openings_char ON character_openings(character_id, sort_order, created_at);

CREATE TABLE character_examples (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL DEFAULT '',
  content      TEXT NOT NULL CHECK (length(trim(content)) > 0),
  sort_order   INTEGER NOT NULL DEFAULT 0,
  enabled      INTEGER NOT NULL DEFAULT 1,
  source       TEXT NOT NULL DEFAULT 'manual',
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX idx_character_examples_char ON character_examples(character_id, sort_order, created_at);

CREATE TABLE character_states (
  character_id   TEXT PRIMARY KEY REFERENCES characters(id) ON DELETE RESTRICT,
  current_status TEXT NOT NULL DEFAULT '',
  life_line      TEXT NOT NULL DEFAULT '',
  status_updated_at TEXT,
  updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE characters (
  id         TEXT PRIMARY KEY,
  name       TEXT NOT NULL CHECK (length(trim(name)) BETWEEN 1 AND 40),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  age            INTEGER,
  gender         TEXT NOT NULL DEFAULT '女',
  nsfw_enabled   INTEGER NOT NULL DEFAULT 0,
  seed_json      TEXT NOT NULL DEFAULT '{}',
  post_history_instructions TEXT NOT NULL DEFAULT '',
  creator        TEXT NOT NULL DEFAULT '',
  character_version TEXT NOT NULL DEFAULT '',
  tags_json      TEXT NOT NULL DEFAULT '[]',
  creator_notes  TEXT NOT NULL DEFAULT '',
  relation_stage TEXT NOT NULL DEFAULT '初识',
  training_stage TEXT NOT NULL DEFAULT '未服',
  heart_defense_stage TEXT NOT NULL DEFAULT '戒备',
  relation_score REAL NOT NULL DEFAULT 0,
  training_score REAL NOT NULL DEFAULT 0,
  story_days     REAL NOT NULL DEFAULT 0,
  active_days    REAL NOT NULL DEFAULT 0,
  last_active_date TEXT,
  deleting_at    TEXT
);

CREATE TABLE chats (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL DEFAULT '',
  kind         TEXT NOT NULL DEFAULT 'normal',
  theater_style TEXT NOT NULL DEFAULT '',
  theater_stage TEXT NOT NULL DEFAULT '试探',
  theater_status TEXT NOT NULL DEFAULT '',
  ended_at     TEXT,
  state_initialized INTEGER NOT NULL DEFAULT 0,
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE growth_events (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 120),
  detail       TEXT NOT NULL DEFAULT '',
  kind         TEXT NOT NULL DEFAULT 'milestone'
               CHECK (kind IN ('milestone', 'warmth', 'conflict', 'change', 'other')),
  memory_id    TEXT,
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE growth_goals (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  title        TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 120),
  detail       TEXT NOT NULL DEFAULT '',
  status       TEXT NOT NULL DEFAULT 'active'
               CHECK (status IN ('active', 'paused', 'done')),
  progress     INTEGER NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 100),
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE jobs (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  chat_id      TEXT,
  type         TEXT NOT NULL DEFAULT 'memory_extract'
               CHECK (type IN ('memory_extract', 'persona_aggregate')),
  payload_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(payload_json)),
  status       TEXT NOT NULL DEFAULT 'queued'
               CHECK (status IN ('queued', 'running', 'done', 'failed')),
  attempts     INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  available_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  claimed_at   TEXT,
  finished_at  TEXT,
  last_error   TEXT,
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE memories (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  type         TEXT NOT NULL CHECK (type IN ('self', 'cognition', 'experience', 'resonance')),
  kind         TEXT NOT NULL DEFAULT 'memory' CHECK (kind IN ('memory', 'reminder')), -- reminder=用户留给角色的一句话提醒（C9）
  content      TEXT NOT NULL CHECK (length(trim(content)) > 0),
  keywords     TEXT NOT NULL DEFAULT '[]',   -- JSON array<string>，归一化后最多 8 个
  aliases      TEXT NOT NULL DEFAULT '[]',   -- JSON array<string>，归一化后最多 8 个
  evidence     TEXT NOT NULL DEFAULT '',     -- 支持该条目的原话 / 依据
  confidence   REAL NOT NULL DEFAULT 0.5 CHECK (confidence BETWEEN 0 AND 1),
  status       TEXT NOT NULL DEFAULT 'inferred'
               CHECK (status IN ('inferred', 'observed', 'locked', 'deprecated')),
  importance   REAL NOT NULL DEFAULT 0.5 CHECK (importance BETWEEN 0 AND 1),
  source_turns TEXT NOT NULL DEFAULT '[]',   -- JSON array<turn_id>，去重
  supersedes   TEXT REFERENCES memories(id), -- 本条目取代的旧条目
  conflict     TEXT,                         -- 冲突组标识 cfl_<hex>（同组互不覆盖）
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  last_used_at TEXT,
  archived_at  TEXT,                         -- 非空 = 降权归档（不删除，可检索但靠后）
  forgotten_at TEXT,                         -- C9：非空 = 用户主动「让她忘记」，不参与挑选；数据与历史版本保留，可恢复
  strength     REAL NOT NULL DEFAULT 1.0,
  perspective  TEXT NOT NULL DEFAULT 'fact',
  decay_story  REAL NOT NULL DEFAULT 0,
  decay_active REAL NOT NULL DEFAULT 0,
  CHECK (supersedes IS NULL OR supersedes <> id)
);

CREATE VIRTUAL TABLE memories_fts USING fts5(
  content,
  keywords_text,
  aliases_text,
  character_id UNINDEXED,
  tokenize = 'trigram'
);

CREATE TABLE memory_terms (
  term_norm    TEXT NOT NULL,
  memory_id    TEXT NOT NULL REFERENCES memories(id) ON DELETE RESTRICT,
  character_id TEXT NOT NULL,
  term         TEXT NOT NULL,
  kind         TEXT NOT NULL CHECK (kind IN ('keyword', 'alias')),
  PRIMARY KEY (term_norm, memory_id, kind)
) WITHOUT ROWID;

CREATE TABLE memory_versions (
  id            TEXT PRIMARY KEY,
  memory_id     TEXT NOT NULL REFERENCES memories(id) ON DELETE RESTRICT,
  character_id  TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  version       INTEGER NOT NULL CHECK (version >= 1),
  snapshot_json TEXT NOT NULL CHECK (json_valid(snapshot_json)),
  created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  UNIQUE (memory_id, version)
);

CREATE TABLE messages (
  id            TEXT PRIMARY KEY,
  chat_id       TEXT NOT NULL REFERENCES chats(id) ON DELETE RESTRICT,
  character_id  TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  role          TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'system')),
  content       TEXT NOT NULL,
  turn_id       TEXT NOT NULL,
  client_msg_id TEXT,
  created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  supersedes    TEXT,
  version_group TEXT,
  version_no    INTEGER NOT NULL DEFAULT 1, structured_json TEXT, proactive INTEGER NOT NULL DEFAULT 0, proactive_read INTEGER NOT NULL DEFAULT 1,
  UNIQUE (chat_id, client_msg_id)
);

CREATE TABLE open_loops (
          id TEXT PRIMARY KEY,
          character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
          content TEXT NOT NULL,
          due_at TEXT NOT NULL,
          status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','done','expired')),
          dedupe_key TEXT NOT NULL,
          created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
          UNIQUE (character_id, dedupe_key)
        );

CREATE TABLE persona_items (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  profile_id   TEXT NOT NULL REFERENCES persona_profiles(id) ON DELETE RESTRICT,
  field        TEXT NOT NULL CHECK (field IN (
                 'traits', 'values', 'fears', 'habits', 'speech_style',
                 'boundaries', 'relationships', 'goals', 'knowledge_limits')),
  value             TEXT NOT NULL CHECK (length(trim(value)) > 0),
  value_normalized  TEXT NOT NULL CHECK (length(trim(value_normalized)) > 0),
                               -- 应用归一化：trim + 小写 + 折叠连续空白 + 同义词映射
                               -- （server/config/persona_synonyms.json）
  status       TEXT NOT NULL DEFAULT 'inferred'
               CHECK (status IN ('inferred', 'observed', 'locked', 'deprecated')),
  confidence   REAL NOT NULL DEFAULT 0.5 CHECK (confidence BETWEEN 0 AND 1),
  evidence_ids TEXT NOT NULL DEFAULT '[]',   -- JSON array<memory_id>
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  origin       TEXT NOT NULL DEFAULT 'observed',
  UNIQUE (profile_id, field, value_normalized)
);

CREATE TABLE persona_profiles (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  version      INTEGER NOT NULL CHECK (version >= 1),
  profile_json TEXT NOT NULL CHECK (json_valid(profile_json)),
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  UNIQUE (character_id, version)
);

CREATE TABLE persona_verdicts (
  id                TEXT PRIMARY KEY,
  character_id      TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  memory_id         TEXT NOT NULL,
  field             TEXT NOT NULL,
  value_normalized  TEXT NOT NULL,
  reason            TEXT,
  created_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  UNIQUE (character_id, memory_id, field, value_normalized)
);

CREATE TABLE proactive_log (
          id TEXT PRIMARY KEY,
          character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
          chat_id TEXT,
          message_id TEXT,
          trigger TEXT NOT NULL,
          dedupe_key TEXT NOT NULL UNIQUE,
          created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
        );

CREATE TABLE proactive_read_state (
          character_id TEXT PRIMARY KEY REFERENCES characters(id) ON DELETE RESTRICT,
          last_read_at TEXT NOT NULL
        );

CREATE TABLE proactive_settings (
          character_id TEXT PRIMARY KEY REFERENCES characters(id) ON DELETE RESTRICT,
          enabled INTEGER NOT NULL DEFAULT 0,
          frequency TEXT NOT NULL DEFAULT 'normal' CHECK (frequency IN ('low','normal','high')),
          quiet_start TEXT NOT NULL DEFAULT '23:00',
          quiet_end TEXT NOT NULL DEFAULT '08:00',
          paused INTEGER NOT NULL DEFAULT 0,
          updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
        );

CREATE TABLE schema_migrations (
  version    INTEGER PRIMARY KEY,
  name       TEXT NOT NULL,
  applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE training_events (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  chat_id      TEXT,
  turn_id      TEXT,
  message_id   TEXT,
  source       TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('auto', 'manual')),
  kind         TEXT NOT NULL DEFAULT 'instruction',
  target_field TEXT,
  target_value TEXT,
  target_item_id TEXT,
  evidence_memory_ids TEXT NOT NULL DEFAULT '[]',
  intensity    REAL NOT NULL DEFAULT 1.0,
  outcome      TEXT NOT NULL DEFAULT 'pending'
               CHECK (outcome IN ('pending', 'accepted', 'rejected')),
  reason       TEXT,
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  decided_at   TEXT
);

CREATE TABLE turn_traces (
  turn_id      TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  chat_id      TEXT NOT NULL REFERENCES chats(id) ON DELETE RESTRICT,
  layers_json  TEXT NOT NULL CHECK (json_valid(layers_json)),
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE turns (
  id                   TEXT PRIMARY KEY,
  character_id         TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  chat_id              TEXT NOT NULL REFERENCES chats(id) ON DELETE RESTRICT,
  seq                  INTEGER NOT NULL CHECK (seq >= 1),
  user_message_id      TEXT,
  assistant_message_id TEXT,
  status               TEXT NOT NULL DEFAULT 'streaming'
                       CHECK (status IN ('streaming', 'done', 'failed', 'cancelled')),
  extraction_job_id    TEXT,
  model                TEXT,
  training_mode        INTEGER NOT NULL DEFAULT 1 CHECK (training_mode IN (0, 1)),
  prompt_tokens        INTEGER,
  completion_tokens    INTEGER,
  latency_ms           INTEGER,
  error_code           TEXT,
  created_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  completed_at         TEXT,
  UNIQUE (chat_id, seq)
);

CREATE TABLE world_entries (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
  uid          TEXT NOT NULL CHECK (length(trim(uid)) BETWEEN 1 AND 64),
  keys_json    TEXT NOT NULL DEFAULT '[]',
  content      TEXT NOT NULL CHECK (length(trim(content)) > 0),
  constant     INTEGER NOT NULL DEFAULT 0 CHECK (constant IN (0, 1)),
  disabled     INTEGER NOT NULL DEFAULT 0 CHECK (disabled IN (0, 1)),
  position     INTEGER NOT NULL DEFAULT 100 CHECK (position BETWEEN -100000 AND 100000),
  scan_depth   INTEGER NOT NULL DEFAULT 4 CHECK (scan_depth BETWEEN 1 AND 50),
  comment      TEXT NOT NULL DEFAULT '',
  raw_json     TEXT,
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  keysecondary_json TEXT NOT NULL DEFAULT '[]',
  selective         INTEGER NOT NULL DEFAULT 0 CHECK (selective IN (0, 1)),
  selective_logic   INTEGER NOT NULL DEFAULT 0 CHECK (selective_logic BETWEEN 0 AND 3),
  probability       INTEGER NOT NULL DEFAULT 100 CHECK (probability BETWEEN 0 AND 100),
  insert_depth      INTEGER NOT NULL DEFAULT 4 CHECK (insert_depth BETWEEN 0 AND 100),
  insert_position   INTEGER NOT NULL DEFAULT 0 CHECK (insert_position BETWEEN 0 AND 7),
  insert_role       TEXT NOT NULL DEFAULT 'system' CHECK (insert_role IN ('system', 'user', 'assistant')),
  group_name        TEXT NOT NULL DEFAULT '',
  group_weight      INTEGER NOT NULL DEFAULT 100 CHECK (group_weight BETWEEN 1 AND 10000),
  UNIQUE (character_id, uid)
);

CREATE INDEX idx_chapter_summaries_char
  ON chapter_summaries(character_id, updated_at DESC);

CREATE INDEX idx_character_album_char
  ON character_album(character_id, created_at DESC);

CREATE INDEX idx_character_conflicts_char
  ON character_conflicts(character_id, status, created_at DESC);

CREATE INDEX idx_character_diaries_char
  ON character_diaries(character_id, updated_at DESC);

CREATE INDEX idx_character_invitations_char
  ON character_invitations(character_id, status, due_at);

CREATE INDEX idx_character_milestones_char
  ON character_milestones(character_id);

CREATE INDEX idx_chats_character ON chats(character_id, updated_at DESC);

CREATE INDEX idx_growth_events_char
  ON growth_events(character_id, created_at DESC);

CREATE INDEX idx_growth_goals_char
  ON growth_goals(character_id, status, updated_at DESC);

CREATE INDEX idx_jobs_char ON jobs(character_id, created_at DESC);

CREATE INDEX idx_jobs_claim ON jobs(status, available_at);

CREATE INDEX idx_jobs_coalesce ON jobs(chat_id, type, status, created_at DESC);

CREATE INDEX idx_memories_char_status ON memories(character_id, status, type);

CREATE INDEX idx_memories_conflict ON memories(conflict);

CREATE INDEX idx_memories_supersedes ON memories(supersedes);

CREATE INDEX idx_memories_used ON memories(character_id, last_used_at);

CREATE INDEX idx_memory_terms_char ON memory_terms(character_id, term_norm);

CREATE INDEX idx_memory_terms_memory ON memory_terms(memory_id);

CREATE INDEX idx_memory_versions_char ON memory_versions(character_id, created_at DESC);

CREATE INDEX idx_messages_char ON messages(character_id, created_at DESC);

CREATE INDEX idx_messages_chat_created ON messages(chat_id, created_at, id);

CREATE INDEX idx_messages_chat_turn ON messages(chat_id, turn_id);

CREATE INDEX idx_open_loops_due ON open_loops(character_id, status, due_at);

CREATE INDEX idx_persona_items_char ON persona_items(character_id, field);

CREATE INDEX idx_persona_items_norm
  ON persona_items(character_id, field, value_normalized);

CREATE INDEX idx_persona_items_profile ON persona_items(profile_id, field);

CREATE INDEX idx_persona_verdicts_char
  ON persona_verdicts(character_id, field, value_normalized);

CREATE INDEX idx_proactive_log_char ON proactive_log(character_id, created_at DESC);

CREATE INDEX idx_training_events_char
  ON training_events(character_id, created_at DESC);

CREATE INDEX idx_turns_chat ON turns(chat_id, seq DESC);

CREATE INDEX idx_turns_extract ON turns(chat_id, status, extraction_job_id);

CREATE INDEX idx_world_entries_stack
  ON world_entries(character_id, constant, position, uid);

CREATE TRIGGER memories_archive_guard
BEFORE UPDATE OF archived_at ON memories
BEGIN
  SELECT CASE
    WHEN NEW.archived_at IS NOT NULL AND OLD.archived_at IS NULL AND NEW.status = 'locked'
    THEN RAISE(ABORT, 'locked memories must never be archived')
  END;
  SELECT CASE
    WHEN NEW.archived_at IS NOT NULL AND OLD.archived_at IS NULL AND NEW.type = 'self'
    THEN RAISE(ABORT, 'self memories must never be archived')
  END;
  SELECT CASE
    WHEN NEW.archived_at IS NOT NULL AND OLD.archived_at IS NULL AND NEW.status = 'observed'
     AND (SELECT COUNT(DISTINCT j.value) FROM json_each(NEW.source_turns) j
          WHERE j.type = 'text') >= 3
    THEN RAISE(ABORT, 'observed memory with >= 3 evidences is exempt from archive')
  END;
END;

CREATE TRIGGER memories_core_immutable
BEFORE UPDATE OF id, character_id, type, content, supersedes, created_at ON memories
BEGIN
  SELECT RAISE(ABORT, 'core fields of memories are immutable; append a new memory with supersedes instead');
END;

CREATE TRIGGER memories_fts_ai
AFTER INSERT ON memories
BEGIN
  INSERT INTO memories_fts (rowid, content, keywords_text, aliases_text, character_id)
  VALUES (
    NEW.rowid,
    NEW.content,
    (SELECT COALESCE(group_concat(j.value, ' '), '') FROM json_each(NEW.keywords) j),
    (SELECT COALESCE(group_concat(j.value, ' '), '') FROM json_each(NEW.aliases) j),
    NEW.character_id
  );
END;

CREATE TRIGGER memories_fts_au
AFTER UPDATE OF keywords, aliases ON memories
BEGIN
  UPDATE memories_fts SET
    keywords_text = (SELECT COALESCE(group_concat(j.value, ' '), '') FROM json_each(NEW.keywords) j),
    aliases_text  = (SELECT COALESCE(group_concat(j.value, ' '), '') FROM json_each(NEW.aliases) j)
  WHERE rowid = NEW.rowid;
END;

CREATE TRIGGER memories_no_delete
BEFORE DELETE ON memories
WHEN (SELECT deleting_at FROM characters WHERE id = OLD.character_id) IS NULL
BEGIN
  SELECT RAISE(ABORT, 'memories are append-only: physical DELETE is forbidden');
END;

CREATE TRIGGER memories_observed_confidence_guard
BEFORE UPDATE OF confidence ON memories
BEGIN
  SELECT CASE
    WHEN OLD.status = 'observed' AND NEW.status = 'observed' AND NEW.confidence < 0.8
    THEN RAISE(ABORT, 'observed memory confidence floor is 0.8')
  END;
END;

CREATE TRIGGER memories_status_guard
BEFORE UPDATE OF status ON memories
BEGIN
  SELECT CASE
    WHEN OLD.status = 'deprecated' AND NEW.status <> 'deprecated'
    THEN RAISE(ABORT, 'deprecated memory is terminal')
  END;
  SELECT CASE
    WHEN NEW.status = 'inferred' AND OLD.status <> 'inferred'
    THEN RAISE(ABORT, 'memory status never downgrades')
  END;
  SELECT CASE
    WHEN NEW.status = 'observed'
     AND ((SELECT COUNT(DISTINCT j.value) FROM json_each(NEW.source_turns) j
           WHERE j.type = 'text') < 2 OR NEW.confidence < 0.8)
    THEN RAISE(ABORT, 'observed memory requires >= 2 distinct source turns and confidence >= 0.8')
  END;
END;

CREATE TRIGGER memories_terms_ai
AFTER INSERT ON memories
BEGIN
  INSERT OR IGNORE INTO memory_terms (term_norm, memory_id, character_id, term, kind)
  SELECT lower(trim(j.value)), NEW.id, NEW.character_id, trim(j.value), 'keyword'
  FROM json_each(NEW.keywords) j
  WHERE j.type = 'text' AND length(trim(j.value)) > 0;

  INSERT OR IGNORE INTO memory_terms (term_norm, memory_id, character_id, term, kind)
  SELECT lower(trim(j.value)), NEW.id, NEW.character_id, trim(j.value), 'alias'
  FROM json_each(NEW.aliases) j
  WHERE j.type = 'text' AND length(trim(j.value)) > 0;
END;

CREATE TRIGGER memories_terms_au
AFTER UPDATE OF keywords, aliases ON memories
BEGIN
  DELETE FROM memory_terms WHERE memory_id = NEW.id;

  INSERT OR IGNORE INTO memory_terms (term_norm, memory_id, character_id, term, kind)
  SELECT lower(trim(j.value)), NEW.id, NEW.character_id, trim(j.value), 'keyword'
  FROM json_each(NEW.keywords) j
  WHERE j.type = 'text' AND length(trim(j.value)) > 0;

  INSERT OR IGNORE INTO memory_terms (term_norm, memory_id, character_id, term, kind)
  SELECT lower(trim(j.value)), NEW.id, NEW.character_id, trim(j.value), 'alias'
  FROM json_each(NEW.aliases) j
  WHERE j.type = 'text' AND length(trim(j.value)) > 0;
END;

CREATE TRIGGER memories_validate_bi
BEFORE INSERT ON memories
BEGIN
  SELECT CASE
    WHEN json_valid(NEW.keywords) = 0 OR json_type(NEW.keywords) <> 'array'
    THEN RAISE(ABORT, 'memories.keywords must be a JSON array')
  END;
  SELECT CASE
    WHEN (SELECT COUNT(*) FROM json_each(NEW.keywords)) > 8
    THEN RAISE(ABORT, 'memories.keywords exceeds 8 items')
  END;
  SELECT CASE
    WHEN EXISTS (
      SELECT 1 FROM json_each(NEW.keywords)
      WHERE type <> 'text' OR length(trim(value)) = 0
    )
    THEN RAISE(ABORT, 'memories.keywords items must be non-empty strings')
  END;
  SELECT CASE
    WHEN json_valid(NEW.aliases) = 0 OR json_type(NEW.aliases) <> 'array'
    THEN RAISE(ABORT, 'memories.aliases must be a JSON array')
  END;
  SELECT CASE
    WHEN (SELECT COUNT(*) FROM json_each(NEW.aliases)) > 8
    THEN RAISE(ABORT, 'memories.aliases exceeds 8 items')
  END;
  SELECT CASE
    WHEN EXISTS (
      SELECT 1 FROM json_each(NEW.aliases)
      WHERE type <> 'text' OR length(trim(value)) = 0
    )
    THEN RAISE(ABORT, 'memories.aliases items must be non-empty strings')
  END;
  SELECT CASE
    WHEN json_valid(NEW.source_turns) = 0 OR json_type(NEW.source_turns) <> 'array'
    THEN RAISE(ABORT, 'memories.source_turns must be a JSON array')
  END;
  SELECT CASE
    WHEN EXISTS (
      SELECT 1 FROM json_each(NEW.source_turns)
      WHERE type <> 'text' OR length(trim(value)) = 0
    )
    THEN RAISE(ABORT, 'memories.source_turns items must be non-empty strings')
  END;
  SELECT CASE
    WHEN NEW.status = 'observed'
     AND ((SELECT COUNT(DISTINCT j.value) FROM json_each(NEW.source_turns) j
           WHERE j.type = 'text') < 2 OR NEW.confidence < 0.8)
    THEN RAISE(ABORT, 'observed memory requires >= 2 distinct source turns and confidence >= 0.8')
  END;
  SELECT CASE
    WHEN NEW.status = 'deprecated'
    THEN RAISE(ABORT, 'new memories cannot be inserted as deprecated')
  END;
  SELECT CASE
    WHEN NEW.archived_at IS NOT NULL
    THEN RAISE(ABORT, 'new memories cannot be inserted as archived')
  END;
  SELECT CASE
    WHEN NEW.supersedes IS NOT NULL
     AND NOT EXISTS (
       SELECT 1 FROM memories p
       WHERE p.id = NEW.supersedes AND p.character_id = NEW.character_id
     )
    THEN RAISE(ABORT, 'supersedes must reference a memory of the same character')
  END;
END;

CREATE TRIGGER memories_validate_bu
BEFORE UPDATE OF keywords, aliases, source_turns ON memories
BEGIN
  SELECT CASE
    WHEN json_valid(NEW.keywords) = 0 OR json_type(NEW.keywords) <> 'array'
    THEN RAISE(ABORT, 'memories.keywords must be a JSON array')
  END;
  SELECT CASE
    WHEN (SELECT COUNT(*) FROM json_each(NEW.keywords)) > 8
    THEN RAISE(ABORT, 'memories.keywords exceeds 8 items')
  END;
  SELECT CASE
    WHEN EXISTS (
      SELECT 1 FROM json_each(NEW.keywords)
      WHERE type <> 'text' OR length(trim(value)) = 0
    )
    THEN RAISE(ABORT, 'memories.keywords items must be non-empty strings')
  END;
  SELECT CASE
    WHEN json_valid(NEW.aliases) = 0 OR json_type(NEW.aliases) <> 'array'
    THEN RAISE(ABORT, 'memories.aliases must be a JSON array')
  END;
  SELECT CASE
    WHEN (SELECT COUNT(*) FROM json_each(NEW.aliases)) > 8
    THEN RAISE(ABORT, 'memories.aliases exceeds 8 items')
  END;
  SELECT CASE
    WHEN EXISTS (
      SELECT 1 FROM json_each(NEW.aliases)
      WHERE type <> 'text' OR length(trim(value)) = 0
    )
    THEN RAISE(ABORT, 'memories.aliases items must be non-empty strings')
  END;
  SELECT CASE
    WHEN json_valid(NEW.source_turns) = 0 OR json_type(NEW.source_turns) <> 'array'
    THEN RAISE(ABORT, 'memories.source_turns must be a JSON array')
  END;
  SELECT CASE
    WHEN EXISTS (
      SELECT 1 FROM json_each(NEW.source_turns)
      WHERE type <> 'text' OR length(trim(value)) = 0
    )
    THEN RAISE(ABORT, 'memories.source_turns items must be non-empty strings')
  END;
  SELECT CASE
    WHEN NEW.status = 'observed'
     AND ((SELECT COUNT(DISTINCT j.value) FROM json_each(NEW.source_turns) j
           WHERE j.type = 'text') < 2 OR NEW.confidence < 0.8)
    THEN RAISE(ABORT, 'observed memory requires >= 2 distinct source turns and confidence >= 0.8')
  END;
END;

CREATE TRIGGER memory_versions_no_delete
BEFORE DELETE ON memory_versions
WHEN (SELECT deleting_at FROM characters WHERE id = OLD.character_id) IS NULL
BEGIN
  SELECT RAISE(ABORT, 'memory_versions are append-only: DELETE is forbidden');
END;

CREATE TRIGGER memory_versions_no_update
BEFORE UPDATE ON memory_versions
BEGIN
  SELECT RAISE(ABORT, 'memory_versions are append-only: UPDATE is forbidden');
END;

CREATE TRIGGER messages_no_delete
BEFORE DELETE ON messages
WHEN (SELECT deleting_at FROM characters WHERE id = OLD.character_id) IS NULL
BEGIN
  SELECT RAISE(ABORT, 'messages are append-only: DELETE is forbidden');
END;

CREATE TRIGGER messages_no_update
BEFORE UPDATE ON messages
BEGIN
  SELECT RAISE(ABORT, 'messages are append-only: UPDATE is forbidden');
END;

CREATE TRIGGER persona_items_no_delete
BEFORE DELETE ON persona_items
WHEN (SELECT deleting_at FROM characters WHERE id = OLD.character_id) IS NULL
BEGIN
  SELECT RAISE(ABORT, 'persona_items are append-only: DELETE is forbidden');
END;

CREATE TRIGGER persona_items_no_update
BEFORE UPDATE ON persona_items
BEGIN
  SELECT RAISE(ABORT, 'persona_items are append-only: UPDATE is forbidden');
END;

CREATE TRIGGER persona_items_validate_bi
BEFORE INSERT ON persona_items
BEGIN
  SELECT CASE
    WHEN json_valid(NEW.evidence_ids) = 0 OR json_type(NEW.evidence_ids) <> 'array'
    THEN RAISE(ABORT, 'persona_items.evidence_ids must be a JSON array')
  END;
  SELECT CASE
    WHEN EXISTS (
      SELECT 1 FROM json_each(NEW.evidence_ids)
      WHERE type <> 'text' OR length(trim(value)) = 0
    )
    THEN RAISE(ABORT, 'persona_items.evidence_ids items must be non-empty strings')
  END;
END;

CREATE TRIGGER persona_profiles_no_delete
BEFORE DELETE ON persona_profiles
WHEN (SELECT deleting_at FROM characters WHERE id = OLD.character_id) IS NULL
BEGIN
  SELECT RAISE(ABORT, 'persona_profiles are append-only: DELETE is forbidden');
END;

CREATE TRIGGER persona_profiles_no_update
BEFORE UPDATE ON persona_profiles
BEGIN
  SELECT RAISE(ABORT, 'persona_profiles are append-only: UPDATE is forbidden');
END;

CREATE TRIGGER world_entries_validate_bi
BEFORE INSERT ON world_entries
BEGIN
  SELECT CASE
    WHEN json_valid(NEW.keys_json) = 0 OR json_type(NEW.keys_json) <> 'array'
    THEN RAISE(ABORT, 'world_entries.keys_json must be a JSON array')
  END;
  SELECT CASE
    WHEN (SELECT COUNT(*) FROM json_each(NEW.keys_json)) > 16
    THEN RAISE(ABORT, 'world_entries.keys_json exceeds 16 items')
  END;
  SELECT CASE
    WHEN EXISTS (
      SELECT 1 FROM json_each(NEW.keys_json)
      WHERE type <> 'text' OR length(trim(value)) = 0
    )
    THEN RAISE(ABORT, 'world_entries.keys_json items must be non-empty strings')
  END;
  SELECT CASE
    WHEN NEW.constant = 0 AND json_array_length(NEW.keys_json) = 0
    THEN RAISE(ABORT, 'green world entry (constant=0) requires at least one key')
  END;
END;

CREATE TRIGGER world_entries_validate_bu
BEFORE UPDATE ON world_entries
BEGIN
  SELECT CASE
    WHEN json_valid(NEW.keys_json) = 0 OR json_type(NEW.keys_json) <> 'array'
    THEN RAISE(ABORT, 'world_entries.keys_json must be a JSON array')
  END;
  SELECT CASE
    WHEN (SELECT COUNT(*) FROM json_each(NEW.keys_json)) > 16
    THEN RAISE(ABORT, 'world_entries.keys_json exceeds 16 items')
  END;
  SELECT CASE
    WHEN EXISTS (
      SELECT 1 FROM json_each(NEW.keys_json)
      WHERE type <> 'text' OR length(trim(value)) = 0
    )
    THEN RAISE(ABORT, 'world_entries.keys_json items must be non-empty strings')
  END;
  SELECT CASE
    WHEN NEW.constant = 0 AND json_array_length(NEW.keys_json) = 0
    THEN RAISE(ABORT, 'green world entry (constant=0) requires at least one key')
  END;
END;

CREATE VIEW v_memories_active AS
SELECT *
FROM memories
WHERE status <> 'deprecated' AND archived_at IS NULL AND forgotten_at IS NULL AND kind = 'memory';

CREATE VIEW v_memories_retrievable AS
SELECT *
FROM memories
WHERE status <> 'deprecated' AND forgotten_at IS NULL AND kind = 'memory';


CREATE TABLE IF NOT EXISTS state_defs (
  id           TEXT PRIMARY KEY,
  character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
  chat_id      TEXT,
  name         TEXT NOT NULL,
  label        TEXT NOT NULL DEFAULT '',
  kind         TEXT NOT NULL DEFAULT 'string',
  options_json TEXT NOT NULL DEFAULT '[]',
  min_value    REAL,
  max_value    REAL,
  initial_json TEXT NOT NULL DEFAULT 'null',
  allow_remove INTEGER NOT NULL DEFAULT 0,
  enabled      INTEGER NOT NULL DEFAULT 1,
  sort_order   INTEGER NOT NULL DEFAULT 0,
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_state_defs_scope ON state_defs(character_id, COALESCE(chat_id,''), name);
CREATE TABLE IF NOT EXISTS state_changes (
  id                  TEXT PRIMARY KEY,
  character_id        TEXT NOT NULL,
  chat_id             TEXT NOT NULL,
  turn_id             TEXT,
  assistant_message_id TEXT,
  version_group       TEXT,
  version_no          INTEGER NOT NULL DEFAULT 1,
  op                  TEXT NOT NULL CHECK (op IN ('set','add','remove')),
  name                TEXT NOT NULL,
  payload_json        TEXT NOT NULL,
  created_at          TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_state_changes_chat ON state_changes(chat_id, created_at, id);
CREATE TABLE IF NOT EXISTS state_values (
  chat_id         TEXT NOT NULL,
  name            TEXT NOT NULL,
  value_json      TEXT NOT NULL,
  updated_turn_id TEXT,
  updated_at      TEXT NOT NULL,
  PRIMARY KEY (chat_id, name)
);

-- E4：数据库结构版本（init_db 据此识别旧库并做兼容升级）
PRAGMA user_version = 1;
