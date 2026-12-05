# Адаптер Project Zomboid

Статус: **адаптер подключён к ядру** (крейт `crates/game-project-zomboid`, `ProjectZomboid: GameAdapter`, регистрируется в `src-tauri/src/state.rs`). Возможности, для которых в ядре ещё нет трейтов (RCON, игроки, моды, диагностика, версии), реализованы в крейте и ждут трейтов Фазы 3–4.

Проверено на реальной установке Build **42.22.2** (Windows, ~250 Workshop-предметов, ~330 модов, ZombieBuddy): чтение/запись конфигов без потерь, парсинг `ProjectZomboidServer.bat`, `appworkshop_108600.acf`, `mod.info` формата B42. Все проверки на реальных файлах — **только чтение копий**, файлы пользователя в репозиторий не попадают (тест `tests/real_install.rs` запускается локально через переменные окружения).

## Что такое сервер PZ

| | |
|---|---|
| Steam app id сервера | **380870** (SteamCMD, `login anonymous`) |
| Steam app id игры (Workshop) | 108600 |
| Ветки | `public` (стабильная, Build 42), `legacy41`; остальные (pre-release) читаются из `app_info_print` во время работы, не захардкожены |
| Запуск | `jre64\bin\java.exe … zombie.network.GameServer -servername <имя> -cachedir=<папка данных>` |
| Порты | UDP `DefaultPort` (16261) и `UDPPort` (16262); TCP `RCONPort` (27015), только если задан `RCONPassword` |
| Остановка | `quit` в stdin (сохраняет мир и выходит) |
| Консоль | stdin принимает админ-команды без `/` (`save`, `players`, `servermsg "…"`, `kickuser`, `banuser`, …) |
| RCON | Source RCON, выключен при пустом `RCONPassword` |

### Две папки

- **Папка установки** (SteamCMD): `jre64`, `projectzomboid.jar`, `ProjectZomboidServer.bat`, Workshop-загрузки в `steamapps/workshop/content/108600`.
- **Папка данных** («Zomboid»): `Server/<имя>.ini`, `<имя>_SandboxVars.lua`, `<имя>_spawnregions.lua`, `<имя>_spawnpoints.lua`, `Saves/Multiplayer/<имя>/`, `db/<имя>.db` (аккаунты/вайтлист/баны), `Logs/`, `server-console.txt`, `backups/`.

По умолчанию игра кладёт данные в `%USERPROFILE%\Zomboid` — туда же, где живут настройки и сохранения самого игрока. **UGSM всегда запускает свои серверы с `-cachedir=<папка данных сервера>`**, поэтому управляемые серверы не трогают папку Zomboid пользователя и не мешают друг другу. Импорт существующего сервера из `%USERPROFILE%\Zomboid` — отдельный сценарий (копирование, не перенос), см. «Открытые вопросы».

## Возможности (capabilities)

| Возможность | Как реализовано | Модуль |
|---|---|---|
| INSTALL / UPDATE | SteamCMD `+force_install_dir … +login anonymous +app_update 380870 [-beta X] validate`; прогресс и ошибки из вывода | `steamcmd` |
| VERSIONS | ветки Steam из `app_info_print 380870`; текущая ветка/билд из `appmanifest_380870.acf`; версия игры из `version.txt` / строки `version=` в логе | `steamcmd`, `vdf`, `version` |
| LIFECYCLE | прямой запуск Java (без `.bat`: там `PAUSE` и лишний `cmd.exe`); JVM-флаги берутся **из установленного `ProjectZomboidServer.bat`** (или `ProjectZomboid64.json` на Linux), заменяется только память; запасной шаблон = флаги 42.22 | `launch` |
| GRACEFUL_STOP | `StdinCommand("quit")`, таймаут 180 с (большие миры с модами сохраняются долго); после таймаута ядро только предлагает «Завершить принудительно» | `launch` |
| CONSOLE_INPUT | stdin; `servermsg` с экранированием кавычек | `launch` |
| RCON | Source RCON клиент (TCP, таймауты, проверка пароля) | `rcon` |
| PLAYERS | команда `players` (stdin или RCON) + события входа/выхода из лога | `output` |
| CONFIG | `<имя>.ini` — редактор без потерь (комментарии на языке интерфейса игры, CRLF, BOM, порядок строк сохраняются байт-в-байт); `SandboxVars.lua` — редактор значений по пути `ZombieLore.Speed`, тоже байт-в-байт; Basic/Advanced схема + «сырой» редактор для остальных ~115 ключей | `ini`, `sandbox`, `schema` |
| MODS + LOAD_ORDER | `WorkshopItems=`, `Mods=` (порядок = порядок загрузки), `Map=`; сканирование `mod.info`; зависимости, порядок, конфликты, карты; авто-сортировка | `mods` |
| SAFE_SAVE | `save` → ждать строку `Saving finish`/`SaveAll took` → копия → сверка снимка размеров/mtime → до 3 попыток | `backup`, `output` |
| DIAGNOSTICS | файлы установки, пути с не-ASCII, права, ini (дубликаты, неверные значения), порты (заняты/конфликт с другими серверами UGSM), память, моды, разбор падения прошлого запуска | `diagnostics` |
| LOG_PARSING | версия, готовность, сохранение, вход/выход игроков, Workshop, занятый порт, OutOfMemory, ошибки | `output` |
| Авто-настройка | рекомендация `-Xmx` по игрокам, числу модов, свободной/общей памяти, запущенному на том же ПК клиенту и другим серверам; с объяснением каждого шага | `recommend` |

