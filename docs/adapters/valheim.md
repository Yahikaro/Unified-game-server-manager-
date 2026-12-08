# Адаптер Valheim

Код: `crates/core/src/adapters/valheim/`. Тесты: `.../valheim/tests.rs` (юнит) и `crates/host/tests/host.rs::valheim_launch_spec_runs_and_stops_with_ctrl_c` (запуск через настоящий `ugsm-host`, остановка Ctrl+C).

## Что умеет и чего нет

| Возможность | Статус | Почему |
|---|---|---|
| Установка | ✅ SteamCMD, app **896660**, анонимно | |
| Версии | только `latest` | анонимный SteamCMD даёт лишь текущую публичную сборку; старые и `public-test` требуют логина/пароля ветки |
| Варианты | `vanilla`, `bepinex` | `bepinex` сразу ставит `denikson-BepInExPack_Valheim` с Thunderstore |
| Запуск / готовность | ✅ строка `Game server connected` | |
| Остановка | ✅ **только Ctrl+C**, таймаут 120 с | мир пишется на диск по Ctrl+C; kill теряет всё с последнего автосейва |
| Настройки | ✅ форма Basic/Advanced | у сервера нет файла настроек, всё это аргументы запуска; значения лежат в `instance.json` |
| Консольные команды | ❌ (`CONSOLE_INPUT` не заявлен) | сервер не читает stdin; админ-команды — в игре через F5 игроками из `adminlist.txt` |
| Сохранение по команде | ❌ (`SAFE_SAVE` не заявлен) | извне сохранить нельзя; бэкап запущенного сервера = последнее автосохранение |
| Разбор логов | ✅ вход игрока, сохранение мира, ошибки, код кроссплея | выход игрока не сообщается: в логе нет имени, только id сокета — не угадываем |
| Моды (BepInEx) | ✅ список установленных, удаление, вкл/выкл (`.dll.disabled`); ❌ установка и обновление с Thunderstore из экрана модов — отвечает `Unsupported` | логика пакетов готова (`thunderstore.rs`), но нет сетевого клиента и разрешения зависимостей; моды, положенные в `plugins/` руками, находятся |
| Бэкапы / диагностика | ✅ `BackupProvider` и `DiagnosticsProvider` | см. ниже |

## Раскладка сервера

```
<сервер>/
  server/   ← SteamCMD (+ BepInEx, winhttp.dll, doorstop_config.ini)
  save/     ← -savedir: worlds_local/, adminlist.txt, bannedlist.txt, permittedlist.txt
  .ugsm/    ← instance.json
```

`-savedir` обязателен: без него сервер пишет в `%USERPROFILE%\AppData\LocalLow\IronGate\Valheim` — туда же, где одиночные миры игрока.

## Запуск

`server/valheim_server.exe` (Linux: `valheim_server.x86_64`), рабочая папка `server/`, переменная `SteamAppId=892970` (без неё сервер не стартует). Аргументы:

```
-nographics -batchmode -name <имя> -port <порт> -world <мир> -public 0|1
-savedir <абс. путь к save> -saveinterval <сек> -backups N -backupshort <сек> -backuplong <сек>
[-password <пароль>] [-crossplay] [-instanceid <id>]
[-preset <p>] [-modifier <m> <v>]... [-setkey <k>]...
```

Пресет идёт перед модификаторами (он их перезаписывает). Значение «Как в мире сейчас» (`keep`) ничего не передаёт. **Ограничение:** `-modifier`/`-setkey` только добавляют к тому, что уже записано в мире, поэтому вернуть модификатор в «обычный» через UGSM нельзя (для этого нужно читать `.fwl2` и запускать с `-resetmodifiers` — не сделано, в форме это не обещается).

Linux + BepInEx: `DOORSTOP_ENABLED=1`, `DOORSTOP_TARGET_ASSEMBLY=<server>/BepInEx/core/BepInEx.Preloader.dll`, `LD_PRELOAD=libdoorstop_x64.so`, `LD_LIBRARY_PATH=<server>/doorstop_libs:<server>:<server>/linux64` (в `LD_PRELOAD` только имя файла — пути с пробелами он режет). На Windows ничего не нужно: `winhttp.dll` из пака подхватывается игрой сама. Linux-ветка не проверялась на настоящем сервере.

## Проверка настроек (до записи и до запуска)

Ошибки отдаются кодом `errors.valheim.<code>` и блокируют и сохранение, и старт, и создание сервера (мастер проверяет до скачивания — `ServerManager::prepare`):

- пароль не короче 5 символов; не содержит имя сервера; не содержит имя мира;
- у публичного сервера пароль обязателен; у приватного можно без (диагностика предупредит);
- имя сервера ≠ имя мира; мир 1–20 символов, без `<>:"/\|?*`, без точки/пробела в конце;
- порт 1–65533 (сервер берёт `порт` и `порт+1`, с кроссплеем ещё `порт+2`);
- интервал сохранения ≤ интервалов бэкапов игры, короткий ≤ длинного.

## Логи

Вывод сервера идёт в stdout и пишется хостом в консольный лог сервера. Распознаётся:

| Строка | Событие |
|---|---|
| `Game server connected` | готов |
| `Got character ZDOID from <Имя> : <id>:<n>` | вход игрока (`0:0` = смерть, пропускаем) |
| `World saved ( Nms )` (до 1.0), `World save (5/5) done. Total time [...]` (1.0+) | мир сохранён |
| `Terminating, failed to host` (порт занят), `Failed to load world file`, `Failed to initialize PlayFab`, `PlayFab login failed`, `SteamAPI_Init() failed`, `[Error …]`/`[Fatal …]` BepInEx | ошибка |
| `Session "…" with join code 123456 …` | код кроссплея (`output::join_code`, пока не выводится в UI) |

