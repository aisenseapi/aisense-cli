//! The tools against a small server of their own on loopback, so every answer a real one may give can be given here, and
//! every request it got can be read and counted afterwards.
use super::*;
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

type Reply = Box<dyn Fn(&Value) -> (u16, &'static str, String) + Send>;

struct Heard {
    path: String,
    headers: Vec<(String, String)>,
    body: Value,
}

struct Stand {
    home: String,
    heard: Arc<Mutex<Vec<Heard>>>,
}

impl Stand {
    /// A server that gives `reply` to each request it has read to the end. Status 0 closes the connection without a word.
    fn new(reply: Reply) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let home = format!("http://{}", listener.local_addr().unwrap());
        let heard = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&heard);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let (mut raw, mut piece) = (Vec::new(), [0u8; 8192]);
                let (head, body) = loop {
                    let Ok(n @ 1..) = stream.read(&mut piece) else { break (String::new(), Vec::new()) };
                    raw.extend_from_slice(&piece[..n]);
                    let Some(end) = raw.windows(4).position(|four| four == b"\r\n\r\n") else { continue };
                    let head = String::from_utf8_lossy(&raw[..end]).to_string();
                    let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse::<usize>().ok()).unwrap_or(0);
                    if raw.len() >= end + 4 + length {
                        break (head, raw[end + 4..].to_vec());
                    }
                };
                if head.is_empty() {
                    continue;
                }
                let mut lines = head.lines();
                let path = lines.next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_string();
                let headers = lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_string())).collect();
                let body = serde_json::from_slice(&body).unwrap_or_default();
                let (status, kind, words) = reply(&body);
                seen.lock().unwrap().push(Heard { path, headers, body });
                if status == 0 {
                    continue;
                }
                let more = match status {
                    429 | 503 => "Retry-After: 7\r\n",
                    307 => "Location: /elsewhere\r\n",
                    _ => "",
                };
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{more}Connection: close\r\n\r\n{words}", words.len());
            }
        });
        Self { home, heard }
    }

    /// How many times a method was asked for, or how many plain requests there were when it is empty.
    fn count(&self, method: &str) -> usize {
        self.heard.lock().unwrap().iter().filter(|call| text(&call.body, "method") == method).count()
    }
}

fn place(home: &str, copy: Option<PathBuf>, terminal: bool) -> Place {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let ends = Endpoints { api: home.to_string(), dial: Some(String::new()) };
    Place { ends, copy, folder: "no-such-folder".into(), terminal, stdin: || Ok(b"from the pipe\n".to_vec()) }
}

/// A folder of its own that goes when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("aisense-tools-{}", crate::keys::request_id().unwrap()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_string()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn the_tools() -> Value {
    json!([
        {"name": "hash_data", "title": "Hash text", "description": "Hash text with SHA-256 or MD5.", "annotations": {"readOnlyHint": true},
         "inputSchema": {"type": "object", "required": ["algorithm", "data"], "properties": {
            "algorithm": {"type": "string", "enum": ["sha256", "md5"], "description": "The hash."}, "data": {"type": "string", "description": "The text."}}}},
        {"name": "generate_uuid", "title": "Generate UUID", "description": "One random UUID.", "annotations": {"readOnlyHint": true}, "inputSchema": {"type": "object", "properties": {}}},
        {"name": "shorten_url", "title": "Shorten URL", "description": "A short link.", "annotations": {"readOnlyHint": false},
         "inputSchema": {"type": "object", "required": ["url"], "properties": {"url": {"type": "string"}}}},
        {"name": "many_kinds", "title": "Many kinds", "description": "Takes everything.", "inputSchema": {"type": "object", "properties": {
            "count": {"type": "integer", "default": 3}, "share": {"type": "number"}, "loud": {"type": "boolean"}, "tags": {"type": "array", "items": {"type": "string"}},
            "steps": {"type": "array", "items": {"type": "number"}}, "rows": {"type": "array", "items": {"type": "object"}}, "levels": {"type": "array"},
            "extra": {"type": "object"}, "any": {}, "value": {"type": ["string", "integer"]},
            "image_base64": {"type": "string"}, "storage_id": {"type": "string"}, "owner_token": {"type": "string"}, "text": {"type": "string"}}}},
    ])
}

/// An answer as the server gives it: the data, and beside it the same JSON as text in the order the tool wrote it.
fn answer(data: &str) -> String {
    let parsed: Value = serde_json::from_str(data).unwrap();
    json!({"jsonrpc": "2.0", "id": 1, "result": {"resultType": "complete", "isError": parsed.get("error").is_some(), "structuredContent": parsed, "content": [{"type": "text", "text": data}]}}).to_string()
}

