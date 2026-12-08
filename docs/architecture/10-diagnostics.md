# Диагностика и автоисправления

Модуль `crates/core/src/diagnostics`. Проверки только читают (исключение: пробный файл для проверки прав записи, удаляется сразу). Каждая находка имеет стабильный `code`, параметры и, где это безопасно, предложение исправления. Тексты в UI: `diag.<code>.title|explain|action` на RU/EN.

| Проверка | Что смотрит | Коды |
|---|---|---|
| `app_dirs` | запись в папки серверов, бэкапов, логов, временных файлов, настроек | `dir_not_writable` |
| `disk_space` | свободное место (< 1 ГиБ предупреждение, < 200 МиБ ошибка) | `disk_low`, `disk_critical` |
| `ram` | RAM против `requirements` адаптера | `ram_below_min`, `ram_below_recommended` |
| `instance` | папка сервера и `instance.json` | `server_root_missing`, `instance_unreadable` |
| `files` | обязательные файлы/папки адаптера | `required_missing` (+ создать папку) |
| `permissions` | запись в папку сервера, read-only файлы, Program Files | `dir_not_writable`, `readonly_files` (+ снять атрибут), `protected_location` |
| `ports` | порт занят / совпадает с другим сервером UGSM (пропускается у запущенного) | `port_busy` (+ сменить порт на свободный), `port_conflict_server` |
| `java` | установленные Java (runtimes, JAVA_HOME, PATH) против требования адаптера | `java_missing`, `java_mismatch` |
| `adapter` | игровые проверки `DiagnosticsProvider::extra_checks` | коды адаптера |

Адаптер описывает игру через `DiagnosticsProvider` (порты и где они настраиваются, обязательные пути, Java, свои проверки).

## Исправления

1. UI присылает только id находки; ядро заново запускает проверки и берёт исправление из свежего отчёта.
2. Если исправление меняет файлы сервера, сначала делается бэкап (`ensure_before_change(…, "fix")`).
3. Перед изменением в журнал (`<server>/.ugsm/fixes/<id>/` или `%APPDATA%\UGSM\fixes`) пишется копия затронутых файлов и атрибутов. Ошибка на любом шаге → автоматический откат.
4. Любое применённое исправление можно отменить из истории.

Виды: `create_directory`, `clear_read_only`, `edit_key_value` (`key=value`, сохраняет комментарии, CRLF, BOM; если значение уже изменилось — `fix_stale`).
