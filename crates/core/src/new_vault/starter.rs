//! Original, offline examples for an explicitly requested new vault.
use crate::UiLanguage;

pub(super) fn documents(lang: UiLanguage) -> [(String, String); 4] {
    let first = lang.text("01 Начало", "01 Start here");
    let next = lang.text("02 Прогулка", "02 A walk");
    let map = lang.text("Маршрут", "Route");
    let table = lang.text("Заметки", "Notes");
    let intro = lang.text(
        "Откройте ссылку ниже. В новой заметке отметьте первую задачу и добавьте свою идею.",
        "Follow the link below. In the next note, check off the first task and add your own idea.",
    );
    let views = lang.text(
        "На холсте можно перемещать карточки. В таблице собраны свойства заметок.",
        "Drag the cards on the canvas. The table shows the properties of both notes.",
    );
    let todo = lang.text(
        "- [ ] Выбрать место для прогулки\n- [ ] Взять воду и блокнот",
        "- [ ] Pick a place for a walk\n- [ ] Pack water and a notebook",
    );
    let idea = lang.text(
        "> [!tip] Идея\n> Найдите три разных дерева и зарисуйте по одному листу с каждого.",
        "> [!tip] An idea\n> Find three different trees and sketch one leaf from each.",
    );
    let label = lang.text("Соберите свой маршрут", "Plan your route");
    let board = serde_json::json!({
        "nodes":[
            {"id":"start","type":"file","file":format!("{first}.md"),"x":0,"y":0,"width":340,"height":340},
            {"id":"walk","type":"file","file":format!("{next}.md"),"x":460,"y":0,"width":340,"height":340},
            {"id":"idea","type":"text","text":label,"color":"4","x":460,"y":-120,"width":340,"height":80}
        ],
        "edges":[{"id":"path","fromNode":"start","fromSide":"right","toNode":"walk","toSide":"left"}]
    });
    let guide = lang.text("Введение", "Guide");
    let plan = lang.text("План", "Plan");
    [
        (
            format!("{first}.md"),
            format!(
                "---\nkind: {guide}\ntags: [demo]\n---\n\n# {first}\n\n{intro}\n\n[[{next}]]\n\n{views}\n\n- [[{map}.canvas]]\n- [[{table}.base]]\n"
            ),
        ),
        (
            format!("{next}.md"),
            format!(
                "---\nkind: {plan}\ntags: [demo]\n---\n\n# {next}\n\n{todo}\n\n{idea}\n\n[[{first}]]\n"
            ),
        ),
        (format!("{map}.canvas"), format!("{board:#}\n")),
        (
            format!("{table}.base"),
            format!(
                "filters:\n  and:\n    - 'file.ext == \"md\"'\nviews:\n  - type: table\n    name: {table}\n    order:\n      - file.name\n      - note.kind\n      - file.tags\n"
            ),
        ),
    ]
}
