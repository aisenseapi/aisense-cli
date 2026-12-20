//! The tools of the AI SENSE MCP server as commands. The program knows none of them by itself. It asks the server for the
//! list, keeps a copy for a day, and turns `name=value` into what the tool's own schema asks for. A tool that is new on the
//! server is a new command here, with no new program. The server judges every call by its own schema, so a copy can never
//! make a call wrong, and it is never the reason for a no: what it lacks is looked for on the server first.
use crate::control::{self, Endpoints};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Map, Value};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(test)]
mod tests;

const PROTOCOL: &str = "2026-07-28";
/// How long the copy of the list serves a call, which the server judges anyway.
const FRESH_TO_CALL: u64 = 24 * 3600;
/// How long it serves one who reads about the tools, as nothing sets an old word right there. The server says the same.
const FRESH_TO_READ: u64 = 300;
/// Where the service keeps a file, followed by its id.
const STORAGE: &str = "https://aisenseapi.com/services/v1/storage";
/// The server takes no larger call, counted in bytes with everything in it.
const CALL_MAX: usize = 256 * 1024;
/// More than the largest file one address may keep in Storage.
const ANSWER_MAX: usize = 100 * 1024 * 1024;
const WIDTH: usize = 96;

/// What goes to standard output, a word beside it on standard error, and what went wrong although there is an answer. An
/// answer is always given in full: it may hold a key that is shown once.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub out: Vec<u8>,
    pub note: Option<String>,
    pub wrong: Option<String>,
}

/// Where the program stands: the service, its copy of the list, the folder for a file that was given no name, and whether
/// a person reads the answer.
pub struct Place {
    pub ends: Endpoints,
    pub copy: Option<PathBuf>,
    pub folder: PathBuf,
    pub terminal: bool,
    pub stdin: fn() -> std::io::Result<Vec<u8>>,
}

