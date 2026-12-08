# Unified Game Server Manager (UGSM)

Windows-приложение для создания, настройки, моддинга, бэкапа и обслуживания выделенных игровых серверов — для обычных игроков и опытных администраторов.

Статус: версия 0.x, двигаемся к 1.0 (см. [роадмап](docs/roadmap.md)). Лицензия MIT.

- [Обзор архитектуры](docs/architecture/02-overview.md)
- [Выбор стека (ADR-001)](docs/architecture/01-stack.md)
- [Система адаптеров игр](docs/architecture/03-game-adapters.md)
- [Роадмап](docs/roadmap.md)

Стек: Tauri 2 · Rust · Svelte 5 · SQLite.

## Скриншоты

| Библиотека серверов | Мастер создания |
|---|---|
| ![Библиотека](docs/screenshots/library.png) | ![Мастер](docs/screenshots/wizard.png) |

| Консоль сервера | Настройки сервера |
|---|---|
| ![Консоль](docs/screenshots/server-console.png) | ![Настройки сервера](docs/screenshots/server-settings.png) |

![Настройки приложения](docs/screenshots/settings.png)

Версия приложения (`v0.x.y`, из `Cargo.toml`) показана внизу боковой панели и в «Настройки → О программе». До `v1.0` версии идут как `v0.N.0`.

## Разработка

```bash
# UI в браузере (с тестовым бэкендом в памяти)
cd ui && pnpm install && pnpm dev

# Приложение целиком (нужен Rust; на Linux — webkit2gtk)
ui/node_modules/.bin/tauri dev --features test-game

# Тесты
cargo test --workspace && (cd ui && pnpm test && pnpm check)
```

Windows-установщик собирается в CI (job «Windows build and installer», артефакт `ugsm-windows-installers`).
