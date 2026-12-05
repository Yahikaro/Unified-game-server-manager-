# Система игровых адаптеров

## Идея

Адаптер — это Rust-модуль, который описывает одну игру (или одну «серверную платформу», например Minecraft) и реализует только те возможности, которые у этой игры реально есть. Ядро спрашивает адаптер «что ты умеешь» и строит UI и поведение по ответу.

Адаптеры **компилируются в приложение** (не DLL-плагины). Причины: стабильный ABI в Rust отсутствует, а DLL-плагины от третьих лиц — риск безопасности и стабильности. Расширяемость обеспечивается чистой границей трейтов: новая игра = новый модуль + регистрация в `registry`. Позже можно добавить **декларативные адаптеры** (TOML-манифест) для простых игр «скачай через SteamCMD, запусти exe с аргументами, правь ini» — без кода.

## Описание игры (manifest)

```rust
pub struct GameDescriptor {
    pub id: GameId,                 // "minecraft-java", "valheim", "project-zomboid"
    pub display_name: LocalizedText,
    pub artwork: ArtworkSet,        // иконка, обложка, фон (локальные ассеты)
    pub accent: Rgb,                // цвет «атмосферы» игры для UI
    pub capabilities: Capabilities, // битовая маска, см. ниже
    pub limitations: Vec<Limitation>, // честные ограничения с объяснением (локализуемые ключи)
    pub requirements: ResourceProfile, // минимум/рекомендации по CPU/RAM/диску
    pub adapter_version: semver::Version,
}
```

## Возможности (capabilities)

| Возможность | Трейт | Пример отсутствия |
|---|---|---|
| `INSTALL` | `Installer` | — |
| `UPDATE` | `Updater` | — |
| `VERSIONS` (выбор версии) | `VersionCatalog` | Steam-игры без веток: только «последняя» |
| `LIFECYCLE` | `Lifecycle` (обязателен) | — |
| `GRACEFUL_STOP` | часть `Lifecycle` | если игра не сохраняется при остановке — предупреждение |
| `CONSOLE_INPUT` | `ConsoleInput` | Valheim: stdin не принимает команды |
| `RCON` | `RemoteConsole` | — |
| `CONFIG` | `ConfigSchema` | — |
| `PLAYERS` | `PlayerInfo` | нет запроса списка игроков |
| `MODS` | `ModPlatform` | ванильные игры без модов |
| `MOD_LOADERS` | `LoaderInstaller` | — |
| `SAFE_SAVE` (принудительное сохранение для бэкапа) | `SaveControl` | Valheim: только через остановку |
| `DIAGNOSTICS` (игровые проверки) | `GameDiagnostics` | — |
| `LOG_PARSING` (распознавание событий в выводе) | `OutputParser` | — |

```rust
pub trait GameAdapter: Send + Sync {
    fn descriptor(&self) -> &GameDescriptor;

    // Обязательное
    fn lifecycle(&self) -> &dyn Lifecycle;

    // Опциональное: None = возможность не поддерживается
    fn installer(&self) -> Option<&dyn Installer> { None }
    fn versions(&self) -> Option<&dyn VersionCatalog> { None }
    fn config(&self) -> Option<&dyn ConfigSchema> { None }
    fn console(&self) -> Option<&dyn ConsoleInput> { None }
    fn rcon(&self) -> Option<&dyn RemoteConsole> { None }
    fn players(&self) -> Option<&dyn PlayerInfo> { None }
    fn mods(&self) -> Option<&dyn ModPlatform> { None }
    fn save_control(&self) -> Option<&dyn SaveControl> { None }
    fn diagnostics(&self) -> Option<&dyn GameDiagnostics> { None }
    fn output_parser(&self) -> Option<&dyn OutputParser> { None }
}
```

Флаги `capabilities` выводятся из того, какие методы вернули `Some` (тест на согласованность в CI: маска == реальная реализация).

## Ключевые трейты (сокращённо)

