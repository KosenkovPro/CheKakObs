use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
};
const BIN: &str = env!("CARGO_BIN_EXE_chekakobs-mcp");
struct Client {
    child: Child,
    output: BufReader<ChildStdout>,
    root: PathBuf,
    _temp: tempfile::TempDir,
}
impl Client {
    fn start() -> Self {
        let temp = tempfile::Builder::new()
            .prefix("CKObs-MCP-")
            .tempdir()
            .unwrap();
        let root = temp.path().join("Мои заметки");
        fs::create_dir(&root).unwrap();
        let mut child = Command::new(BIN)
            .arg("--vault")
            .arg(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            output,
            root,
            _temp: temp,
        }
    }
    fn send(&mut self, q: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{q}").unwrap()
    }
    fn answer(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["jsonrpc"], "2.0");
        v
    }
    fn ask(&mut self, q: Value) -> Value {
        let id = q["id"].clone();
        self.send(q);
        let v = self.answer();
        assert_eq!(v["id"], id);
        v
    }
    fn modern(&mut self, method: &str, mut params: Value) -> Value {
        params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{},"io.modelcontextprotocol/clientInfo":{"name":"tester","version":"1"}});
        self.ask(json!({"jsonrpc":"2.0","id":"тест","method":method,"params":params}))
    }
    fn call(&mut self, name: &str, args: Value) -> Value {
        let out = self.modern("tools/call", json!({"name":name,"arguments":args}));
        assert_eq!(out["result"]["resultType"], "complete", "{out}");
        out["result"].clone()
    }
    fn data(&mut self, name: &str, args: Value) -> Value {
        let result = self.call(name, args);
        assert_eq!(result["isError"], false, "{result}");
        result["structuredContent"].clone()
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let status = self.child.wait().unwrap();
        if !std::thread::panicking() {
            assert!(status.success())
        }
    }
}
#[test]
fn explicit_scope() {
    for args in [
        vec![],
        vec!["--vault", "."],
        vec!["--vault", ".."],
        vec!["--vault", ".", "--write"],
    ] {
        let out = Command::new(BIN).args(args).output().unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
}
#[test]
fn handshake_and_discovery() {
    let mut c = Client::start();
    let d = c.modern("server/discover", json!({}));
    assert_eq!(d["result"]["supportedVersions"][0], "2026-07-28");
    assert_eq!(
        d["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "chekakobs-mcp"
    );
    let list = json!({"jsonrpc":"2.0","method":"tools/list","id":0});
    assert_eq!(c.ask(list.clone())["error"]["code"], -32002);
    let req = json!({"jsonrpc":"2.0","id":8,"method":"initialize","params":{"clientInfo":{"name":"client","version":"0"},"capabilities":{},"protocolVersion":"2025-11-25"}});
    assert_eq!(
        c.ask(req.clone())["result"]["protocolVersion"],
        "2025-11-25"
    );
    assert!(c.ask(list.clone()).get("error").is_some());
    c.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let out = c.ask(list);
    assert_eq!(out["result"]["tools"].as_array().unwrap().len(), 9);
    assert!(out["result"].get("resultType").is_none());
    assert_eq!(c.ask(req)["error"]["code"], -32600);
    let unknown = json!({"jsonrpc":"2.0","method":"tools/list","id":6,"params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-12-31"}}});
    assert_eq!(c.ask(unknown)["error"]["code"], -32022);
    assert_eq!(
        c.modern("tools/list", json!({}))["result"]["resultType"],
        "complete"
    );
}
#[test]
fn framing_and_arguments() {
    let mut c = Client::start();
    writeln!(c.child.stdin.as_mut().unwrap(), "bad").unwrap();
    assert_eq!(c.answer()["error"]["code"], -32700);
    writeln!(c.child.stdin.as_mut().unwrap(), "{}", "x".repeat(300000)).unwrap();
    assert_eq!(c.answer()["error"]["code"], -32600);
    c.send(json!({"jsonrpc":"2.0","method":"notifications/example"}));
    assert_eq!(
        c.modern("ping", json!({}))["result"]["resultType"],
        "complete"
    );
    for args in [
        json!({"limit":0}),
        json!({"limit":1.5}),
        json!({"root":"."}),
        json!({"offset":-1}),
        json!(true),
    ] {
        assert_eq!(
            c.modern("tools/call", json!({"name":"list_notes","arguments":args}))["error"]["code"],
            -32602
        );
    }
    assert_eq!(
        c.modern("tools/call", json!({"name":"write_note","arguments":{}}))["error"]["code"],
        -32602
    );
    assert_eq!(c.modern("roots/list", json!({}))["error"]["code"], -32601);
}
#[test]
fn scope_and_links() {
    let mut c = Client::start();
    let outside = c.root.parent().unwrap().join("outside.md");
    fs::write(&outside, "SECRET").unwrap();
    fs::hard_link(&outside, c.root.join("hard.md")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, c.root.join("link.md")).unwrap();
    fs::write(c.root.join(".hidden.md"), "SECRET").unwrap();
    fs::write(c.root.join("other.txt"), "SECRET").unwrap();
    fs::write(c.root.join("bad.md"), [255, 0]).unwrap();
    fs::File::create(c.root.join("big.md"))
        .unwrap()
        .set_len(9 << 20)
        .unwrap();
    for path in [
        "../outside.md",
        "nested/../../outside.md",
        "./hard.md",
        "foo/.hidden.md",
        "A.md:outside.md",
        outside.to_str().unwrap(),
        ".obsidian/hidden.md",
        ".hidden.md",
        "other.txt",
        "bad.md",
        "big.md",
        "hard.md",
        "link.md",
        "..\\outside.md",
        "%2e%2e/outside.md",
    ] {
        let r = c.call("read_note", json!({"path":path}));
        assert_eq!(r["isError"], true, "{path}");
        assert!(!r.to_string().contains("SECRET"));
        assert!(!r.to_string().contains("outside.md"));
    }
    for q in ["SECRET", "path:hard"] {
        assert_eq!(c.data("search_notes", json!({"query":q}))["files"], 0)
    }
    assert_eq!(
        c.data("list_notes", json!({"filter":"hard"}))["paths"],
        json!([])
    );
}
#[test]
fn pages_search_outline_and_revision() {
    let mut c = Client::start();
    let raw = "\u{feff}---\r\nid: 007\r\n---\r\n# План 🌍\r\n- [ ] Пункт #важно/сегодня\r\n";
    fs::create_dir(c.root.join("Папка")).unwrap();
    let path = "Папка/А.md";
    let file = c.root.join(path);
    fs::write(&file, raw).unwrap();
    fs::write(c.root.join("Б.md"), "пункт").unwrap();
    let a = c.data("read_note", json!({"path":path,"limit":20}));
    let args = json!({"path":path,"offset":a["nextOffset"],"revision":a["revision"]});
    let b = c.data("read_note", args.clone());
    let mut proposal = json!({"path":path,"revision":a["revision"],"offset":"---\nid: 007\n---\n# План 🌍\n- [ ] ".chars().count(),"before":"Пункт","after":"Задача"});
    assert_eq!(
        c.data("propose_edit", proposal.clone())["format"],
        "CheKakObs-Edit/1"
    );
    proposal["offset"] = json!(4);
    proposal["before"] = json!("id");
    assert_eq!(c.call("propose_edit", proposal)["isError"], true);
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    assert_eq!(
        a["text"].as_str().unwrap().to_owned() + b["text"].as_str().unwrap(),
        raw[3..].replace("\r\n", "\n")
    );
    assert_eq!(
        c.data("note_outline", json!({"path":path}))["headings"][0]["line"],
        4
    );
    for q in [
        "task-todo:Пункт",
        "tag:#важно",
        "path:Папка пункт",
        "[id: 007]",
    ] {
        let found = c.data("search_notes", json!({"query":q}));
        assert_eq!(found["files"], 1, "{q}");
        assert_eq!(found["groups"][0]["path"], path);
    }
    let results = c.data("search_notes", json!({"query":"Пункт","limit":1}));
    assert_eq!(results["files"], 2);
    assert_eq!(results["nextOffset"], 1);
    assert_eq!(
        c.data(
            "search_notes",
            json!({"query":"Пункт","caseSensitive":true})
        )["files"],
        1
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    fs::write(&file, "Изменено").unwrap();
    assert_eq!(c.call("read_note", args)["isError"], true);
    fs::remove_file(file).unwrap();
    assert_eq!(c.data("list_notes", json!({}))["paths"], json!(["Б.md"]));
}
#[test]
fn cancel_does_not_send_a_result() {
    let mut c = Client::start();
    fs::write(c.root.join("Large.md"), "long line ".repeat(600000)).unwrap();
    c.send(json!({"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},"name":"search_notes","arguments":{"query":"long"}}}));
    c.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":22}}));
    assert_eq!(
        c.modern("ping", json!({}))["result"]["resultType"],
        "complete"
    );
}
#[test]
fn replaced_directory_is_denied() {
    let mut c = Client::start();
    assert_eq!(c.data("list_notes", json!({}))["paths"], json!([]));
    let old = c.root.with_file_name("previous");
    fs::rename(&c.root, &old).unwrap();
    fs::create_dir(&c.root).unwrap();
    fs::write(c.root.join("other.md"), "SECRET").unwrap();
    assert_eq!(c.call("list_notes", json!({}))["isError"], true);
    assert_eq!(
        c.call("read_note", json!({"path":"other.md"}))["isError"],
        true
    );
}
#[test]
fn repeated_search_checks_candidate_access_and_edits() {
    let mut c = Client::start();
    let path = c.root.join("first.md");
    let other = c.root.join("second.md");
    fs::write(&path, "ИндексА").unwrap();
    fs::write(&other, "ИндексБ").unwrap();
    let args = json!({"query":"ИндексА"});
    let first = c.data("search_notes", args.clone());
    assert_eq!(first["files"], 1);
    assert_eq!(first, c.data("search_notes", args.clone()));
    fs::hard_link(&path, c.root.parent().unwrap().join("outside.md")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&other, "ИндексА").unwrap();
    let changed = c.data("search_notes", args);
    assert_eq!(changed["files"], 1);
    assert_eq!(changed["groups"][0]["path"], "second.md");
}
#[test]
fn language_and_syntax_error() {
    let mut c = Client::start();
    fs::write(c.root.join("A.md"), "Смена\nСтарт 2026").unwrap();
    fs::write(c.root.join("B.md"), "Смена Старт 2026\nархив").unwrap();
    let result = c.data(
        "search_notes",
        json!({"query":r"Смена (финиш OR /\d{4}/) -архив"}),
    );
    assert_eq!(result["files"], 1);
    assert_eq!(result["groups"][0]["path"], "A.md");
    let error = c.call("search_notes", json!({"query":"Смена ("}));
    assert_eq!(error["isError"], true);
    let next = c.data("search_notes", json!({"query":"\"Смена Старт\""}));
    assert_eq!(next["groups"][0]["path"], "B.md");
}

#[test]
fn task_and_property_pages_and_live_links() {
    let mut c = Client::start();
    let path = "План.md";
    let source =
        "---\na: true\nb: [1, 2]\n---\n- [ ] Один\n- [✓] Два\n[[Цель]] [[Цель]] [[Нет|подпись]]";
    fs::write(c.root.join(path), source).unwrap();
    fs::write(c.root.join("Цель.md"), "# Раздел").unwrap();
    let first = c.data("note_tasks", json!({"path":path,"limit":1}));
    assert_eq!(first["tasks"][0]["line"], 5);
    assert_eq!(first["nextOffset"], 1);
    let next = json!({"path":path,"offset":1,"revision":first["revision"]});
    let last = c.data("note_tasks", next.clone());
    assert_eq!(last["tasks"][0]["status"], "✓");
    assert_eq!(last["tasks"][0]["text"], "Два");
    assert!(last["nextOffset"].is_null());
    let custom = c.data("note_tasks", json!({"status":"✓"}));
    assert_eq!(custom["tasks"], last["tasks"]);
    let props = c.data("note_properties", next.clone());
    assert_eq!(props["properties"][0]["value"], json!([1, 2]));
    let refs = c.data("note_backlinks", json!({"path":"Цель.md"}));
    assert_eq!(refs["backlinks"], json!([{"source":path,"count":2}]));
    let missing = c.data("unresolved_links", json!({}));
    assert_eq!(
        missing["links"],
        json!([{"source":path,"target":"Нет","count":1}])
    );
    assert_eq!(fs::read_to_string(c.root.join(path)).unwrap(), source);
    fs::write(c.root.join(path), "Изменено").unwrap();
    for tool in ["note_tasks", "note_properties"] {
        assert_eq!(c.call(tool, next.clone())["isError"], true);
        assert_eq!(
            c.call(tool, json!({"path":path,"offset":1}))["isError"],
            true
        );
    }
}

#[test]
fn search_relevance_and_utf8_limit() {
    let mut c = Client::start();
    let long = "я".repeat(600);
    fs::write(c.root.join("А.md"), format!("Река {long}")).unwrap();
    fs::write(c.root.join("Река.md"), "Река").unwrap();
    let ranked = c.data("search_notes", json!({"query":"Река"}));
    assert_eq!(ranked["groups"][0]["path"], "Река.md");
    let named = c.data("search_notes", json!({"query":"Река","order":"Name"}));
    assert_eq!(named["groups"][0]["path"], "А.md");
    assert_eq!(c.data("search_notes", json!({"query":long}))["files"], 1);
    let error = c.call("search_notes", json!({"query":"я".repeat(2049)}));
    assert_eq!(error["isError"], true);
}