/// The list, and `then` for every call of a tool and every plain request.
fn with_list(then: impl Fn(&Value) -> (u16, &'static str, String) + Send + 'static) -> Stand {
    Stand::new(Box::new(move |body| {
        if body["method"] == "tools/list" {
            (200, "application/json", json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": the_tools()}}).to_string())
        } else {
            then(body)
        }
    }))
}

fn words(line: &str) -> Vec<String> {
    line.split(' ').map(str::to_string).collect()
}

fn saved(path: &Path) -> Vec<String> {
    ["generate_uuid", "--save", path.to_str().unwrap()].map(str::to_string).to_vec()
}

fn out(said: &Said) -> String {
    String::from_utf8(said.out.clone()).unwrap()
}

fn tool(name: &str) -> Value {
    the_tools().as_array().unwrap().iter().find(|tool| tool["name"] == name).unwrap().clone()
}

fn asked(name: &str, line: &[&str]) -> Asked {
    Asked::read(&[&[name], line].concat().iter().map(|word| word.to_string()).collect::<Vec<_>>()).unwrap()
}

fn made(name: &str, line: &[&str]) -> Result<Value, String> {
    let asked = asked(name, line);
    asked.fits(&tool(name))?;
    asked.arguments(&tool(name), || Ok(b"from the pipe\n".to_vec())).map(Value::Object)
}

#[test]
fn words_become_what_the_schema_asks_for() {
    assert_eq!(
        made("many_kinds", &["count=7", "share=0.5", "loud=yes", "tags=a", "tags=b c", "steps=[1,2.5]", "rows=[{\"a\":1}]", "extra={\"b\":[2]}", "any={\"c\":3}", "value=007", "text=x=y"]).unwrap(),
        json!({"count": 7, "share": 0.5, "loud": true, "tags": ["a", "b c"], "steps": [1, 2.5], "rows": [{"a": 1}], "extra": {"b": [2]}, "any": {"c": 3}, "value": "007", "text": "x=y"})
    );
    assert_eq!(made("many_kinds", &["any=hello", "tags=[\"x\"]", "tags=y", "steps=3", "text="]).unwrap(), json!({"any": "hello", "tags": ["x", "y"], "steps": [3], "text": ""}));
    assert_eq!(made("many_kinds", &["any=12", "loud=False"]).unwrap(), json!({"any": 12, "loud": false}));
    let json = |key: &str, kind: &str| format!("{key} takes {kind}, and this is something else. A shell may have taken its quotes away: {key}=@file.json reads it from a file.");
    for (wrong, says) in [
        ("count=7.5", "count takes a whole number.".to_string()),
        ("count=many", "count takes a whole number.".to_string()),
        ("share=half", "share takes a number.".to_string()),
        ("loud=1", "loud takes true or false.".to_string()),
        ("rows=x", json("rows", "JSON in braces")),
        ("tags=[a]", json("tags", "a list")),
        ("extra=[1]", json("extra", "JSON in braces")),
        // What a tool takes as it is must not go there as words when it was meant as JSON.
        ("any={c:3}", json("any", "JSON")),
    ] {
        assert_eq!(made("many_kinds", &[wrong]).unwrap_err(), says, "{wrong}");
    }
}

#[test]
fn a_list_of_lists_is_never_guessed_at() {
    assert_eq!(made("many_kinds", &["levels=[[0,12],[33,200]]"]).unwrap(), json!({"levels": [[0, 12], [33, 200]]}));
    assert_eq!(made("many_kinds", &["levels=[12,200]"]).unwrap(), json!({"levels": [12, 200]}));
    assert_eq!(made("many_kinds", &["levels=12", "levels=200"]).unwrap(), json!({"levels": [12, 200]}));
    assert_eq!(
        made("many_kinds", &["levels=[0,12]", "levels=[33,200]"]).unwrap_err(),
        "levels is given more than once. Give the whole list in one, or one item at a time without brackets."
    );
}

#[test]
fn what_a_tool_does_not_take_is_told_before_anything_is_read() {
    for (name, line, says) in [
        ("hash_data", vec!["data=@-", "algorithm=md5", "salt=1"], "hash_data has no argument salt. It takes algorithm, data."),
        ("generate_uuid", vec!["kind=4"], "generate_uuid has no argument kind. It takes nothing."),
        ("hash_data", vec![], "hash_data needs algorithm and data. `aisense hash_data --help` says what it takes."),
        ("hash_data", vec!["data=@-"], "hash_data needs algorithm. `aisense hash_data --help` says what it takes."),
        ("many_kinds", vec!["text=@-", "any=@-"], "Standard input can be read once, and @- stands twice."),
    ] {
        assert_eq!(asked(name, &line).fits(&tool(name)).unwrap_err(), says);
    }
    assert_eq!(made("hash_data", &["data=x", "data=y", "algorithm=md5"]).unwrap_err(), "data is given twice.");
    for (line, says) in [
        ("hash_data hello", "Write hello as name=value. `aisense hash_data --help` names what it takes."),
        ("hash_data --save", "--save needs a name after it."),
        ("hash_data --get --save x", "--get needs a name after it."),
        ("hash_data --save=", "--save needs a name after it."),
        ("hash_data --save -", "--save needs a name after it."),
        ("hash_data --save a --save b", "--save is given twice."),
        ("hash_data --get=a --get b", "--get is given twice."),
        ("hash_data --out=x", "There is no option --out. What a tool takes is written name=value, and the options are --save FILE, --get FIELD, --json and --help."),
    ] {
        assert_eq!(Asked::read(&words(line)).unwrap_err(), says, "{line}");
    }
    let asked = asked("a", &["x=1", "--save=f.png", "--get", "b.0", "--json", "-h"]);
    assert_eq!((asked.save, asked.get.as_deref(), asked.json, asked.help), (Some("f.png".into()), Some("b.0"), true, true));
}

#[test]
fn a_file_goes_in_as_it_is_and_a_key_without_its_line_break() {
    let folder = Folder::new();
    let (note, key, photo, list) = (folder.file("note.txt", b"two lines\r\n\n"), folder.file("key", b"abc\r\n"), folder.file("photo", &[0xff, 0xd8, 0, 1]), folder.file("rows.json", b"\xef\xbb\xbf[{\"a\":1}]\n"));
    assert_eq!(
        made("many_kinds", &[&format!("text=@{note}"), &format!("owner_token=@{key}"), &format!("image_base64=@{photo}"), &format!("rows=@{list}"), "any=@-"]).unwrap(),
        json!({"text": "two lines\r\n\n", "owner_token": "abc", "image_base64": "/9gAAQ==", "rows": [{"a": 1}], "any": "from the pipe"})
    );
    // The same from an editor that puts a mark in front, and from `>` in Windows PowerShell 5.1.
    let wide: Vec<u8> = "\u{feff}blå\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let (marked, wide) = (folder.file("marked", b"\xef\xbb\xbfabc\n"), folder.file("wide", &wide));
    for (file, key, text) in [(marked, "abc", "\u{feff}abc\n"), (wide, "blå", "blå\r\n")] {
        assert_eq!(made("many_kinds", &[&format!("owner_token=@{file}"), &format!("text=@{file}")]).unwrap(), json!({"owner_token": key, "text": text}));
    }
    assert_eq!(made("many_kinds", &["text=@-", "image_base64=AAEC"]).unwrap(), json!({"text": "from the pipe\n", "image_base64": "AAEC"}));
    assert_eq!(made("many_kinds", &["text=@@home"]).unwrap(), json!({"text": "@home"}));
    assert_eq!(made("many_kinds", &[&format!("text=@{photo}")]).unwrap_err(), format!("{photo} is not text, and text takes text."));
    assert!(made("many_kinds", &["text=@no-such-file"]).unwrap_err().starts_with("no-such-file could not be read: "));
    assert!(made("many_kinds", &[&format!("text=@{}", folder.0.display())]).unwrap_err().contains(" could not be read: "), "a folder is no file");
}

#[test]
fn a_call_holds_so_much_and_no_more() {
    assert_eq!(read_some(std::io::repeat(1)).unwrap().len(), CALL_MAX + 1, "what has no end is left");
    assert_eq!(read_some(&b"a\r\n"[..]).unwrap(), b"a\r\n");
    let folder = Folder::new();
    let (most, large) = (folder.file("most", &vec![b'x'; CALL_MAX - 2048]), folder.file("large", &vec![b'x'; CALL_MAX + 1]));
    assert!(made("hash_data", &["algorithm=md5", &format!("data=@{most}")]).is_ok());
    assert_eq!(made("hash_data", &["algorithm=md5", &format!("data=@{large}")]).unwrap_err(), format!("{large} is more than the 256 KB a call holds."));
    let storage = " The tool also takes storage_id: POST the file to https://aisenseapi.com/services/v1/storage, and the answer has its id.";
    assert_eq!(made("many_kinds", &[&format!("image_base64=@{large}")]).unwrap_err(), format!("{large} is more than the 256 KB a call holds.{storage}"));
    // Base64 and the marks JSON puts before quotes and line breaks count as well.
    assert_eq!(made("many_kinds", &[&format!("image_base64=@{most}")]).unwrap_err(), format!("This is more than the 256 KB a call holds.{storage}"));
    let breaks = folder.file("breaks", &vec![b'\n'; CALL_MAX / 2]);
    assert!(made("hash_data", &["algorithm=md5", &format!("data=@{breaks}")]).is_err());
}

#[tokio::test]
async fn a_call_is_what_the_protocol_asks_for_and_the_list_is_fetched_once() {
    let stand = with_list(|_| (200, "application/json", answer(r#"{"sha256_hash":"2cf2","algorithm":"sha256"}"#)));
    let folder = Folder::new();
    let here = place(&stand.home, Some(folder.0.join("deep/tools.json")), false);
    let said = call(&words("hash_data algorithm=sha256 data=hello"), &here).await.unwrap();
    assert_eq!((out(&said).as_str(), &said.note, &said.wrong), ("{\"sha256_hash\":\"2cf2\",\"algorithm\":\"sha256\"}\n", &None, &None));
    assert_eq!(out(&call(&words("hash_data algorithm=sha256 data=hello --get sha256_hash"), &here).await.unwrap()), "2cf2\n");
    assert_eq!((stand.count("tools/list"), stand.count("tools/call")), (1, 2), "the copy served the second call");
    let heard = stand.heard.lock().unwrap();
    let sent = &heard[1];
    let header = |name: &str| sent.headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    assert_eq!(sent.path, "/mcp");
    assert_eq!((header("mcp-protocol-version"), header("mcp-method"), header("mcp-name"), header("content-type")), (Some(PROTOCOL), Some("tools/call"), Some("hash_data"), Some("application/json")));
    assert_eq!((header("accept"), header("user-agent")), (Some("application/json, text/event-stream"), Some(concat!("aisense/", env!("CARGO_PKG_VERSION")))));
    assert_eq!((&sent.body["jsonrpc"], &sent.body["params"]["name"], &sent.body["params"]["arguments"]), (&json!("2.0"), &json!("hash_data"), &json!({"algorithm": "sha256", "data": "hello"})));
    assert_eq!(sent.body["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"], PROTOCOL);
    assert!(heard[0].headers.iter().all(|(name, _)| name != "mcp-name"));
}

#[tokio::test]
async fn a_copy_is_never_the_reason_for_a_no() {
    let stand = with_list(|_| (200, "application/json", answer(r#"{"uuid":"x"}"#)));
    let folder = Folder::new();
    let path = folder.0.join("tools.json");
    let here = place(&stand.home, Some(path.clone()), false);
    let before_url = json!([{"name": "shorten_url", "title": "Shorten URL", "inputSchema": {"properties": {}}}]);
    let no_longer = json!([{"name": "shorten_url", "title": "Shorten URL", "inputSchema": {"required": ["gone"], "properties": {"gone": {}, "url": {"type": "string"}}}}]);
    let copy = |age: u64, from: &str, tools: &Value| json!({"at": now() - age, "from": from, "tools": tools}).to_string();
    let (line, tools) = ("shorten_url url=https://example.org", the_tools());
    for old in [
        copy(FRESH_TO_CALL, &stand.home, &tools),
        json!({"at": now() + 600, "from": stand.home, "tools": tools}).to_string(),
        copy(0, "https://example.org", &tools),
        copy(0, &stand.home, &json!([{"name": "old_tool", "inputSchema": {}}])),
        copy(0, &stand.home, &before_url),
        copy(0, &stand.home, &no_longer),
        copy(0, &stand.home, &json!([])),
        "broken".to_string(),
    ] {
        let before = stand.count("tools/list");
        std::fs::write(&path, &old).unwrap();
        call(&words(line), &here).await.unwrap();
        assert_eq!(stand.count("tools/list"), before + 1, "{old}");
        call(&words(line), &here).await.unwrap();
        assert_eq!(stand.count("tools/list"), before + 1, "and the new copy serves the next");
    }
    // A name nobody has asks once, and the answer helps.
    let before = stand.count("tools/list");
    assert_eq!(call(&words("hash a=1"), &here).await.unwrap_err(), "There is no tool hash. Did you mean hash_data?");
    assert_eq!(call(&words("Hash-Data a=1"), &here).await.unwrap_err(), "There is no tool Hash-Data. Did you mean hash_data?");
    assert_eq!(call(&words("xyz"), &here).await.unwrap_err(), "There is no tool xyz. `aisense tools` lists them, and `aisense tools <word>` finds one.");
    assert_eq!(list(&words("zebra"), &here).await.unwrap_err(), "No tool has zebra. `aisense tools` lists them all.");
    assert_eq!(stand.count("tools/list"), before + 4);
    // One who reads gets a list that is younger than the one that serves a call.
    std::fs::write(&path, copy(FRESH_TO_READ, &stand.home, &tools)).unwrap();
    call(&words(line), &here).await.unwrap();
    assert_eq!(stand.count("tools/list"), before + 4);
    call(&words("shorten_url --help"), &here).await.unwrap();
    assert_eq!(stand.count("tools/list"), before + 5);
}

#[tokio::test]
async fn without_the_service_an_old_list_is_better_than_none_for_reading_alone() {
    // Nobody can listen on port 0, and every system says so at once.
    let gone = "http://127.0.0.1:0";
    let folder = Folder::new();
    let path = folder.0.join("tools.json");
    let here = place(gone, Some(path.clone()), false);
    let nobody = "The AI SENSE API could not be reached. Check the connection and try again.";
    assert_eq!(list(&[], &here).await.unwrap_err(), nobody);
    std::fs::write(&path, json!({"at": now() - 3 * 86_400, "from": gone, "tools": the_tools()}).to_string()).unwrap();
    let said = list(&words("uuid"), &here).await.unwrap();
    assert_eq!(out(&said), "generate_uuid  Generate UUID\n");
    assert!(said.note.unwrap().ends_with(&format!("{nobody} This is the list as it was about 3 days ago.")));
    assert!(out(&call(&words("hash_data --help"), &here).await.unwrap()).starts_with("hash_data: Hash text\n"));
    assert_eq!(list(&words("zebra"), &here).await.unwrap_err(), nobody, "what an old list lacks may still be there");
    assert_eq!(call(&words("zebra --help"), &here).await.unwrap_err(), nobody);
    // A call is not made by an old list, and one that reached nobody did nothing: there is no doubt to tell of.
    assert_eq!(call(&words("shorten_url url=x"), &here).await.unwrap_err(), nobody);
    std::fs::write(&path, json!({"at": now(), "from": gone, "tools": the_tools()}).to_string()).unwrap();
    assert_eq!(call(&words("shorten_url url=x"), &here).await.unwrap_err(), nobody);
}

#[tokio::test]
async fn a_refusal_is_told_with_what_to_do_about_it() {
    for (data, says) in [
        (r#"{"error":"Unknown algorithm","fix":"Use sha256."}"#, "Unknown algorithm. Use sha256."),
        (r#"{"error":"Busy","fix":"Wait.","reason":"capacity","retry_after":1}"#, "Busy. Wait. Try again in a second."),
        (r#"{"error":"Enough for today","retry_after":40000}"#, "Enough for today. Try again in about 11 hours."),
        (r#"{"error":"red \u001b[31malert"}"#, "red \u{fffd}[31malert."),
    ] {
        let stand = with_list(move |_| (200, "application/json", answer(data)));
        let here = place(&stand.home, None, true);
        let said = call(&words("hash_data algorithm=x data=y"), &here).await.unwrap();
        assert_eq!((out(&said).as_str(), said.wrong.as_deref()), ("", Some(says)));
        // A program reads the refusal as it came, and still learns from the exit status that it is one.
        let said = call(&words("hash_data algorithm=x data=y --json"), &here).await.unwrap();
        assert_eq!((out(&said), said.wrong.as_deref()), (format!("{data}\n"), Some(says)));
    }
    let bare = r#"{"jsonrpc":"2.0","id":1,"result":{"isError":true,"content":[{"type":"text","text":"It broke"}]}}"#;
    let stand = with_list(move |_| (200, "application/json", bare.to_string()));
    assert_eq!(call(&words("generate_uuid"), &place(&stand.home, None, true)).await.unwrap().wrong.as_deref(), Some("It broke."));
}

#[tokio::test]
async fn an_answer_that_is_words_alone_is_words_and_json_is_always_json() {
    let bare = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"plain \u001b[1mwords\r\nand more"}]}}"#;
    let stand = with_list(move |_| (200, "application/json", bare.to_string()));
    let said = |line: &'static str, terminal| { let here = place(&stand.home, None, terminal); async move { out(&call(&words(line), &here).await.unwrap()) } };
    assert_eq!(said("generate_uuid", false).await, "plain \u{1b}[1mwords\r\nand more\n");
    assert_eq!(said("generate_uuid", true).await, "plain \u{fffd}[1mwords\nand more\n");
    for terminal in [false, true] {
        let json: Value = serde_json::from_str(&said("generate_uuid --json", terminal).await).unwrap();
        assert_eq!(json["content"][0]["text"], "plain \u{1b}[1mwords\r\nand more");
    }
}

#[tokio::test]
async fn a_call_is_sent_once_and_the_user_is_told_when_it_may_have_done_its_work() {
    const DOUBT: &str = " It is not known whether shorten_url did its work, and nothing is sent twice.";
    type Case = (u16, &'static str, &'static str, bool);
    const CASES: [Case; 15] = [
        (0, "", "The connection to the AI SENSE API was lost.", true),
        (200, "half an ans", "The answer could not be read.", true),
        (200, r#"{"jsonrpc":"2.0","id":2,"result":{"structuredContent":{"a":1}}}"#, "The answer could not be read.", true),
        (200, r#"{"jsonrpc":"2.0","id":1,"result":{"resultType":"task"}}"#, "The tool has not ended, and this program cannot wait for it.", true),
        (503, r#"{"jsonrpc":"2.0","id":1,"result":{"resultType":"complete","structuredContent":{"a":1}}}"#, "The service answered 503. Try again in 7 seconds.", true),
        (500, r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32603,"message":"Internal error"}}"#, "Internal error.", true),
        (502, "<html>bad gateway</html>", "The service answered 502.", true),
        (503, "<html>away</html>", "The service answered 503. Try again in 7 seconds.", true),
        (503, r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32603,"message":"Rate limit storage is unavailable"}}"#, "Rate limit storage is unavailable. Try again in 7 seconds.", false),
        (400, r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"Tool arguments must be an object"}}"#, "Tool arguments must be an object.", false),
        (400, r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32021,"message":"Missing required client capability"}}"#, "This tool needs a client that can wait for a task to end, and cannot be used from here.", false),
        (429, r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32001,"message":"Rate limit exceeded","data":{"fix":"Wait for the new day."}}}"#, "Rate limit exceeded. Wait for the new day. Try again in 7 seconds.", false),
        (429, r#"{"error":"Too many","fix":"Wait."}"#, "Too many. Wait. Try again in 7 seconds.", false),
        (413, "", "The service answered 413.", false),
        (307, "", "The service answered 307.", false),
    ];
    for (status, body, says, doubt) in CASES {
        let stand = with_list(move |_| (status, "application/json", body.to_string()));
        let folder = Folder::new();
        let path = folder.0.join("tools.json");
        let here = place(&stand.home, Some(path.clone()), false);
        let told = call(&words("shorten_url url=https://example.org"), &here).await.unwrap_err();
        assert_eq!(told, format!("{says}{}", if doubt { DOUBT } else { "" }), "{status} {body}");
        assert_eq!((stand.count("tools/call"), stand.heard.lock().unwrap().len()), (1, 2), "{status}: one list, one call and nothing else");
        assert!(path.exists(), "{status}: the copy of the list is as good as before");
        // A tool that only reads leaves nothing to wonder about.
        assert_eq!(call(&words("hash_data algorithm=md5 data=x"), &here).await.unwrap_err(), says);
    }
}

#[tokio::test]
async fn a_file_in_the_answer_is_saved_or_told_of() {
    let folder = Folder::new();
    let save = |name: &str| saved(&folder.0.join(name));
    let parts = |more: Value| json!({"jsonrpc": "2.0", "id": 1, "result": {"structuredContent": {"size": 3}, "content": [{"type": "text", "text": "{\"size\":3}"}, more]}}).to_string();
    let cases = [
        (parts(json!({"type": "image", "mimeType": "image/png", "data": "iVBO"})), "image/png, 3 bytes", &[0x89, b'P', b'N'][..]),
        (parts(json!({"type": "audio", "mimeType": "audio/wav", "data": "UklGRg=="})), "audio/wav, 4 bytes", b"RIFF"),
        (parts(json!({"type": "resource", "resource": {"uri": "x", "mimeType": "application/pdf", "blob": "JVBERi0x"}})), "application/pdf, 6 bytes", b"%PDF-1"),
        (answer(r#"{"midi_base64":"TVRoZA==","mime_type":"audio/midi","notes":5}"#), "audio/midi, 4 bytes", b"MThd"),
        (answer(r#"{"format":"hex","decoded_base64":"AAEC"}"#), "3 bytes", &[0, 1, 2]),
    ];
    for (n, (body, kind, bytes)) in cases.into_iter().enumerate() {
        let stand = with_list(move |_| (200, "application/json", body.clone()));
        let here = place(&stand.home, None, false);
        let said = call(&words("generate_uuid"), &here).await.unwrap();
        assert!(said.note.unwrap().starts_with("The answer holds a file, ") && said.wrong.is_none() && !said.out.is_empty());
        let (name, path) = (format!("{n}.bin"), folder.0.join(format!("{n}.bin")));
        let said = call(&save(&name), &here).await.unwrap();
        assert_eq!((said.note, said.wrong), (Some(format!("Saved {}, {kind}.", path.display())), None));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
    // An answer without a file, with two fields that could be one, or with one that cannot be read, is still given.
    for (n, body, says) in [
        (6, answer(r#"{"uuid":"x"}"#), "generate_uuid did its work. The answer holds no file to save."),
        (7, answer(r#"{"iv_base64":"AAEC","text_base64":"AAEC"}"#), "generate_uuid did its work. The answer holds no file to save."),
        (8, parts(json!({"type": "image", "mimeType": "image/png", "data": "no base64!"})), "generate_uuid did its work. The file in the answer could not be read."),
    ] {
        let stand = with_list(move |_| (200, "application/json", body.clone()));
        let said = call(&save(&format!("{n}.bin")), &place(&stand.home, None, false)).await.unwrap();
        assert_eq!((said.out.is_empty(), said.note, said.wrong.as_deref()), (false, None, Some(says)));
        assert!(!folder.0.join(format!("{n}.bin")).exists(), "no empty file is left behind");
    }
}

#[tokio::test]
async fn a_file_that_may_not_come_again_is_kept_without_being_asked_for() {
    let body = json!({"jsonrpc": "2.0", "id": 1, "result": {"structuredContent": {"bytes": 4}, "content": [{"type": "resource", "resource": {"mimeType": "text/plain", "blob": "b25jZQ=="}}]}}).to_string();
    let stand = with_list(move |_| (200, "application/json", body.clone()));
    let folder = Folder::new();
    let here = Place { folder: folder.0.clone(), ..place(&stand.home, None, false) };
    for name in ["shorten_url-1", "shorten_url-2"] {
        let said = call(&words("shorten_url url=x"), &here).await.unwrap();
        let path = folder.0.join(name);
        assert_eq!((said.note, said.wrong), (Some(format!("Saved {}, text/plain, 4 bytes. --save FILE gives it a name of your own.", path.display())), None));
        assert_eq!((out(&Said { out: said.out, ..Default::default() }).as_str(), std::fs::read(path).unwrap().as_slice()), ("{\"bytes\":4}\n", &b"once"[..]));
    }
    // A tool that only reads can be asked again, and one with nothing to keep leaves nothing.
    assert!(call(&words("generate_uuid"), &here).await.unwrap().note.unwrap().ends_with("Add --save FILE to keep it."));
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 2);
    // Where it cannot be kept, the answer is still given, with a word on what went wrong.
    let said = call(&words("shorten_url url=x"), &place(&stand.home, None, false)).await.unwrap();
    assert!(said.wrong.unwrap().starts_with("shorten_url did its work. ") && !said.out.is_empty());
}

#[tokio::test]
async fn nothing_is_sent_when_the_file_cannot_be_made_and_nothing_is_written_over() {
    let stand = with_list(|_| (200, "application/json", answer(r#"{"midi_base64":"TVRoZA=="}"#)));
    let folder = Folder::new();
    let here = place(&stand.home, None, false);
    let mine = folder.file("mine.mid", b"mine");
    assert_eq!(call(&saved(Path::new(&mine)), &here).await.unwrap_err(), format!("{mine} is there already, and nothing is written over. Choose another name for it."));
    assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
    let nowhere = folder.0.join("no/such/folder.mid");
    assert!(call(&saved(&nowhere), &here).await.unwrap_err().contains(" could not be written: "));
    assert_eq!(stand.count("tools/call"), 0);
}

#[tokio::test]
async fn a_file_in_storage_is_fetched_from_the_service_alone_and_never_when_its_openings_are_counted() {
    const ID: &str = "12345678-1234-4abc-8def-123456789abc";
    let folder = Folder::new();
    let save = |name: &str| saved(&folder.0.join(name));
    let stored = |link: &str, more: &str| {
        let data = format!(r#"{{"storage_url":"{link}"{more}}}"#);
        with_list(move |body| if body.is_null() { (200, "application/pdf", "%PDF-1".to_string()) } else { (200, "application/json", answer(&data)) })
    };
    let own = format!("{STORAGE}/{ID}");
    // The second is what a file too large for an answer is told as.
    for (n, more) in ["", r#","error":"The object is larger than 4 MB; fetch it from storage_url""#].into_iter().enumerate() {
        let stand = stored(&own, more);
        let said = call(&save(&format!("{n}.pdf")), &place(&stand.home, None, false)).await.unwrap();
        assert_eq!((said.note, said.wrong), (Some(format!("Saved {}, application/pdf, 6 bytes.", folder.0.join(format!("{n}.pdf")).display())), None));
        assert_eq!(said.out.is_empty(), !more.is_empty(), "what is saved is no error any longer");
        assert_eq!(std::fs::read(folder.0.join(format!("{n}.pdf"))).unwrap(), b"%PDF-1");
        assert_eq!(stand.heard.lock().unwrap().last().unwrap().path, format!("/services/v1/storage/{ID}"));
        let told = call(&words("generate_uuid"), &place(&stand.home, None, false)).await.unwrap();
        assert_eq!(told.wrong.as_deref(), (!more.is_empty()).then_some("The object is larger than 4 MB; fetch it from storage_url. --save FILE fetches it."));
    }
    let stand = stored(&own, r#","downloads_max":1,"downloads_left":1"#);
    let said = call(&save("limited"), &place(&stand.home, None, false)).await.unwrap();
    assert_eq!(said.wrong.as_deref(), Some("generate_uuid did its work. The file was not fetched back, for that would use one of the times it may be opened."));
    assert!(out(&said).contains(ID), "whoever it is for needs the link");
    assert_eq!(stand.count(""), 0);
    for other in ["https://example.org/services/v1/storage/a", "https://aisenseapi.com/login", "https://aisenseapi.com/services/v1/storage/../x", "https://aisenseapi.com/services/v1/storage/a?b", "https://aisenseapi.com/services/v1/storage/", "https://aisenseapi.com/services/v1/storageabc"] {
        let stand = stored(other, "");
        let said = call(&save("other"), &place(&stand.home, None, false)).await.unwrap();
        assert_eq!((said.wrong.as_deref(), stand.count("")), (Some("generate_uuid did its work. The answer holds no file to save."), 0), "{other}");
    }
    let stand = with_list(move |body| if body.is_null() { (404, "application/json", "{}".to_string()) } else { (200, "application/json", answer(&format!(r#"{{"storage_url":"{own}"}}"#))) });
    let said = call(&save("missing"), &place(&stand.home, None, false)).await.unwrap();
    assert_eq!(said.wrong.as_deref(), Some("generate_uuid did its work. The file could not be fetched: the service answered 404."));
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 2);
}

#[tokio::test]
async fn an_answer_with_a_key_in_it_is_never_lost_to_a_wrong_word() {
    let stand = with_list(|_| (200, "application/json", answer(r#"{"owner_token":"shown once","id":7}"#)));
    let said = call(&words("shorten_url url=x --get tokn"), &place(&stand.home, None, true)).await.unwrap();
    assert!(said.out.is_empty(), "a script must not take this for the value");
    assert_eq!(said.wrong.as_deref(), Some("The answer has no tokn. It has id, owner_token. This is all of it:\n{\"owner_token\":\"shown once\",\"id\":7}"));
}

#[tokio::test]
async fn an_answer_may_come_as_a_stream_of_events() {
    for (end, after) in [("\n", ""), ("\r\n", "data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}")] {
        let stream = format!(": hello{end}{end}event: message{end}data: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}}{end}{end}event: message{end}data: {}{end}{end}{after}{end}{end}", answer(r#"{"uuid":"x"}"#));
        let stand = with_list(move |_| (200, "text/event-stream", stream.clone()));
        assert_eq!(out(&call(&words("generate_uuid --get uuid"), &place(&stand.home, None, false)).await.unwrap()), "x\n");
    }
}

#[tokio::test]
async fn a_list_in_pages_is_read_to_its_end_or_not_at_all() {
    let pages = |last: bool| {
        Stand::new(Box::new(move |body| {
            let (tools, all) = (the_tools(), body["params"]["cursor"] == "two");
            let page = if all { json!({"tools": [tools[1], tools[2]]}) } else { json!({"tools": [tools[0]], "nextCursor": "two"}) };
            let page = if all && !last { json!({"tools": [], "nextCursor": "two"}) } else { page };
            (200, "application/json", json!({"jsonrpc": "2.0", "id": 1, "result": page}).to_string())
        }))
    };
    let folder = Folder::new();
    let path = folder.0.join("tools.json");
    let stand = pages(false);
    assert_eq!(list(&[], &place(&stand.home, Some(path.clone()), false)).await.unwrap_err(), "The service gave a list this program cannot read.");
    assert!(!path.exists());
    let stand = pages(true);
    assert_eq!(out(&list(&[], &place(&stand.home, Some(path.clone()), false)).await.unwrap()).lines().count(), 3);
    assert!(path.exists());
}

#[tokio::test]
async fn the_list_is_short_finds_by_words_and_shows_one_tool_in_full() {
    let stand = with_list(|_| (500, "", String::new()));
    let here = place(&stand.home, None, true);
    let all = list(&[], &here).await.unwrap();
    assert_eq!(out(&all), "hash_data      Hash text\ngenerate_uuid  Generate UUID\nshorten_url    Shorten URL\nmany_kinds     Many kinds\n");
    assert!(all.note.unwrap().starts_with("4 tools. "));
    assert_eq!(out(&list(&words("Text sha-256"), &here).await.unwrap()), "hash_data  Hash text\n");
    assert_eq!(list(&words("text zebra"), &here).await.unwrap_err(), "No tool has text and zebra. `aisense tools` lists them all.");
    let full = out(&list(&words("hash_data"), &here).await.unwrap());
    assert_eq!(full, out(&call(&words("hash_data data=@- --help"), &here).await.unwrap()));
    for line in ["hash_data: Hash text\n", "  algorithm  words, required\n      One of: sha256, md5\n      The hash.\n", "aisense hash_data algorithm=... data=...\n"] {
        assert!(full.contains(line), "{line} in {full}");
    }
    let kinds = out(&list(&words("many_kinds"), &here).await.unwrap());
    for line in ["  count  a whole number, 3 unless you say otherwise\n", "  any  any JSON, or words\n", "  value  words or a whole number\n", "  tags  a list\n"] {
        assert!(kinds.contains(line), "{line} in {kinds}");
    }
    assert!(out(&list(&words("generate_uuid"), &here).await.unwrap()).ends_with("It takes nothing: aisense generate_uuid\n"));
    assert_eq!(stand.count("tools/call"), 0, "help calls no tool");
}

#[test]
fn json_is_laid_out_without_touching_a_word_of_it() {
    let line = r#"{"b":1.0,"a":[1,{"c":"x, {\"y\": [2]}\\"},[],{}],"d":"blå"}"#;
    assert_eq!(indented(line), "{\n  \"b\": 1.0,\n  \"a\": [\n    1,\n    {\n      \"c\": \"x, {\\\"y\\\": [2]}\\\\\"\n    },\n    [],\n    {}\n  ],\n  \"d\": \"blå\"\n}");
    assert_eq!(serde_json::from_str::<Value>(&indented(line)).unwrap(), serde_json::from_str::<Value>(line).unwrap());
    let result = json!({"structuredContent": {"b": 1, "a": 2}, "content": [{"type": "text", "text": "{\"b\":1,\"a\":2}"}]});
    let seen = |terminal, line: &[&str]| String::from_utf8(shown(&result, &asked("x", line), terminal).unwrap()).unwrap();
    assert_eq!((seen(false, &[]).as_str(), seen(true, &["--json"]).as_str()), ("{\"b\":1,\"a\":2}\n", "{\"b\":1,\"a\":2}\n"), "the server's order");
    assert_eq!(seen(true, &[]), "{\n  \"b\": 1,\n  \"a\": 2\n}\n");
}

#[test]
fn one_field_is_printed_alone_and_a_strangers_words_cannot_steer_a_screen() {
    let result = json!({"structuredContent": {"id": "x1", "mail": [{"subject": "hi\u{1b}]0;gone\u{7}\tthere"}], "n": 5, "none": null,
        "claims": {"https://example.org/role": "admin", "a": {"b.c": 1, "b": {"d": 2}}, "x.y": {"z": 3}, "x": {"y": {"z": 4, "w": 5}}}}});
    let get = |field: &str, terminal| shown(&result, &asked("x", &["--get", field]), terminal).map(|bytes| String::from_utf8(bytes).unwrap());
    assert_eq!(get("id", false).unwrap(), "x1\n");
    assert_eq!((get("n", true).unwrap(), get("none", true).unwrap()), ("5\n".to_string(), "null\n".to_string()));
    assert_eq!(get("mail.0.subject", false).unwrap(), "hi\u{1b}]0;gone\u{7}\tthere\n", "another program gets every byte");
    assert_eq!(get("mail.0.subject", true).unwrap(), "hi\u{fffd}]0;gone\u{fffd}\tthere\n");
    assert_eq!(plain("a\u{202e}b\u{2066}c\rd æ \u{1f469}\u{200d}\u{1f52c}"), "a\u{fffd}b\u{fffd}c\u{fffd}d æ \u{1f469}\u{200d}\u{1f52c}");
    assert_eq!(get("mail.1.subject", true).unwrap_err(), "The answer has no mail.1.subject. It is a list of 1, counted from 0.");
    assert_eq!(get("token", true).unwrap_err(), "The answer has no token. It has claims, id, mail, n, none.");
    assert_eq!(get("id.x", true).unwrap_err(), "The answer has no id.x. It is a single value.");
    // A name may hold dots itself.
    assert_eq!(get("claims.https://example.org/role", false).unwrap(), "admin\n");
    assert_eq!((get("claims.a.b.c", false).unwrap(), get("claims.a.b.d", false).unwrap()), ("1\n".to_string(), "2\n".to_string()));
    assert_eq!((get("claims.x.y.z", false).unwrap(), get("claims.x.y.w", false).unwrap()), ("3\n".to_string(), "5\n".to_string()), "the longest name first");
    let json = shown(&result, &asked("x", &["--get=id", "--json"]), true).unwrap();
    assert_eq!(json, b"\"x1\"\n");
}

#[test]
fn a_time_to_wait_is_told_in_words() {
    for (seconds, says) in [(1, " Try again in a second."), (119, " Try again in 119 seconds."), (120, " Try again in 2 minutes."), (7199, " Try again in 120 minutes."), (7200, " Try again in about 2 hours."), (86_400, " Try again in about 24 hours.")] {
        assert_eq!(later(Some(seconds)), says);
    }
    assert_eq!((later(None).as_str(), about(0).as_str(), about(172_800).as_str()), ("", "a minute", "about 2 days"));
}