/// The folder each system keeps for what can be fetched again.
pub fn copy_file() -> Option<PathBuf> {
    let folder = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let caches = if cfg!(windows) {
        folder("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        folder("HOME").map(|home| home.join("Library/Caches"))
    } else {
        folder("XDG_CACHE_HOME").or_else(|| folder("HOME").map(|home| home.join(".cache")))
    };
    caches.map(|caches| caches.join("aisense").join("tools.json"))
}

/// What is read stops one byte past what a call holds, also where there is no end to it.
pub fn read_some(from: impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    from.take(CALL_MAX as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `aisense tools [word ...]`: every tool, those that have all the words, or one tool in full when its name is given.
pub async fn list(words: &[String], place: &Place) -> Result<Said, String> {
    let wanted: Vec<String> = words.iter().map(|word| word.to_lowercase()).collect();
    let has_all = |tool: &&Value| {
        let all = format!("{} {} {}", text(tool, "name"), text(tool, "title"), text(tool, "description")).to_lowercase();
        wanted.iter().all(|word| all.contains(word.as_str()))
    };
    let (tools, old) = Server::new(place)?.tools_to_read(|tools| tools.iter().any(|tool| has_all(&tool))).await?;
    if let Some(tool) = words.first().filter(|_| words.len() == 1).and_then(|word| find(&tools, word)) {
        return Ok(Said { out: help(tool).into_bytes(), note: old, wrong: None });
    }
    let chosen: Vec<&Value> = tools.iter().filter(has_all).collect();
    if chosen.is_empty() {
        return Err(format!("No tool has {}. `aisense tools` lists them all.", words.join(" and ")));
    }
    let wide = chosen.iter().map(|tool| text(tool, "name").len()).max().unwrap_or(0);
    let lines: String = chosen.iter().map(|tool| format!("{:wide$}  {}\n", plain(text(tool, "name")), plain(text(tool, "title")))).collect();
    let count = if chosen.len() == 1 { "1 tool".to_string() } else { format!("{} tools", chosen.len()) };
    let more = format!("{count}. `aisense <tool> --help` says what a tool takes, and `aisense tools <word>` finds one.");
    Ok(Said { out: lines.into_bytes(), note: Some(old.map_or(more.clone(), |old| format!("{more}\n{old}"))), wrong: None })
}

/// `aisense <tool> name=value ...`
pub async fn call(words: &[String], place: &Place) -> Result<Said, String> {
    let asked = Asked::read(words)?;
    let server = Server::new(place)?;
    if asked.help {
        let (tools, old) = server.tools_to_read(|tools| find(tools, &asked.tool).is_some()).await?;
        let tool = find(&tools, &asked.tool).ok_or_else(|| asked.no_such_tool(&tools))?;
        return Ok(Said { out: help(tool).into_bytes(), note: old, wrong: None });
    }
    let fits = |tools: &[Value]| find(tools, &asked.tool).is_some_and(|tool| asked.fits(tool).is_ok());
    let tools = server.tools(FRESH_TO_CALL, fits).await.map_err(Fault::words)?;
    let tool = find(&tools, &asked.tool).ok_or_else(|| asked.no_such_tool(&tools))?;
    asked.fits(tool)?;
    if let Some(path) = &asked.save {
        // A name that cannot be used is told while nothing is done yet.
        create(path).map_err(|error| unwritten(path, &error))?;
        let _ = std::fs::remove_file(path);
    }
    let mut params = Map::new();
    params.insert("name".into(), asked.tool.clone().into());
    params.insert("arguments".into(), Value::Object(asked.arguments(tool, place.stdin)?));
    let result = match server.ask("tools/call", Some(&asked.tool), params).await {
        Ok(result) => result,
        // A call is sent once. One that nobody answered may still have done its work, and the user has to know.
        Err(Fault::Silent(words)) if tool["annotations"]["readOnlyHint"] != true => {
            return Err(format!("{words} It is not known whether {} did its work, and nothing is sent twice.", asked.tool));
        }
        Err(fault) => return Err(fault.words()),
    };
    let data = &result["structuredContent"];
    // A file that may be opened a number of times is for whoever gets the link, so it is never fetched here.
    let limited = !data["downloads_left"].is_null();
    let stored = text(data, "storage_url").strip_prefix(STORAGE).and_then(|rest| rest.strip_prefix('/')).filter(|id| !limited && is_id(id));
    if result["isError"] == true {
        // A file too large to come inside an answer is told as an error with its place.
        if let (Some(path), Some(id)) = (&asked.save, stored) {
            let (kind, bytes) = server.fetch(id).await?;
            return Ok(Said { note: Some(save(path, &kind, &bytes)?), ..Default::default() });
        }
        let out = if asked.json { format!("{}\n", in_one_line(&result)).into_bytes() } else { Vec::new() };
        let way = if stored.is_some() { " --save FILE fetches it." } else { "" };
        return Ok(Said { out, note: None, wrong: Some(refusal(&result) + way) });
    }
    let files = files(&result);
    let mut said = match shown(&result, &asked, place.terminal) {
        Ok(out) => Said { out, ..Default::default() },
        Err(words) => Said { wrong: Some(format!("{words} This is all of it:\n{}", plain(&in_one_line(&result)))), ..Default::default() },
    };
    let (path, named) = match (&asked.save, files.first()) {
        (Some(path), _) => (path.clone(), ""),
        (None, None) => return Ok(said),
        (None, Some(file)) if tool["annotations"]["readOnlyHint"] == true => {
            said.note = Some(format!("The answer holds a file, {}, about {} bytes. Add --save FILE to keep it.", plain(&file.kind), file.data.len() / 4 * 3));
            return Ok(said);
        }
        // Any other tool may have given its file for the only time, so it is kept without being asked for.
        (None, Some(_)) => (unused(&place.folder, &asked.tool), " --save FILE gives it a name of your own."),
    };
    let saved = match (files.as_slice(), stored) {
        ([file, rest @ ..], _) => STANDARD.decode(&file.data).map_err(|_| "The file in the answer could not be read.".to_string()).and_then(|bytes| {
            let more = if rest.is_empty() { String::new() } else { format!(" It is the first of {} files in the answer.", rest.len() + 1) };
            save(&path, &file.kind, &bytes).map(|words| words + &more + named)
        }),
        ([], Some(id)) => server.fetch(id).await.and_then(|(kind, bytes)| save(&path, &kind, &bytes)),
        ([], None) if limited => Err("The file was not fetched back, for that would use one of the times it may be opened.".to_string()),
        ([], None) => Err("The answer holds no file to save.".to_string()),
    };
    match saved {
        Ok(words) => said.note = Some(words),
        Err(words) => said.wrong = Some(said.wrong.map_or(format!("{} did its work. {words}", asked.tool), |before| format!("{words}\n{before}"))),
    }
    Ok(said)
}

/// An id as Storage makes them, with nothing in it that could lead to another place.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// A name in the folder that nothing has yet.
fn unused(folder: &Path, tool: &str) -> PathBuf {
    (1..).map(|n| folder.join(format!("{tool}-{n}"))).find(|path| !path.exists()).unwrap_or_default()
}

/// A file that is there already is never written over.
fn create(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)
}

fn unwritten(path: &Path, error: &std::io::Error) -> String {
    match error.kind() {
        ErrorKind::AlreadyExists => format!("{} is there already, and nothing is written over. Choose another name for it.", path.display()),
        kind => format!("{} could not be written: {kind}.", path.display()),
    }
}

fn save(path: &Path, kind: &str, bytes: &[u8]) -> Result<String, String> {
    let mut file = create(path).map_err(|error| unwritten(path, &error))?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(unwritten(path, &error));
    }
    let kind = if kind.is_empty() { String::new() } else { format!("{}, ", plain(kind)) };
    Ok(format!("Saved {}, {kind}{} bytes.", path.display(), bytes.len()))
}

/// One call as it was typed.
#[derive(Debug, Default, PartialEq)]
struct Asked {
    tool: String,
    pairs: Vec<(String, String)>,
    save: Option<PathBuf>,
    get: Option<String>,
    json: bool,
    help: bool,
}

impl Asked {
    fn read(words: &[String]) -> Result<Self, String> {
        let mut words = words.iter();
        let mut asked = Asked { tool: words.next().cloned().unwrap_or_default(), ..Default::default() };
        while let Some(word) = words.next() {
            if word == "-h" || word == "--help" {
                asked.help = true;
            } else if word == "--json" {
                asked.json = true;
            } else if let Some(option) = word.strip_prefix("--") {
                let (name, given) = match option.split_once('=') {
                    Some((name, value)) => (name, Some(value.to_string())),
                    None => (option, None),
                };
                if !["save", "get"].contains(&name) {
                    return Err(format!("There is no option --{name}. What a tool takes is written name=value, and the options are --save FILE, --get FIELD, --json and --help."));
                }
                let next = |words: &mut std::slice::Iter<String>| words.next().filter(|word| !word.starts_with("--")).cloned();
                let value = given.or_else(|| next(&mut words)).filter(|value| !value.is_empty() && value != "-").ok_or_else(|| format!("--{name} needs a name after it."))?;
                let twice = if name == "save" { asked.save.replace(value.into()).is_some() } else { asked.get.replace(value).is_some() };
                if twice {
                    return Err(format!("--{name} is given twice."));
                }
            } else if let Some((name, value)) = word.split_once('=') {
                asked.pairs.push((name.to_string(), value.to_string()));
            } else {
                return Err(format!("Write {word} as name=value. `aisense {} --help` names what it takes.", asked.tool));
            }
        }
        Ok(asked)
    }

    fn no_such_tool(&self, tools: &[Value]) -> String {
        let part = self.tool.to_lowercase().replace('-', "_");
        let near: Vec<&str> = tools.iter().map(|tool| text(tool, "name")).filter(|name| name.contains(&part)).take(5).collect();
        let hint = if near.is_empty() { "`aisense tools` lists them, and `aisense tools <word>` finds one.".to_string() } else { format!("Did you mean {}?", near.join(", ")) };
        format!("There is no tool {}. {hint}", self.tool)
    }

    /// Whether the names are the tool's own and none is missing, before any file is read and anything is waited for.
    fn fits(&self, tool: &Value) -> Result<(), String> {
        let name = &self.tool;
        let known = takes(tool);
        if let Some((key, _)) = self.pairs.iter().find(|(key, _)| !known.contains_key(key)) {
            let all = if known.is_empty() { "It takes nothing.".to_string() } else { format!("It takes {}.", known.keys().cloned().collect::<Vec<_>>().join(", ")) };
            return Err(format!("{name} has no argument {key}. {all}"));
        }
        let missing: Vec<&str> = required(tool).into_iter().filter(|key| !self.pairs.iter().any(|(given, _)| given == key)).collect();
        if !missing.is_empty() {
            return Err(format!("{name} needs {}. `aisense {name} --help` says what it takes.", missing.join(" and ")));
        }
        if self.pairs.iter().filter(|(_, raw)| raw == "@-").count() > 1 {
            return Err("Standard input can be read once, and @- stands twice.".to_string());
        }
        Ok(())
    }

    /// The arguments as the tool's schema has them. What only the server can judge is left to the server.
    fn arguments(&self, tool: &Value, stdin: fn() -> std::io::Result<Vec<u8>>) -> Result<Map<String, Value>, String> {
        let known = takes(tool);
        let mut given: Map<String, Value> = Map::new();
        for (key, raw) in &self.pairs {
            let schema = &known[key];
            let words = content(key, raw, tool, schema, stdin)?;
            let one_by_one = kinds(schema).first() == Some(&"array") && !words.trim_start().starts_with('[');
            let value = if one_by_one { typed(key, &words, &schema["items"])? } else { typed(key, &words, schema)? };
            match (given.get_mut(key), one_by_one) {
                (None, true) => drop(given.insert(key.clone(), Value::Array(vec![value]))),
                (None, false) => drop(given.insert(key.clone(), value)),
                (Some(Value::Array(have)), true) => have.push(value),
                // Two lists could be one list in two parts or two items that are lists, and only the user knows.
                (Some(Value::Array(_)), false) => return Err(format!("{key} is given more than once. Give the whole list in one, or one item at a time without brackets.")),
                _ => return Err(format!("{key} is given twice.")),
            }
        }
        // The rest of the call, with its method and its versions, is well under a kilobyte.
        if Value::Object(given.clone()).to_string().len() + 1024 > CALL_MAX {
            return Err(too_large("This", tool));
        }
        Ok(given)
    }
}

fn takes(tool: &Value) -> &Map<String, Value> {
    static NONE: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);
    tool["inputSchema"]["properties"].as_object().unwrap_or(&NONE)
}

