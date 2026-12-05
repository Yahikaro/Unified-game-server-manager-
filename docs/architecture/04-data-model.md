# Модель данных и хранение

## Где что хранится

1. **`%APPDATA%\UGSM\settings.json`** — настройки приложения (язык, тема, поведение, каталоги). Человекочитаемый, со `schema_version`. Пишется атомарно (временный файл + `ReplaceFileW`/rename).
2. **`%APPDATA%\UGSM\ugsm.db`** — SQLite (WAL): индекс серверов, история задач, история установок модов, коллекции, расписания и журнал бэкапов. Миграции — нумерованные SQL-файлы, применяются при старте в транзакции.
3. **`<папка сервера>\.ugsm\instance.json`** — манифест экземпляра рядом с данными сервера. Делает сервер **переносимым**: если БД потеряна или папку перенесли, сервер можно «импортировать» обратно. БД — это кэш/индекс, источник истины о конфигурации экземпляра — манифест.

## Сущности

```
Game (из адаптера, не хранится)
 └─ ServerInstance ───────────────┐
     ├─ InstanceConfig            │
     ├─ ModSet (установленные)    │
     ├─ BackupTarget[]            │
     └─ Job[] (история)           │
Profile (шаблон) ─── применяется к ┘
ModCollection ─── применяется к ModSet
```

### ServerInstance (`instance.json`)

```jsonc
{
  "schema_version": 1,
  "id": "01JEXAMPLE7Q...",              // ULID
  "game_id": "minecraft-java",
  "name": "Выживание с друзьями",
  "created_at": "2026-12-05T10:00:00Z",
  "paths": {
    "install": ".",                      // относительно папки сервера
    "data": "world-data"                 // мир/сохранения (если отличается)
  },
  "version": { "game": "1.21.4", "loader": { "kind": "fabric", "version": "0.16.9" } },
  "runtime": { "kind": "java", "major": 21 },   // ссылка на общий runtime, не копия
  "config": {
    "basic":    { "max_players": 10, "port": 25565, "memory_mb": 4096 },
    "advanced": { "extra_args": [], "env": {}, "priority": "normal", "affinity": null }
  },
  "autostart": false,
  "notes": ""
}
```

### Общие и персональные файлы (ТЗ §11)

| Общее (один раз на машину) | Персональное (на сервер) |
|---|---|
| Java runtime каждой major-версии | Мир, сохранения |
| SteamCMD | Конфиги |
| Кэш загрузок (jar, архивы модов) по SHA-256 | Установленные моды |
| Установка Steam-сервера одной версии* | Логи сервера |

\* Для Steam-игр установка сервера весит гигабайты. Клонирование сервера по умолчанию копирует только данные и конфиги, а файлы игры — **через жёсткие ссылки (hardlink)** на NTFS, если тома совпадают (fallback — копия). Это даёт экономию места без общих изменяемых файлов: при обновлении SteamCMD перезаписывает файл (новый inode), и «соседний» сервер не меняется. Риск зафиксирован в 07-backups/рисках, проверяется тестом.

### Profile (шаблон сервера)

Экспортируемый файл `*.ugsm-profile.json`: игра, версия, загрузчик, конфиг (basic+advanced), список модов с версиями и хэшами, дополнительные конфиг-файлы (inline, только текстовые и до 1 МБ). Без мира. Применение профиля = мастер создания сервера с предзаполненными шагами.

### ModCollection

```jsonc
{
  "format": "ugsm-collection", "format_version": 1,
  "game_id": "minecraft-java",
  "constraints": { "game_version": "1.21.4", "loader": "fabric" },
  "mods": [
    { "source": "modrinth", "project": "P7dR8mSH", "version": "abc123",
      "file_sha512": "…", "side": "both", "required": true }
  ],
  "load_order": null
}
```

## Таблицы SQLite (первая версия)

| Таблица | Назначение |
|---|---|
| `servers(id, game_id, name, root_path, created_at, last_seen_status)` | Индекс экземпляров |
| `jobs(id, server_id, kind, state, started_at, finished_at, error_code, log_path)` | Задачи и их история |
| `mod_history(id, server_id, action, mod_ref, from_ver, to_ver, at, job_id)` | История установки модов |
| `collections(id, game_id, name, body_json, updated_at)` | Коллекции |
| `backup_targets(id, server_id, kind, schedule, include_json)` | Цели бэкапа |
| `backups(id, target_id, slot, path, created_at, size, sha256, verified_at, state)` | Слоты `primary`/`intermediate` |
| `runtime_state(server_id, pid, pid_start_time, job_name)` | Для повторного подключения к работающим серверам после перезапуска приложения |

## Настройки приложения (`settings.json`)

```jsonc
{
  "schema_version": 1,
  "language": "ru",                       // "ru" | "en"
  "appearance": { "theme": "dark", "reduce_motion": false, "transparency": true },
  "behavior": {
    "start_with_windows": false, "start_minimized": false,
    "close_to_tray": true, "notifications": true,
    "on_exit_with_running_servers": "ask",  // "ask" | "stop" | "keep"
    "confirm_destructive": true
  },
  "storage": { "servers_dir": null, "backups_dir": null, "logs_dir": null, "temp_dir": null },
  "maintenance": { "log_retention_per_topic": 2, "check_updates": "notify", "cache_max_gb": 5 }
}
```

Неизвестные поля сохраняются (forward compatibility), отсутствующие — берутся по умолчанию.
