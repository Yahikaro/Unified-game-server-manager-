# UGSM: как запустить

1. Распакуй архив в любую папку (лучше не в `Program Files`).
2. Запусти `UGSM.exe`. Файл `ugsm-host.exe` держи рядом: он нужен, чтобы серверы жили без окна приложения.
3. Приложение хранит настройки и базу в профиле пользователя, путь показан в «Настройки → О программе».

## Что нужно на компьютере

- Windows 10 или 11 (64 бит).
- **WebView2 Runtime.** В Windows 11 он уже есть. Если окно не открывается, поставь его с https://developer.microsoft.com/microsoft-edge/webview2/
- **Minecraft:** нужную Java приложение скачивает само.
- **Terraria:** нужен **XNA Framework 4.0 Redistributable** (https://www.microsoft.com/download/details.aspx?id=20914). Без него сервер падает с `FileNotFoundException: Microsoft.Xna.Framework`.
- **Valheim и Project Zomboid:** ставятся через SteamCMD, он скачивается автоматически. Нужно место на диске и доступ к интернету.

## Важно знать

- Это версия 0.x: часть возможностей ещё в работе. Список того, что умеет версия, смотри в заметках релиза и в `docs/roadmap.md`.
- exe не подписаны, поэтому SmartScreen может предупредить. Выбери «Подробнее → Выполнить в любом случае».
- Лицензия MIT, см. `LICENSE`. Исходники: https://github.com/Yahikaro/Unified-game-server-manager-
