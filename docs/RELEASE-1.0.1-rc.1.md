# CheKakObs 1.0.1-rc.1 · предварительный выпуск

> [!WARNING]
> **Полноценное тестирование не проводилось.** Возможны ошибки при редактировании, сохранении и синхронизации. Перед запуском сделайте резервную копию и используйте отдельную копию хранилища.

Автоматическое обновление до этого пререлиза отключено. Обычная проверка предлагает только стабильные версии. Для установки выберите пакет вручную.

Выберите систему и процессор. Ссылка в последнем столбце сразу скачивает файл.

| Система | Процессор | Установка | Скачать |
|---|---|---|---|
| Windows 10/11 | Intel или AMD, 64 бита | Распакуйте в новую папку и запустите `CheKakObs.exe` | [Windows · ZIP](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.1-rc.1/CheKakObs-v1.0.1-rc.1-windows-x64.zip) |
| Ubuntu 24.04 и новее | Intel или AMD, 64 бита | Установите через APT | [Ubuntu · DEB](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.1-rc.1/CheKakObs-v1.0.1-rc.1-ubuntu-x64.deb) |
| Arch Linux | Intel или AMD, 64 бита | Установите через pacman | [Arch · PKG.TAR.ZST](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.1-rc.1/chekakobs-1.0.1rc1-1-x86_64.pkg.tar.zst) |
| macOS · Intel | Intel x86_64 | Распакуйте и перенесите `CheKakObs.app` в «Программы» | [Mac Intel · TAR.GZ](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.1-rc.1/CheKakObs-v1.0.1-rc.1-macos-x64.tar.gz) |
| macOS · Apple Silicon | Apple серии M, ARM64 | Распакуйте и перенесите `CheKakObs.app` в «Программы» | [Mac Apple Silicon · TAR.GZ](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.1-rc.1/CheKakObs-v1.0.1-rc.1-macos-arm64.tar.gz) |

На Mac откройте меню Apple → «Об этом Mac». Если в строке «Чип» указано Apple M, выберите Apple Silicon.

### Установка Linux из папки загрузок

Для Ubuntu выполните `sudo apt install ./CheKakObs-v1.0.1-rc.1-ubuntu-x64.deb`.

Для Arch выполните `sudo pacman -U ./chekakobs-1.0.1rc1-1-x86_64.pkg.tar.zst`.

Доступен также [переносимый архив Linux x64](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.1-rc.1/CheKakObs-v1.0.1-rc.1-linux-x64.tar.gz). Для него нужны системные библиотеки GTK 3 и WebKitGTK 4.1. На Mac для MP4, MOV и 3GP с поддерживаемыми системными кодеками добавлен AVFoundation. Для других форматов на Mac и локального видео на Linux нужен FFmpeg с протоколом fd. В пакетах Ubuntu и Arch он указан в зависимостях.

На Windows при ошибке декодирования или неподдерживаемом формате в WebView2 приложение один раз пробует FFmpeg с поддержкой протокола fd из системного каталога Program Files\FFmpeg\bin. Для определения параметров ролика рядом с ffmpeg.exe нужен ffprobe.exe. После переключения отображается кадр на паузе. Чтобы сразу использовать другой экземпляр FFmpeg, задайте абсолютные пути в CK_FFMPEG и CK_FFPROBE до запуска приложения.

В карточке видео показывается один кадр с начала выбранного фрагмента без звука. На Windows приложение сначала запрашивает кадр у системного Media Foundation. Если формат не поддерживается, используется FFmpeg. При заданном CK_FFMPEG сразу запускается указанный декодер. На Linux нужен FFmpeg с поддержкой протокола fd. На Mac для поддерживаемых MP4, MOV и 3GP используется AVFoundation, для остальных форматов нужен FFmpeg. Если декодер недоступен или не ответил за пять секунд, в карточке остаются сведения о файле.

Git-синхронизация по HTTPS требует Git for Windows x64 в стандартной папке, системного Git в Linux или Command Line Tools либо Xcode в macOS. В Ubuntu и Arch пакет запрашивает Git и корневые сертификаты при установке.

### Что входит

В Web Clipper 0.12.1 уточнена проверка адресов и заголовков. При синхронизации видно, сколько места занимает выбранная очередь. Если сайт уже совпадает с просмотром, кнопка «Сохранить совпадение» обновляет локальные сведения о публикации без повторной отправки страницы.

Редактор Markdown на Rust и GPUI, режим чтения, поиск, граф связей, Canvas, Bases, консольная утилита `ckobs`, MCP-сервер и Web Clipper. Для Web Clipper [скопируйте папку расширения](https://github.com/KosenkovPro/CheKakObs/blob/v1.0.1-rc.1/apps/clipper/README.md) в каталог пользователя. Начните с копии хранилища. Автосохранение включено. Совместимость с функциями Obsidian частичная, сторонние плагины Obsidian не запускаются.


[Контрольные суммы SHA-256](https://github.com/KosenkovPro/CheKakObs/releases/download/v1.0.1-rc.1/SHA256SUMS.txt) · [Известные ограничения](https://github.com/KosenkovPro/CheKakObs/blob/v1.0.1-rc.1/docs/KNOWN-ISSUES.md)
