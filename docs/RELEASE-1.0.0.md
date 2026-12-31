# CheKakObs 1.0.0

Выберите систему и процессор. Ссылка в последнем столбце сразу скачивает файл.

| Система | Процессор | Установка | Скачать |
|---|---|---|---|
| Windows 10/11 | Intel или AMD, 64 бита | Распакуйте в новую папку и запустите `CheKakObs.exe` | [Windows · ZIP](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.0/CheKakObs-v1.0.0-windows-x64.zip) |
| Ubuntu 24.04 и новее | Intel или AMD, 64 бита | Установите через APT | [Ubuntu · DEB](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.0/CheKakObs-v1.0.0-ubuntu-x64.deb) |
| Arch Linux | Intel или AMD, 64 бита | Установите через pacman | [Arch · PKG.TAR.ZST](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.0/chekakobs-1.0.0-1-x86_64.pkg.tar.zst) |
| macOS · Intel | Intel x86_64 | Распакуйте и перенесите `CheKakObs.app` в «Программы» | [Mac Intel · TAR.GZ](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.0/CheKakObs-v1.0.0-macos-x64.tar.gz) |
| macOS · Apple Silicon | Apple серии M, ARM64 | Распакуйте и перенесите `CheKakObs.app` в «Программы» | [Mac Apple Silicon · TAR.GZ](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.0/CheKakObs-v1.0.0-macos-arm64.tar.gz) |

На Mac откройте меню Apple → «Об этом Mac». Если в строке «Чип» указано Apple M, выберите Apple Silicon.

### Установка Linux из папки загрузок

Для Ubuntu выполните `sudo apt install ./CheKakObs-v1.0.0-ubuntu-x64.deb`.

Для Arch выполните `sudo pacman -U ./chekakobs-1.0.0-1-x86_64.pkg.tar.zst`.

Доступен также [переносимый архив Linux x64](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.0/CheKakObs-v1.0.0-linux-x64.tar.gz). Для него нужны системные библиотеки GTK 3 и WebKitGTK 4.1.

### Что входит

Редактор Markdown на Rust и GPUI, режим чтения, поиск, граф связей, Canvas, Bases, консольная утилита `ckobs`, MCP-сервер и Web Clipper. Начните с копии хранилища. Автосохранение включено. Совместимость с функциями Obsidian частичная, сторонние плагины Obsidian не запускаются.

### Состояние выпуска

Повторно проверены шесть исправленных сценариев ядра на Windows. Полная регрессия этой версии и проверка интерфейса на всех системах не проводились. Сборка Windows без подписи издателя, приложения macOS с локальной подписью без нотариального заверения Apple. Система может блокировать запуск.

[Контрольные суммы SHA-256](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.0/SHA256SUMS.txt) · [Известные ограничения](https://github.com/KosenkovPro/CheKakObs/blob/v1.0.0/docs/KNOWN-ISSUES.md)