## Моды (главное)

### Как это устроено в PZ

1. `WorkshopItems=` — числовые id предметов Workshop. **Сервер сам скачивает их при запуске**, клиенты при подключении получают их через Steam автоматически.
2. `Mods=` — Mod ID внутри этих предметов. Один предмет может содержать несколько модов (`mods/<Папка>/`), включаются по отдельности. Порядок списка = порядок загрузки.
3. `Map=` — папки карт через `;`, ванильная `Muldraugh, KY` — последней. Карту нельзя добавить в уже созданный мир (ограничение игры).
4. Структура B42: `content/108600/<wid>/mods/<Папка>/{common,42,42.x}/mod.info`. Игра берёт папку старшей версии, не новее себя. B41: `mod.info` прямо в `mods/<Папка>/`.
5. `mod.info`: `id`, `name`, `require=\A,\B`, `loadModAfter=`, `loadModBefore=`, `incompatible=`, `pzversion=`/`versionMin=`, `javaJarFile=`.

### Формат `Mods=` и обратная косая черта

Ранние мультиплеерные сборки B42 (до ~42.18) требовали `Mods=\A;\B`. В актуальной B42 (проверено на 42.22.2) и в B41 — без `\`. Адаптер **читает оба варианта**, а пишет в стиле, который уже есть в файле; если список пуст — по версии игры (`<42.19` → с `\`). Mod ID могут содержать пробелы (`Authentic Z - Current`), это поддерживается.

### Сторона мода (server / client / both)

В мультиплеере PZ **каждый включённый мод нужен и клиенту** (проверка Lua-контрольных сумм, ассеты), поэтому все моды — `Both`. Различие в доставке:

| Случай | `client_delivery` | Что видит пользователь |
|---|---|---|
| Workshop-мод | `Automatic` | Steam сам скачает игроку при подключении |
| Java-мод (`javaJarFile=`, нужен ZombieBuddy) | `Manual` | Каждый игрок должен вручную поставить Java-загрузчик |
| Локальный мод (не Workshop) | `Manual` | Каждый игрок должен поставить мод сам |

### Проверки модов

| Код | Важность | Смысл |
|---|---|---|
| `mod_not_found` | ошибка | Mod ID включён, но ни один скачанный предмет его не содержит |
| `item_not_listed` | ошибка | Мод из предмета, которого нет в `WorkshopItems=` → клиенты его не получат (автоисправление: добавить предмет) |
| `missing_dependency` | ошибка | Не включён мод из `require=` |
| `incompatible` | ошибка | Включены несовместимые моды |
| `load_order` | предупреждение | Зависимость/`loadModAfter` грузится позже (автоисправление: стабильная топологическая сортировка; цикл → ошибка) |
| `needs_newer_game` | предупреждение | `pzversion` мода новее сервера |
| `ambiguous_mod_id` | предупреждение | Один Mod ID в нескольких предметах |
| `map_not_listed` / `unknown_map` / `vanilla_map_not_last` | предупреждение | Проблемы `Map=` |
| `item_not_downloaded` | инфо | Предмет ещё не скачан — сервер скачает при запуске; проверка Mod ID откладывается |
| `item_unused` | инфо | Предмет в списке, но ни один его мод не включён (лишняя загрузка для каждого игрока) |
| `java_mod_client_manual` / `local_mod_client_manual` | инфо | Игрокам нужна ручная установка |

### Обновления модов

`appworkshop_108600.acf` хранит `timeupdated` каждого скачанного предмета. Сравнение с `time_updated` из публичного `ISteamRemoteStorage/GetPublishedFileDetails` (без ключа) даёт «есть обновление». Само обновление — перезапуск сервера (сервер докачивает). Закрепить версию мода невозможно: Workshop всегда отдаёт последнюю (честное ограничение).

### Транзакция изменения модов

Как в `09-modding.md`: план → предупреждения → бэкап цели `ServerData` → запись `ini` одним атомарным изменением (`ModSet::plan_write` возвращает diff) → пробный запуск и разбор лога (`WorkshopError`, ошибки загрузки). Сервер должен быть остановлен: PZ читает `Mods=` только при старте.

## Бэкапы

| Цель | Состав |
|---|---|
| `World` | `Saves/Multiplayer/<имя>/`, `db/<имя>.db`, `Server/<имя>.ini`, `<имя>_SandboxVars.lua`, `_spawnregions.lua`, `_spawnpoints.lua` |
| `ServerData` | вся папка данных, кроме `Logs/`, `backups/`, `server-console.txt` |

- Сервер остановлен → простая копия, всегда согласованная.
- Сервер запущен → `save`, ждём маркер сохранения (120 с), копируем, сравниваем снимки до/после; если файлы менялись — повтор до 3 раз, иначе бэкап помечается «может быть несогласованным». У PZ нет `save-off`, поэтому честно так.
- Встроенные бэкапы игры (`BackupsOnStart`, `backups/startup/backup_N.zip`) показываются только для чтения. UGSM их не удаляет и не ротирует.

## Диагностика

Коды (`pz.diag.<код>` в локализации): `missing_java`, `missing_game_jar` (исправление: SteamCMD validate), `non_ascii_path`, `data_dir_readonly`, `not_initialized`, `ini_duplicate_key`, `ini_invalid_value` (исправление: значение по умолчанию), `public_without_password`, `rcon_disabled`, `many_players` (>32, игра сама об этом предупреждает), `workshop_without_steam`, `port_same`, `port_busy`, `port_used_by_server`, `memory_too_high`, `memory_low`, `crash_out_of_memory`, `crash_port_in_use`, `start_failed`, `workshop_error`, `mods.*`. Все проверки только читают; порт проверяется кратковременным bind с немедленным освобождением. Исправления — только предложения (`Fix`), применяет ядро после подтверждения и бэкапа.

## Ограничения (показываются пользователю)

- Workshop-моды скачиваются самим сервером при запуске → изменения модов вступают в силу после перезапуска.
- Все моды нужны и игрокам; Java-моды требуют ручной установки загрузчика у каждого.
- Нет `save-off` → «живой» бэкап проверяется на согласованность, «оффлайн» — всегда целый.
- Нельзя закрепить версию Workshop-мода.
- Карту нельзя добавить в существующий мир.
- Поиск по Workshop требует Steam Web API key → в v1 моды добавляются по id или ссылке (`parse_workshop_ref`).

## Открытые проверки (нужен настоящий dedicated server B42)

Из облака Steam CDN недоступен (политика сети), а сервер пользователя трогать нельзя. Поэтому следующие маркеры взяты из документации сообщества и помечены в коде как «documented», а не «verified»:

1. Строка готовности `SERVER STARTED` в B42 DS (у coop-хоста её нет).
2. Формат входа/выхода игрока в DS (`[fully-connected] … username="…"`, `[disconnect] …`); у coop-хоста проверено `username="…" is joining`.
3. Ответ `players` (`Players connected (N):` + `-имя`).
4. Строка `RCON: listening on port N` и поведение RCON в B42.
5. Текст запроса пароля администратора при первом запуске без `-adminpassword`.

План проверки: поставить отдельный dedicated server в отдельную новую папку через SteamCMD на компе пользователя с его разрешения, с `-cachedir` в эту же папку и другими портами (16271/16272), прогнать сценарий старт → `players` → `save` → `quit`, сохранить лог как фикстуру.

## Подключение к ядру

`core_adapter.rs` реализует `GameAdapter`. Раскладка экземпляра: `<корень>/server` (SteamCMD), `<корень>/data` (`-cachedir`). Настройки адаптера в манифесте: `instance.extra.project_zomboid = { server_name, branch, admin_password }`, память — `config.basic.memory_mb`. В Advanced `extra_args` аргументы на `-X`/`-D`/`--` идут в JVM, остальные — в игру. Ошибки адаптера пробрасываются как `ugsm_core::Error::Adapter { code: "project-zomboid.*" }`.

Соответствие типов:

| Ядро | Адаптер |
|---|---|
| `Lifecycle::launch_spec` | `launch::load_template` + `launch::build_launch_spec` (`LaunchSpec.cwd` → `working_dir`, `env: None` = удалить переменную) |
| `Lifecycle::stop_strategy` | `launch::stop_strategy` |
| `Lifecycle::readiness` | `Readiness::OutputContains { text: "SERVER STARTED" }` (до подтверждения на DS — плюс таймаут на `PortOpen` UDP) |
| `Installer::plan` | `InstallStep::SteamCmd { app_id: 380870, branch, dir }` |
| `ConfigSchema` | `schema::fields` + `ini::IniDocument::plan_set` / `sandbox::SandboxDocument::plan_set` → `ChangePlan.files` |
| `ConsoleInput::suggested_commands` | `save`, `players`, `servermsg` |
| `OutputParser::parse_line` | `output::parse_line` (`PlayerJoined`/`PlayerLeft`/`SaveFinished`→`Saved`/`Error`) |
| `SaveControl` | freeze `["save"]`, marker `"Saving finish"`, thaw `[]` |
| `ModPlatform` (`GameAdapter::mods`) | `core_mods` поверх `mods` + `workshop` |
| `BackupProvider` (`GameAdapter::backups`) | `core_maintenance` поверх `backup::target` |
| `DiagnosticsProvider` (`GameAdapter::diagnostics`) | `core_maintenance` поверх `diagnostics::run` |
| позже: `RemoteConsole`, `PlayerInfo`, `VersionCatalog` | `rcon`, `output::parse_players`, `steamcmd::parse_branches` |

Предложение для ядра (передано в поток архитектуры): поле `client_delivery: Automatic | Manual | Unknown` у установленного мода. (Принято в Фазе 4.)

## Моды, бэкапы и диагностика через ядро

### `ModPlatform` (`core_mods.rs`)

**Ключи.** Workshop-мод: источник `steam-workshop`, проект `<id предмета>/<Mod ID>` (в одном предмете бывает несколько модов, включаются по отдельности; id предмета в ключе позволяет коллекции воспроизвести мод на другом сервере). Запрос установки принимает `<id>`, ссылку Workshop или `<id>/<Mod ID>`. Локальный мод (`server/mods`, `data/mods`): `local`, проект `<Mod ID>`. Mod ID из `Mods=`, которого нет ни в одном скачанном предмете: `steam-workshop`, проект `<Mod ID>`.

**Что видит ядро.** `installed()` = включённые моды в порядке `Mods=`, затем выключенные моды из предметов `WorkshopItems=` и локальные. Зависимости (`require=`, `incompatible=`) и подсказки порядка (`loadModAfter/Before`) переводятся в ключи ядра, поэтому «нет зависимости», «зависимость выключена», «несовместимы», «нарушен порядок», «цикл» считает ядро. Сторона всегда `Both` (через `side::classify` с `game_requires_client_copy`); доставка: Workshop → `Automatic`, Java-мод и локальный → `Manual` (ядро выдаёт «игрокам нужно поставить самим»). Версия = `timeupdated` из `appworkshop_108600.acf`, подпись версии = `modversion=` из `mod.info`.

**Изменение.** Пишется только `data/Server/<имя>.ini` (`WorkshopItems=`, `Mods=`, `Map=`) одной операцией `WriteText`; бэкап затронутого файла, журнал и откат делает ядро. Стиль `Mods=` и всё остальное в файле (комментарии, CRLF) сохраняются.

- Установка предмета: если его нет ни на сервере, ни в кэше, он скачивается SteamCMD `workshop_download_item 108600 <id>` (anonymous) **в кэш модов** `<temp>/mods/steam-workshop`, не в сервер. Это нужно только чтобы узнать Mod ID, зависимости и карты. Сам сервер скачает предмет при следующем запуске, игроки получат его от Steam при подключении.
- Один мод в предмете → включается. Несколько → ничего не включается (часто это варианты, например «Lite»), предупреждение `pz.choose_mods`, моды видны выключенными.
- Включение мода включает и его `require=`, если они уже скачаны (инфо `pz.dependency_enabled`). Если зависимость не скачана, ядро показывает ошибку `missing_dependency`: по Mod ID нельзя узнать, в каком предмете он лежит, без ключа Steam Web API.
- Карты мода вставляются в `Map=` перед `Muldraugh, KY`.
- Удаление: Mod ID убирается из `Mods=`, предмет из `WorkshopItems=` убирается, только если в нём не осталось включённых модов; карты мода убираются. Выключение оставляет предмет в списке (мод остаётся виден выключенным). Файлы локальных модов не удаляются никогда.
- Новые моды ставятся в порядок стабильной топологической сортировкой (существующий порядок меняется минимально).
- «Обновить» ничего не пишет: Workshop всегда отдаёт последнюю версию, сервер обновляет предметы при запуске (`pz.updates_on_restart`). Проверка обновлений: `time_updated` из `GetPublishedFileDetails` (без ключа, кэш 5 минут) против `timeupdated` из acf.
- Порядок загрузки: `plan_load_order` переписывает `Mods=`; новый порядок должен перечислять все включённые моды.

**Доступ к Steam** — трейт `workshop::WorkshopBackend`. `SystemWorkshop` (фича `net`, по умолчанию) берёт SteamCMD из `<runtimes>/steamcmd` (там его держит установщик) и делает HTTP через `ureq` (блокирующий, без tokio: команды модов синхронные). `OfflineWorkshop` (`ProjectZomboid::new()`) работает только с тем, что уже на диске.

### `BackupProvider`

| id | Состав (от корня экземпляра) | Расписание | Перед изменениями |
|---|---|---|---|
| `world` | `data/Saves/Multiplayer/<имя>`, `data/db/<имя>.db`, `data/Server/<имя>.ini`, `_SandboxVars.lua`, `_spawnregions.lua`, `_spawnpoints.lua` | раз в час | нет |
| `server` («Сервер без файлов игры») | `data/` без `Logs/`, `backups/`, `server-console.txt` | вручную | да |

Файлы игры (`server/`) не бэкапятся: SteamCMD их переустанавливает.

### `DiagnosticsProvider`

- `ports`: `DefaultPort`, `UDPPort` (UDP) и `RCONPort` (TCP, если задан `RCONPassword`) с ключом в ini, чтобы ядро могло предложить исправление «сменить порт». Пока ini нет (сервер не запускался), исправление не предлагается.
- `required_paths`: `server/projectzomboid.jar`, `server/jre64/bin/java(.exe)` (PZ несёт свою Java, системная не нужна), `data/` (можно создать).
- `extra_checks`: проверки `diagnostics::run` с кодами `pz.<код>` (тексты в `diag.pz.*`): ini, `-Xmx` против памяти ПК, моды (`pz.mods.*`), разбор `server-console.txt` прошлого запуска. Порты, файлы игры и права проверяет ядро, здесь они пропускаются. Исправления из `diagnostics::Fix` пока не передаются: у `AdapterFinding` нет поля для них.

### Что не проверено на настоящем сервере

- SteamCMD `workshop_download_item 108600` анонимно и строки его вывода (`Success. Downloaded item …`, `ERROR! Download item … failed`).
- Что сервер B42 принимает `ini`, записанный до первого запуска (только списки модов), и дописывает остальное.
- Скачивание сервером предметов из `WorkshopItems=` при старте и обновление при перезапуске (описано в документации игры, на DS B42 не прогонялось).

Проверено 2026-12-05 на ПК пользователя (только чтение, копии во временной папке):
- `GetPublishedFileDetails` без ключа: ответ `response.publishedfiledetails[]` с `time_updated` и `consumer_app_id` числами; несуществующий предмет → `result: 9`. Совпадает с разбором в `workshop::parse_details`.
- Реальный сервер 42.22.2 (249 предметов, 331 мод, ZombieBuddy): `installed()` за 1,7 с, 25 Java-модов помечены «игрокам вручную», повторная запись того же порядка ничего не меняет, выключение мода меняет только строку `Mods=`, CRLF сохраняется, исходный ini не тронут. Диагностика находит реальные `incompatible`, `map_not_listed`, `item_not_downloaded`.

Проверка на копии реального сервера пользователя — тест `tests/real_install.rs::real_server_through_core` (переменные `PZ_REAL_DATA`, `PZ_REAL_SERVER`, `PZ_REAL_STEAM`; копируются только `mod.info` и ini во временную папку).