```rust
pub trait Lifecycle {
    /// Собрать команду запуска из конфигурации экземпляра.
    fn launch_spec(&self, inst: &ServerInstance, ctx: &Ctx) -> Result<LaunchSpec>;
    /// Как корректно остановить: команда в stdin, Ctrl+C, RCON, WM_CLOSE…
    fn stop_strategy(&self, inst: &ServerInstance) -> StopStrategy;
    /// Признак «сервер готов» (строка в выводе, открытый порт, …)
    fn readiness(&self, inst: &ServerInstance) -> Readiness;
}

pub enum StopStrategy {
    StdinCommand { command: String, timeout: Duration },  // Minecraft: "stop"
    CtrlC { timeout: Duration },                           // Valheim, многие Unity-серверы
    Rcon { command: String, timeout: Duration },
    CloseWindow { timeout: Duration },
}
// После таймаута ядро НЕ убивает процесс само — предлагает пользователю
// «Принудительно завершить» (отдельное действие, ТЗ §9).

pub trait Installer {
    /// План установки: шаги, объём загрузки, нужное место.
    fn plan(&self, req: &InstallRequest, ctx: &Ctx) -> Result<InstallPlan>;
    /// Выполнить план как отменяемую задачу.
    fn execute(&self, plan: InstallPlan, job: JobHandle) -> BoxFuture<Result<()>>;
}

pub trait ConfigSchema {
    /// Описание полей: тип, диапазон, уровень (Basic/Advanced), ключ локализации,
    /// где хранится (server.properties, ini, аргументы запуска…)
    fn schema(&self, inst: &ServerInstance) -> Result<ConfigSchemaDoc>;
    fn read(&self, inst: &ServerInstance) -> Result<ConfigValues>;
    /// Возвращает план изменений (diff по файлам), НЕ пишет на диск.
    fn plan_write(&self, inst: &ServerInstance, v: &ConfigValues) -> Result<ChangePlan>;
}

pub trait ModPlatform {
    fn sources(&self) -> Vec<ModSourceId>;     // modrinth, thunderstore, steam-workshop, …
    fn installed(&self, inst: &ServerInstance) -> Result<Vec<InstalledMod>>;
    fn resolve(&self, inst: &ServerInstance, want: &[ModRef]) -> BoxFuture<Result<ResolvePlan>>;
    fn apply(&self, inst: &ServerInstance, plan: ResolvePlan, job: JobHandle) -> BoxFuture<Result<()>>;
    fn load_order(&self) -> Option<&dyn LoadOrder> { None }
}
```

## Общее vs специфичное

| Можно сделать один раз (generic) | Только в адаптере |
|---|---|
| Запуск/остановка процесса, Job Object, приоритет, affinity | Командная строка запуска, критерий готовности |
| Буфер консоли, запись логов сервера | Парсинг вывода (игрок зашёл, ошибки мода) |
| Загрузка по HTTP с проверкой хэша, кэш | Источники версий (Mojang, PaperMC Fill, SteamCMD) |
| SteamCMD как общий «установщик» (app_id, ветка) | Какие app_id, нужен ли логин |
| Редакторы форматов: `.properties`, `.ini`, `.json`, `.toml`, `.cfg` | Схема полей и их смысл |
| Проверка порта (занят/свободен), места на диске, прав | Игровые проверки (EULA Minecraft, версия Java) |
| Бэкап: снапшот файлов, архив, хэши, ротация | Что входит в бэкап, как заморозить запись |
| Коллекции модов: формат, импорт/экспорт | Резолв зависимостей и сторонности модов |
| Рекомендации ресурсов: замер системы | Профиль требований игры, перевод в параметры (`-Xmx`) |

## Тестирование адаптеров

- **Фейковый адаптер** `test-game` в `crates/core` — реализует все возможности на фейковом процессе (маленький бинарь `fake-server`, печатает строки, принимает `stop`, реагирует на Ctrl+C). Через него тестируется всё generic-ядро.
- **Адаптерные тесты** — на записанных ответах API (fixtures) и на временных каталогах.
- **Интеграционные тесты с настоящей игрой** — по чеклисту, на машине пользователя / Windows-раннере CI (Minecraft-сервер можно поднять в CI целиком).
