"""Create disposable inputs for hosted CI, without a checkout of DebugVault."""
import json
from pathlib import Path

root = Path("target/ci-fixture")
root.mkdir(parents=True, exist_ok=False)
notes = {
    "Обзор.md": """---
aliases: [Карта]
tags: [проба]
date: 2026-12-15
custom: "007" # сохранить
---
[[А]] · [[Проекты/А|проект]] · [[Проекты/А#Раздел]] · [[Проекты/А#^block-id]]

[Пробел](Ёж%2042.md) и [[Фантом]]

![[Проекты/А]]

![[образец.svg|64]]

> [!note] Пример
> Текст

Контроль""",
    "Архив/А.md": "Маяк ЮГ",
    "Проекты/А.md": """# Раздел

Маяк СЕВЕР #город/тест

Отдельная строка ^block-id

- [ ] проверить маяк""",
    "Цикл.md": "![[Цикл]]",
    "Ёж 42.md": "Привет 🧭",
    "образец.svg": '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="32"><rect width="72" height="30" fill="#653b98"/></svg>',
    "Реестр.base": """filters:
  and:
    - file.ext == "md"
views:
  - type: table
    name: Заметки
    order:
      - file.name
      - file.folder
      - custom""",
}
cards = [
    dict(id="a", type="file", file="Проекты/А.md", x=0, y=0, width=280, height=200),
    dict(id="b", type="text", text="**Связь**", x=360, y=0, width=200, height=150),
]
edge = dict(id="c", fromNode="a", fromSide="right", toNode="b", toSide="left")
notes["Доска.canvas"] = json.dumps(dict(nodes=cards, edges=[edge]), ensure_ascii=False, separators=(",", ":"))
for name, text in notes.items():
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.encode("utf-8"))

# Independent expectations for replay and journal tests on hosted runners.
expected = {
    "Обзор.md": notes["Обзор.md"].replace("2042.md", "2043.md") + " — тест 🧭\n\nИзвне LAB37",
    "Проекты/А.md": notes["Проекты/А.md"].replace("- [ ]", "- [x]"),
    "Реестр.base": notes["Реестр.base"] + "\n",
    "Доска.canvas": json.dumps(dict(nodes=cards, edges=[edge]), ensure_ascii=False, indent=2),
    "LabTemplates/Проба.md": "Заголовок {{title}} · Дата {{date:YYYYMMDD}} · Часы {{time:HH:mm}}",
    "2026-12-15.md": "Заголовок 2026-12-15 · Дата 20261215 · Часы 02:29",
}
for name, text in expected.items():
    path = root.with_name("ci-expected") / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.encode("utf-8"))