fn required(tool: &Value) -> Vec<&str> {
    tool["inputSchema"]["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

fn too_large(what: &str, tool: &Value) -> String {
    let way = if takes(tool).contains_key("storage_id") {
        format!(" The tool also takes storage_id: POST the file to {STORAGE}, and the answer has its id.")
    } else {
        String::new()
    };
    format!("{what} is more than the {} KB a call holds.{way}", CALL_MAX / 1024)
}

/// The words of one argument: as they were typed, or what a file or standard input holds when they begin with @.
fn content(key: &str, raw: &str, tool: &Value, schema: &Value, stdin: fn() -> std::io::Result<Vec<u8>>) -> Result<String, String> {
    let Some(path) = raw.strip_prefix('@') else { return Ok(raw.to_string()) };
    if path.starts_with('@') {
        return Ok(path.to_string());
    }
    let name = if path == "-" { "Standard input" } else { path };
    let read = if path == "-" { stdin() } else { std::fs::File::open(path).and_then(read_some) };
    let bytes = read.map_err(|error| format!("{name} could not be read: {}.", error.kind()))?;
    if bytes.len() > CALL_MAX {
        return Err(too_large(name, tool));
    }
    if key.ends_with("_base64") {
        return Ok(STANDARD.encode(bytes));
    }
    let words = decoded(bytes).ok_or_else(|| format!("{name} is not text, and {key} takes text."))?;
    // A key or an id is one line, and an editor or `echo` ends it with a line break that is no part of it. Some put a mark
    // in front of a file, which is no part of a key or of JSON either. Text is left as it is, to the last byte.
    let unmarked = words.trim_start_matches('\u{feff}');
    if matches!(key.rsplit('_').next(), Some("token" | "id" | "receipt" | "key" | "secret")) {
        return Ok(unmarked.trim_end_matches(['\r', '\n']).to_string());
    }
    Ok(if kinds(schema).contains(&"string") { words } else { unmarked.to_string() })
}

/// The text of a file. What Windows PowerShell 5.1 writes with `> file` is UTF-16, and begins as no other text does.
fn decoded(bytes: Vec<u8>) -> Option<String> {
    match bytes.as_slice() {
        [0xff, 0xfe, rest @ ..] if rest.len() % 2 == 0 => {
            let pairs: Vec<u16> = rest.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
            String::from_utf16(&pairs).ok()
        }
        _ => String::from_utf8(bytes).ok(),
    }
}

fn kinds(schema: &Value) -> Vec<&str> {
    match &schema["type"] {
        Value::String(kind) => vec![kind],
        Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn typed(key: &str, raw: &str, schema: &Value) -> Result<Value, String> {
    let kinds = kinds(schema);
    // Words are words where the tool takes them, so that a leading zero is never lost to a number.
    if kinds.contains(&"string") {
        return Ok(raw.into());
    }
    let raw = raw.trim();
    let parsed = serde_json::from_str::<Value>(raw).ok();
    let kind = kinds.first().copied().unwrap_or_default();
    match (kind, parsed) {
        ("integer", Some(value)) if value.is_i64() || value.is_u64() => Ok(value),
        ("number", Some(value)) if value.is_number() => Ok(value),
        ("boolean", _) if ["true", "yes"].contains(&raw.to_ascii_lowercase().as_str()) => Ok(true.into()),
        ("boolean", _) if ["false", "no"].contains(&raw.to_ascii_lowercase().as_str()) => Ok(false.into()),
        ("array", Some(value @ Value::Array(_))) | ("object", Some(value @ Value::Object(_))) => Ok(value),
        ("integer" | "number" | "boolean", _) => Err(format!("{key} takes {}.", kind_in_words(schema))),
        ("array" | "object", _) => Err(broken(key, kind_in_words(schema))),
        // A tool that takes anything gets JSON where the words are JSON, and the words themselves where they are not.
        (_, Some(value)) => Ok(value),
        (_, None) if raw.starts_with(['{', '[']) => Err(broken(key, "JSON".to_string())),
        (_, None) => Ok(raw.into()),
    }
}

fn broken(key: &str, kind: String) -> String {
    format!("{key} takes {kind}, and this is something else. A shell may have taken its quotes away: {key}=@file.json reads it from a file.")
}

/// The answer as JSON in the server's own order, laid out for a person or on one line, or one field of it alone.
fn shown(result: &Value, asked: &Asked, terminal: bool) -> Result<Vec<u8>, String> {
    let data = &result["structuredContent"];
    let Some(field) = &asked.get else {
        return Ok(match words(result) {
            // An answer that is words alone is printed as words, unless JSON is asked for.
            Some(words) if data.is_null() && !asked.json => format!("{}\n", if terminal { plain(words) } else { words.to_string() }),
            _ if terminal && !asked.json => format!("{}\n", indented(&in_one_line(result))),
            _ => format!("{}\n", in_one_line(result)),
        }
        .into_bytes());
    };
    let found = reach(data, field).ok_or_else(|| {
        // The furthest place the words do lead to says what it has.
        let place = field.rmatch_indices('.').find_map(|(dot, _)| reach(data, &field[..dot])).unwrap_or(data);
        let has = match place {
            Value::Object(fields) => format!("It has {}.", fields.keys().cloned().collect::<Vec<_>>().join(", ")),
            Value::Array(items) => format!("It is a list of {}, counted from 0.", items.len()),
            _ => "It is a single value.".to_string(),
        };
        format!("The answer has no {field}. {}", plain(&has))
    })?;
    // A value goes to another program as it is. On a screen, what a stranger wrote must not steer the terminal.
    Ok(match found {
        Value::String(words) if terminal && !asked.json => format!("{}\n", plain(words)),
        Value::String(words) if !asked.json => format!("{words}\n"),
        other => format!("{other}\n"),
    }
    .into_bytes())
}

/// The value that `a.b.0` leads to. A name may hold dots itself, as that of a JWT claim does, so the longest goes first.
fn reach<'a>(at: &'a Value, field: &str) -> Option<&'a Value> {
    let step = |name: &str| match at {
        Value::Array(items) => name.parse::<usize>().ok().and_then(|n| items.get(n)),
        _ => at.get(name),
    };
    step(field).or_else(|| field.rmatch_indices('.').find_map(|(dot, _)| reach(step(&field[..dot])?, &field[dot + 1..])))
}

/// The answer as one line of JSON. The text beside the data is the same JSON, in the order the tool wrote it. An answer
/// with no data is given as it came.
fn in_one_line(result: &Value) -> String {
    let data = &result["structuredContent"];
    match words(result) {
        _ if data.is_null() => result.to_string(),
        Some(words) if serde_json::from_str::<Value>(words).is_ok_and(|same| &same == data) => words.to_string(),
        _ => data.to_string(),
    }
}

fn words(result: &Value) -> Option<&str> {
    result["content"].as_array().into_iter().flatten().find(|part| part["type"] == "text").map(|part| text(part, "text"))
}

struct File {
    kind: String,
    data: String,
}

/// Pictures, sound and other files in an answer, or the one field of it that holds a file, such as midi_base64.
fn files(result: &Value) -> Vec<File> {
    let file = |kind: &Value, data: &Value| Some(File { kind: kind.as_str().unwrap_or_default().into(), data: data.as_str()?.into() });
    let parts = result["content"].as_array().into_iter().flatten();
    let files: Vec<File> = parts
        .filter_map(|part| match text(part, "type") {
            "image" | "audio" => file(&part["mimeType"], &part["data"]),
            "resource" => file(&part["resource"]["mimeType"], &part["resource"]["blob"]),
            _ => None,
        })
        .collect();
    let data = &result["structuredContent"];
    let fields: Vec<&Value> = data.as_object().into_iter().flatten().filter(|(key, _)| key.ends_with("_base64")).map(|(_, value)| value).collect();
    match fields.as_slice() {
        [one] if files.is_empty() => file(&data["mime_type"], one).into_iter().collect(),
        _ => files,
    }
}

/// What a tool said went wrong and what to do about it.
fn refusal(result: &Value) -> String {
    let data = &result["structuredContent"];
    let error = data["error"].as_str().or(words(result)).unwrap_or("The tool gave no reason");
    let told = control::sentences(error, text(data, "fix"));
    plain(&(told + &later(data["retry_after"].as_u64())))
}

fn later(seconds: Option<u64>) -> String {
    match seconds {
        None => String::new(),
        Some(1) => " Try again in a second.".to_string(),
        Some(n) if n < 120 => format!(" Try again in {n} seconds."),
        Some(n) => format!(" Try again in {}.", about(n)),
    }
}

fn about(seconds: u64) -> String {
    match seconds {
        0..120 => "a minute".to_string(),
        120..7200 => format!("{} minutes", seconds.div_ceil(60)),
        7200..172_800 => format!("about {} hours", (seconds + 1800) / 3600),
        _ => format!("about {} days", (seconds + 43_200) / 86_400),
    }
}

/// A tool in full: what it does, and each argument with its kind, its choices and its words.
fn help(tool: &Value) -> String {
    let name = plain(text(tool, "name"));
    let mut out = format!("{name}: {}\n\n{}\n", plain(text(tool, "title")), wrapped(&plain(text(tool, "description")), 0));
    let (known, required) = (takes(tool), required(tool));
    if known.is_empty() {
        return format!("{out}\nIt takes nothing: aisense {name}\n");
    }
    out += "\nWhat it takes, each written name=value:\n";
    let (first, second): (Vec<_>, Vec<_>) = known.iter().partition(|(key, _)| required.contains(&key.as_str()));
    for (key, schema) in first.iter().chain(&second) {
        let need = if required.contains(&key.as_str()) {
            ", required".to_string()
        } else if schema["default"].is_null() {
            String::new()
        } else {
            format!(", {} unless you say otherwise", plain(&schema["default"].to_string()))
        };
        out += &format!("\n  {}  {}{need}\n", plain(key), kind_in_words(schema));
        if let Some(choices) = schema["enum"].as_array() {
            let choices: Vec<String> = choices.iter().map(|choice| choice.as_str().map_or_else(|| choice.to_string(), str::to_string)).collect();
            out += &format!("{}\n", wrapped(&plain(&format!("One of: {}", choices.join(", "))), 6));
        }
        if !text(schema, "description").is_empty() {
            out += &format!("{}\n", wrapped(&plain(text(schema, "description")), 6));
        }
    }
    let needs: String = required.iter().map(|key| format!(" {}=...", plain(key))).collect();
    out + &format!("\naisense {name}{needs}\n\n")
        + "name=@file takes the value from a file, which also keeps a key out of the shell's history, and name=@- from\n\
           standard input. A list can be given as the same name more than once. --save FILE keeps a file from the answer,\n\
           --get FIELD prints one field alone, and --json prints the answer on one line, also when it is a refusal.\n"
}

fn kind_in_words(schema: &Value) -> String {
    let words = |kind: &&str| match *kind {
        "string" => "words",
        "integer" => "a whole number",
        "number" => "a number",
        "boolean" => "true or false",
        "array" => "a list",
        "object" => "JSON in braces",
        _ => "a value",
    };
    match kinds(schema).as_slice() {
        [] => "any JSON, or words".to_string(),
        kinds => kinds.iter().map(words).collect::<Vec<_>>().join(" or "),
    }
}

fn find<'a>(tools: &'a [Value], name: &str) -> Option<&'a Value> {
    tools.iter().find(|tool| text(tool, "name") == name)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// Words from the net as they may stand on a screen: nothing in them can move the cursor, change its colors or turn the
/// direction of what stands beside them.
fn plain(words: &str) -> String {
    let steers = |c: char| (c.is_control() && c != '\n' && c != '\t') || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    words.replace("\r\n", "\n").chars().map(|c| if steers(c) { '\u{fffd}' } else { c }).collect()
}

fn wrapped(words: &str, margin: usize) -> String {
    let mut lines = vec![String::new()];
    for word in words.split_whitespace() {
        let line = lines.last_mut().expect("there is always a line");
        if line.is_empty() {
            *line = word.to_string();
        } else if margin + line.chars().count() + 1 + word.chars().count() > WIDTH {
            lines.push(word.to_string());
        } else {
            *line += " ";
            *line += word;
        }
    }
    lines.iter().map(|line| format!("{}{line}", " ".repeat(margin))).collect::<Vec<_>>().join("\n")
}

/// Valid JSON on one line, laid out over several. Order and numbers stay as the server wrote them.
fn indented(json: &str) -> String {
    let (mut out, mut depth, mut quoted, mut escaped) = (String::new(), 0usize, false, false);
    let mut letters = json.chars().peekable();
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    };
    while let Some(c) = letters.next() {
        if quoted {
            out.push(c);
            (quoted, escaped) = (escaped || c != '"', !escaped && c == '\\');
            continue;
        }
        match c {
            '"' => {
                quoted = true;
                out.push(c);
            }
            '{' | '[' => {
                out.push(c);
                while letters.peek().is_some_and(|next| next.is_whitespace()) {
                    letters.next();
                }
                if letters.peek().is_some_and(|next| matches!(next, '}' | ']')) {
                    out.extend(letters.next());
                } else {
                    depth += 1;
                    line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                line(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}

/// Why a call came to nothing, so that the one who asked knows whether it may have done its work.
#[derive(Debug)]
enum Fault {
    /// Nothing was done: nobody was reached, or the service said no before any tool ran.
    Undone(String),
    /// It was sent, and no answer came that can be read.
    Silent(String),
}

impl Fault {
    fn words(self) -> String {
        match self {
            Fault::Undone(words) | Fault::Silent(words) => words,
        }
    }
}

struct Answer {
    status: u16,
    wait: Option<u64>,
    kind: String,
    bytes: Vec<u8>,
}

/// The MCP server, over plain HTTP requests: no session, no key and nothing kept between two calls but the list.
struct Server<'a> {
    place: &'a Place,
    http: reqwest::Client,
}

impl<'a> Server<'a> {
    fn new(place: &'a Place) -> Result<Self, String> {
        let local = place.ends.dial.is_some();
        let http = reqwest::Client::builder()
            .https_only(!local)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(10))
            // Some tools wait up to 25 seconds for something to happen, and a few work for a while.
            .timeout(Duration::from_secs(100))
            .user_agent(concat!("aisense/", env!("CARGO_PKG_VERSION")));
        // A network may want a proxy on the way out, and nothing on this machine is reached through one.
        let http = if local { http.no_proxy() } else { http };
        Ok(Self { place, http: http.build().map_err(|_| "The HTTP client could not start.".to_string())? })
    }

    fn home(&self) -> &str {
        &self.place.ends.api
    }

    /// The tools, from the copy while it is fresh and has what the command asks for, and else from the server.
    async fn tools(&self, fresh: u64, fits: impl Fn(&[Value]) -> bool) -> Result<Vec<Value>, Fault> {
        if let Some((_, tools)) = self.read_copy().filter(|(age, tools)| *age < fresh && fits(tools)) {
            return Ok(tools);
        }
        let tools = self.fetch_tools().await?;
        self.write_copy(&tools);
        Ok(tools)
    }

    /// For reading about the tools an old list that has the answer is better than none, with a word on how old it is.
    async fn tools_to_read(&self, fits: impl Fn(&[Value]) -> bool) -> Result<(Vec<Value>, Option<String>), String> {
        let fault = match self.tools(FRESH_TO_READ, &fits).await {
            Ok(tools) => return Ok((tools, None)),
            Err(fault) => fault.words(),
        };
        let Some((age, tools)) = self.read_copy().filter(|(_, tools)| fits(tools)) else { return Err(fault) };
        Ok((tools, Some(format!("{fault} This is the list as it was {} ago.", about(age)))))
    }

    async fn fetch_tools(&self) -> Result<Vec<Value>, Fault> {
        let (mut tools, mut cursor) = (Vec::new(), Value::Null);
        for _ in 0..50 {
            let mut params = Map::new();
            if !cursor.is_null() {
                params.insert("cursor".into(), cursor);
            }
            let mut page = self.ask("tools/list", None, params).await?;
            match page["tools"].take() {
                Value::Array(more) => tools.extend(more),
                _ => break,
            }
            cursor = page["nextCursor"].take();
            if cursor.is_null() && !tools.is_empty() {
                return Ok(tools);
            }
        }
        Err(Fault::Undone("The service gave a list this program cannot read.".to_string()))
    }

    fn read_copy(&self) -> Option<(u64, Vec<Value>)> {
        let mut copy: Value = serde_json::from_slice(&std::fs::read(self.place.copy.as_ref()?).ok()?).ok()?;
        // A copy from a time that has not come is one whose age nobody knows.
        let age = now().checked_sub(copy["at"].as_u64()?)?;
        if copy["from"] != self.home() {
            return None;
        }
        match copy["tools"].take() {
            Value::Array(tools) if !tools.is_empty() => Some((age, tools)),
            _ => None,
        }
    }

    /// A copy that cannot be written only means that the next command asks the server again.
    fn write_copy(&self, tools: &[Value]) {
        let Some(path) = &self.place.copy else { return };
        let Some(folder) = path.parent() else { return };
        let part = path.with_extension(format!("{}.part", std::process::id()));
        let words = json!({"at": now(), "from": self.home(), "tools": tools}).to_string();
        let written = std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&part, words)).and_then(|()| std::fs::rename(&part, path));
        if written.is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }

    async fn ask(&self, method: &str, name: Option<&str>, mut params: Map<String, Value>) -> Result<Value, Fault> {
        params.insert(
            "_meta".into(),
            json!({
                "io.modelcontextprotocol/protocolVersion": PROTOCOL,
                "io.modelcontextprotocol/clientInfo": {"name": "aisense", "version": env!("CARGO_PKG_VERSION")},
                "io.modelcontextprotocol/clientCapabilities": {},
            }),
        );
        let mut request = self
            .http
            .post(format!("{}/mcp", self.home()))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL)
            .header("Mcp-Method", method)
            .body(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string());
        if let Some(name) = name {
            request = request.header("Mcp-Name", name);
        }
        let Answer { status, wait, bytes, .. } = self.answer(request).await?;
        let mut answer = read(&bytes).unwrap_or_default();
        if status == 200 && answer["id"] == 1 && answer["result"].is_object() {
            let whole = matches!(answer["result"]["resultType"].as_str(), None | Some("complete"));
            return if whole { Ok(answer["result"].take()) } else { Err(Fault::Silent("The tool has not ended, and this program cannot wait for it.".to_string())) };
        }
        // A refusal of the call is JSON-RPC's, with a code and a message. One before it has the shape of the API's own.
        let error = &answer["error"];
        if error["code"] == -32021 {
            return Err(Fault::Undone("This tool needs a client that can wait for a task to end, and cannot be used from here.".to_string()));
        }
        let words = error["message"].as_str().or(error.as_str()).unwrap_or_default();
        let fix = answer["fix"].as_str().or(error["data"]["fix"].as_str()).unwrap_or_default();
        let told = match status {
            _ if !words.is_empty() => plain(&control::sentences(words, fix)),
            200..=299 => "The answer could not be read.".to_string(),
            _ => format!("The service answered {status}."),
        };
        let told = told + &later(wait);
        // The service itself says no before any tool runs, with a reason, also when it is busy. An answer that cannot be
        // read, or a fault inside the service, leaves it open what was done.
        let undone = match status {
            200..=299 | 503 => !words.is_empty(),
            300..=499 => true,
            _ => false,
        };
        Err(if undone { Fault::Undone(told) } else { Fault::Silent(told) })
    }

    /// A file the answer pointed to, in this service's own Storage.
    async fn fetch(&self, id: &str) -> Result<(String, Vec<u8>), String> {
        let request = self.http.get(format!("{}/services/v1/storage/{id}", self.home())).timeout(Duration::from_secs(900));
        let answer = self.answer(request).await.map_err(Fault::words)?;
        if answer.status == 200 {
            Ok((answer.kind, answer.bytes))
        } else {
            Err(format!("The file could not be fetched: the service answered {}.{}", answer.status, later(answer.wait)))
        }
    }

    async fn answer(&self, request: reqwest::RequestBuilder) -> Result<Answer, Fault> {
        let fault = |error: reqwest::Error| {
            if error.is_connect() {
                Fault::Undone("The AI SENSE API could not be reached. Check the connection and try again.".to_string())
            } else if error.is_timeout() {
                Fault::Silent("The AI SENSE API did not answer in time.".to_string())
            } else {
                Fault::Silent("The connection to the AI SENSE API was lost.".to_string())
            }
        };
        let mut response = request.send().await.map_err(fault)?;
        let word = |name: &str| response.headers().get(name).and_then(|value| value.to_str().ok()).map(str::to_string);
        let mut answer = Answer {
            status: response.status().as_u16(),
            wait: word("retry-after").and_then(|value| value.parse().ok()),
            kind: word("content-type").unwrap_or_default(),
            bytes: Vec::new(),
        };
        while let Some(piece) = response.chunk().await.map_err(fault)? {
            if answer.bytes.len() + piece.len() > ANSWER_MAX {
                return Err(Fault::Silent("The answer is larger than this program reads.".to_string()));
            }
            answer.bytes.extend_from_slice(&piece);
        }
        Ok(answer)
    }
}

/// The JSON of an answer. In a stream of events it is the one with the number of the call.
fn read(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice(bytes).ok().filter(Value::is_object).or_else(|| {
        let events = std::str::from_utf8(bytes).ok()?.replace("\r\n", "\n");
        let data = |event: &str| event.lines().filter_map(|line| line.strip_prefix("data:")).collect::<Vec<_>>().join("\n");
        events.split("\n\n").filter_map(|event| serde_json::from_str::<Value>(&data(event)).ok()).find(|event| event["id"] == 1)
    })
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}
