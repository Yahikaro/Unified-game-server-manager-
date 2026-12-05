# Исследование: игры, установка серверов, экосистемы модов

Цель — понять, что можно делать общим кодом, а что требует адаптера, и выбрать первые игры. Всё ниже нужно перепроверять при реализации каждого адаптера (API меняются).

## Способы установки серверов

| Механизм | Игры | Общий компонент |
|---|---|---|
| **HTTP + манифест версий** | Minecraft (Mojang `piston-meta` version manifest v2; в JSON версии есть `javaVersion.majorVersion` и SHA-1 серверного jar), Paper (PaperMC **Fill v3**: `fill.papermc.io/v3/projects/paper/versions/{v}/builds`, требует информативный User-Agent; старый v2 API выключен), Fabric (meta.fabricmc.net — готовый серверный launcher jar), NeoForge/Forge (installer `--installServer`), Terraria vanilla (zip с terraria.org) | `install::http` с кэшем по хэшу |
| **SteamCMD (anonymous)** | Valheim DS (app 896660), Project Zomboid DS (380870), tModLoader (1281930), Satisfactory (1690800), Palworld (2394010), 7 Days to Die (294420), Rust (258550) и др. | `install::steamcmd`: один SteamCMD на машину, `+force_install_dir … +login anonymous +app_update <id> [-beta <branch>] validate +quit`, разбор прогресса из вывода |
| **SteamCMD с логином** | часть серверов и Workshop-загрузок | не делаем в v1: хранение Steam-учётки — отдельный риск и вопрос безопасности |

Java для Minecraft: скачиваем нужную major-версию JRE (Eclipse Temurin через API Adoptium) в общий `runtimes\java\<major>` — пользователю не нужно ставить Java самому, и разные версии не конфликтуют.

## Экосистемы модов

| Игра | Что ставится на сервер | Источник | Сторона мода | Сложность |
|---|---|---|---|---|
| Minecraft Java | загрузчик (Fabric/NeoForge/Forge) или платформа плагинов (Paper/Purpur), моды/плагины в `mods/` / `plugins/` | Modrinth (отличный API), Hangar, CurseForge (ключ) | Modrinth даёт явные `client_side`/`server_side` | средняя, лучшая документированность |
| Valheim | BepInExPack_Valheim + плагины в `BepInEx/plugins` | Thunderstore | метаданные неполные; большинство модов нужны и клиентам | средняя |
| Project Zomboid | ничего не ставим — `WorkshopItems=` и `Mods=` в `servertest.ini`; сервер сам качает предметы. Формат `Mods=` различается по сборкам: в ранних B42 нужен префикс `\` (`Mods=\ModA;\ModB`), на 42.22 моды грузятся и без него (проверено на реальном сервере), в `mod.info` (`require=`, `loadModAfter=`) префикс остаётся. Адаптер читает оба варианта и пишет в стиле существующего файла. Структура B42: `content/108600/<workshopId>/mods/<Folder>/42/mod.info` (+`common/`); один Workshop-предмет может содержать несколько Mod ID | Steam Workshop | клиенты получают Workshop-моды автоматически, **кроме Java-модов** (`javaJarFile=` в mod.info) — их игрокам нужно ставить вручную | низкая для установки, высокая для валидации |
| Terraria | tModLoader (отдельный сервер через SteamCMD), моды из Workshop | Steam Workshop | обычно both | средняя |
| ARK, Rust (Oxide/Carbon), 7DTD | плагин-фреймворки, Workshop | разное | разное | высокая, позже |

## Что общее, а что в адаптере

Итог в таблице «Общее vs специфичное» в [03-game-adapters.md](../architecture/03-game-adapters.md).

## Правовые ограничения

- Minecraft: сервер требует принятия **EULA Mojang** — пользователь принимает его сам в мастере (галочка + ссылка), мы не ставим `eula=true` молча.
- CurseForge: API только с ключом по заявке; соблюдать флаг автора о запрете сторонней раздачи (такие файлы — только ссылка на сайт).
- Modrinth / PaperMC: обязательный уникальный User-Agent (`Yahikaro/ugsm/<версия>`), уважать лимиты.
- Steam: используем только официальный SteamCMD; не автоматизируем логин чужих аккаунтов.
- Не распространяем серверные бинарники игр — всегда качаем у первоисточника.

## Рекомендуемый порядок адаптеров

1. **Minecraft Java** (Vanilla, Paper, Fabric, NeoForge) — полностью проверяемо в CI, лучший API модов, самый популярный сценарий «сервер для друзей».
2. **Valheim** — проверяет путь SteamCMD + Ctrl+C-остановку + BepInEx/Thunderstore.
3. **Project Zomboid** — проверяет путь Steam Workshop + ini-конфиги + порядок загрузки.
4. Дальше — по запросу пользователей (Terraria/tModLoader, Palworld, Satisfactory, 7DTD…).

Принцип ТЗ: лучше три законченные интеграции, чем десять поверхностных.

## Источники

- [PaperMC Downloads Service (Fill v3)](https://docs.papermc.io/misc/downloads-service/)
- [Сообщение о сбоях после отключения PaperMC v2 API](https://discourse.cubecoders.com/t/minecraft-module-downgrades-paper-on-every-start-version-feed-appears-stale-after-papermc-v2-api-sunset/41289)
- [Modrinth API docs](https://docs.modrinth.com/api/)
- [CurseForge: 3rd party API keys](https://support.curseforge.com/support/solutions/articles/9000208346)
- [Project Zomboid B42: моды на сервере](https://low.ms/knowledgebase/project-zomboid-install-mods-build-42)
- [PawnIO в LibreHardwareMonitor (Rust-порт)](https://docs.rs/crate/cpu-temp/0.1.0/source/src/pawnio/mod.rs)
