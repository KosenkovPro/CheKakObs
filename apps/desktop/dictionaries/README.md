# Словари редактора

Приложение использует неизменённые файлы index.aff и index.dic из двух пакетов. Тексты лицензий поставляются рядом с данными и встроены в настольное приложение. В разделе настроек редактора их можно скопировать кнопкой «Лицензии словарей».

- [dictionary-ru 3.0.0](https://registry.npmjs.org/dictionary-ru/-/dictionary-ru-3.0.0.tgz) — [условия распространения](ru/license), Alexander I. Lebedev. SHA-512 архива в Base64 составляет tigem0CDnNpxEciW6ktwVH3wWB4FYpuvpwA6IR6UlF7bVu2kez6vOejVNyZgBX1TJIjuYTCTuLxzg/YOls2mRQ==
- [dictionary-en 4.0.0](https://registry.npmjs.org/dictionary-en/-/dictionary-en-4.0.0.tgz) — [условия распространения](en/license), en_US на основе SCOWL. SHA-512 архива в Base64 составляет 3NHnE1uq33ZE/CIwaZ6gqxa4BnglHnxeAcTM0GJ7cmtRGcvX9InMK/IqLtYcUMFCUpUNgybH+DzkqdgAo3F1zg==
- Движок [Spellbook 0.4.2](https://crates.io/crates/spellbook/0.4.2) поставляется без изменений по [MPL 2.0](MPL-2.0). [Исходный код версии 0.4.2](https://crates.io/api/v1/crates/spellbook/0.4.2/download).

Словари встраиваются при компиляции. Сетевой доступ и запуск сценариев npm при проверке текста не нужны. При упаковке сохранять эти уведомления и ссылки на исходный код.