На Windows BepInEx пишет свои строки не в stdout, а в `server/BepInEx/LogOutput.log`; диагностика читает его (только чтение).

## Моды: BepInEx + Thunderstore (`thunderstore.rs`, `bepinex.rs`)

- Пакет: `GET https://thunderstore.io/api/experimental/package/{ns}/{name}/` → `latest.download_url`, `latest.version_number`, `community_listings[].categories`. Зависимости — строки `Namespace-Name-1.2.3`.
- Куда кладутся файлы (как у r2modman): корневые файлы и `plugins/` → `BepInEx/plugins/<Namespace-Name>/`; `config/` → `BepInEx/config/` (уже существующие конфиги **не перезаписываются** — там настройки владельца); `patchers/` → `BepInEx/patchers/<id>/`; `manifest.json`, `icon.png`, `README.md` не ставятся. Пути с `..` и абсолютные отклоняются. `install_package` возвращает список файлов с SHA-256 для учёта и удаления.
- Что стоит: `scan_plugins` читает `BepInEx/plugins` (папки с `manifest.json` и одиночные DLL).
- Состояние загрузчика: `Absent` / `Ready` / `Broken` (+ каких файлов не хватает).

### Классификация server / client / both

Честная, по явным признакам; иначе `Unknown`:

1. Сам BepInExPack → `Server` (причина `loader`).
2. Слова автора в описании: «must be installed on all clients…» → `Both`; «server-side only», «vanilla clients can join»… → `Server`; «client-side only»… → `Client`. Слова автора сильнее тегов.
3. Теги Thunderstore: оба `Server-side` + `Client-side` → `Both`; только `Client-side` → `Client`; **только `Server-side` → `Unknown`** (тег значит «нужен серверу», но не говорит, нужен ли игрокам).
4. Нет данных → `Unknown`.

На практике большинство модов Valheim нужны и игрокам: игра не раздаёт моды при входе, их ставят сами (доставка `Manual`).

`ModPlatform` (`mods.rs`): источники `thunderstore` и `local`; отключённый мод — `Имя.dll.disabled`; сторона берётся из описания в `manifest.json`, иначе `Unknown`; доставка клиентам всегда `Manual`.

## Бэкапы (`maintenance.rs`, `worlds.rs`)

- Цели: `world` = вся папка `save/` (миры + списки админов/банов), раз в час по умолчанию, перед рискованными изменениями; `mods` = `BepInEx/plugins` + `BepInEx/config`, если есть BepInEx. Свои ротационные бэкапы игры (`*_backup_auto-*`, `.old`) пропускаются.
- Форматы миров: до 1.0 — `<Мир>.fwl` + `<Мир>.db`; 1.0+ — папка `<Мир>/` с `_main.N.fwl2`, `_main.N.db2`, чанками и `_main.N.ok`, который пишется последним. Сохранение без `.ok` — недописанное.
- Копия запущенного сервера (`copy_world_consistent`): снимается отпечаток (размер + время) всех файлов мира до и после копирования; если игра сохранилась посередине — копирование повторяется (до N попыток). Для 1.0 в копию идёт только последнее завершённое сохранение. Сохранить мир по команде нельзя, поэтому это последнее автосохранение; полный бэкап — при остановке.
- Свои копии игры (`*_backup_*`) входят в цель `world`: общий фильтр работает по префиксам путей и не может их выделить; они небольшие.

## Диагностика

Порты: UDP `порт`, `порт+1`, и `порт+2` при кроссплее или модах. Проверки (только чтение):

| Код | Уровень | Когда |
|---|---|---|
| `valheim.<ошибка настроек>` | ошибка | см. «Проверка настроек» |
| `valheim.no_password` | предупреждение | приватный сервер без пароля |
| `valheim.not_installed` | ошибка | нет `valheim_server.exe` |
| `valheim.bepinex_broken` | ошибка | BepInEx частично есть, не хватает файлов (список) |
| `valheim.plugins_without_bepinex` | предупреждение | плагины лежат, а загрузчика нет — не загрузятся |
| `valheim.plugin_errors` | предупреждение | в `LogOutput.log` есть `[Error]/[Fatal]` (кол-во и источники) |
| `valheim.crossplay_mods` | предупреждение | кроссплей + моды: игроки Xbox/Game Pass модов ставить не могут |
| `valheim.world_new` / `valheim.world_not_found` | инфо | мира с таким именем нет — создастся новый (и какие миры есть) |

Обязательные пути: `server/valheim_server.exe` (не создаётся пустым) и `save/` (можно создать).

## Что не проверено на настоящем сервере

Из облака Steam CDN недоступен, поэтому настоящий `valheim_server` здесь не запускался. Строки логов и аргументы взяты из официального гайда и из открытого ValheimServerGUI (он проверял их на живом сервере 1.0). Проверить на Windows-ПК с **отдельной** тестовой установкой: готовность по `Game server connected`, сохранение по Ctrl+C из `ugsm-host`, вход игрока, кроссплей (строка готовности и код), BepInEx-вариант.

## Источники

- [A Guide to Dedicated Servers (Iron Gate)](https://valheimgame.com/support/a-guide-to-dedicated-servers/)
- [ValheimServerGUI](https://github.com/runeberry/ValheimServerGUI) — регулярки логов, формат миров 1.0, переменные Doorstop
- [community-valheim-tools/valheim-server-docker](https://github.com/community-valheim-tools/valheim-server-docker) — порты, правило пароля
- [low.ms: crossplay join codes](https://low.ms/blog/valheim-crossplay-join-codes), [winternode: why a server won't start](https://winternode.com/blog/valheim/valheim-server-won-t-start-real-error-causes-and-fixes)
