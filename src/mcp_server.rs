mod mcp_workspace;

use mcp_workspace::WorkspaceRoot;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;

const PROTOCOL_VERSION: &str = "2024-11-05";
const MAX_REQUEST_BYTES: usize = 1_048_576;
const MAX_FILE_BYTES: usize = 65_536;
const MAX_LIST_ENTRIES: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InitializationState {
    Uninitialized,
    AwaitingInitializedNotification,
    Initialized,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut workspace = std::env::current_dir().unwrap_or_else(|error| {
        eprintln!("dcode-mcp-server: cannot read current directory: {error}");
        std::process::exit(2);
    });
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--workspace" => {
                let Some(path) = args.next() else {
                    eprintln!("dcode-mcp-server: --workspace requires a path");
                    std::process::exit(2);
                };
                workspace = PathBuf::from(path);
            }
            "--help" | "-h" => {
                println!("Dcode read-only MCP workspace server\n\nUsage: dcode-mcp-server [--workspace PATH]\n\nSpeaks MCP JSON-RPC over stdio. Exposes workspace_info, list_files, and read_file; it never writes files. Unix builds use pinned, descriptor-relative no-follow access.");
                return;
            }
            "--version" | "-V" => {
                println!("dcode-mcp-server {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            other => {
                eprintln!("dcode-mcp-server: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let root = match WorkspaceRoot::open(&workspace) {
        Ok(root) => root,
        Err(error) => {
            eprintln!("dcode-mcp-server: cannot open workspace: {error}");
            std::process::exit(2);
        }
    };
    if let Err(error) = serve(&root) {
        eprintln!("dcode-mcp-server: {error}");
        std::process::exit(1);
    }
}

fn serve(root: &WorkspaceRoot) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = BufReader::new(stdin.lock());
    let mut output = stdout.lock();
    let mut initialization_state = InitializationState::Uninitialized;
    loop {
        let Some(line) = read_bounded_line(&mut input, MAX_REQUEST_BYTES)? else {
            return Ok(());
        };
        let response = match serde_json::from_slice::<Value>(&line) {
            Ok(request) => handle_message(&request, root, &mut initialization_state),
            Err(error) => Some(rpc_error(
                Value::Null,
                -32700,
                &format!("parse error: {error}"),
            )),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}

fn read_bounded_line<R: BufRead>(reader: &mut R, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if line.is_empty() {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unterminated JSON-RPC line",
            ));
        }
        let take = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |index| index + 1);
        if line.len().saturating_add(take) > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "JSON-RPC line exceeds the 1 MiB limit",
            ));
        }
        let complete = available[take - 1] == b'\n';
        line.extend_from_slice(&available[..take]);
        reader.consume(take);
        if complete {
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                line.clear();
                continue;
            }
            return Ok(Some(line));
        }
    }
}

fn handle_message(
    request: &Value,
    root: &WorkspaceRoot,
    initialization_state: &mut InitializationState,
) -> Option<Value> {
    let Some(object) = request.as_object() else {
        return Some(rpc_error(Value::Null, -32600, "invalid request"));
    };
    let id = object.get("id").cloned();
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return id.map(|id| rpc_error(id, -32600, "request must have a method"));
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return id.map(|id| rpc_error(id, -32600, "jsonrpc must be 2.0"));
    }
    let params = object.get("params").cloned().unwrap_or_else(|| json!({}));

    if id.is_none() {
        if method == "notifications/initialized"
            && *initialization_state == InitializationState::AwaitingInitializedNotification
        {
            *initialization_state = InitializationState::Initialized;
        }
        return None;
    }
    let id = id.unwrap_or(Value::Null);
    match method {
        "initialize" => {
            *initialization_state = InitializationState::AwaitingInitializedNotification;
            Some(rpc_result(
                id,
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "dcode-mcp-server", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "Read-only Dcode workspace inspection. File reads are limited to 64 KiB; list_files returns at most 100 direct children."
                }),
            ))
        }
        "ping" => Some(rpc_result(id, json!({}))),
        "tools/list" if *initialization_state == InitializationState::Initialized => {
            Some(rpc_result(id, tools_list()))
        }
        "tools/call" if *initialization_state == InitializationState::Initialized => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let result = call_tool(root, name, &arguments);
            Some(rpc_result(id, result))
        }
        "tools/list" | "tools/call" => Some(rpc_error(
            id,
            -32002,
            "server is not initialized; send notifications/initialized after initialize",
        )),
        _ => Some(rpc_error(id, -32601, "method not found")),
    }
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tools_list() -> Value {
    json!({"tools": [
        {
            "name": "workspace_info",
            "description": "Return the canonical root of this read-only workspace and the server's safety limits.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        },
        {
            "name": "list_files",
            "description": "List up to 100 direct children of a workspace-relative directory, reading at most 101 entries to report truncation. Symlink entries are shown as links; their targets are not read.",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Workspace-relative directory; defaults to the workspace root."}},
                "additionalProperties": false
            }
        },
        {
            "name": "read_file",
            "description": "Read one UTF-8 regular file inside the workspace, limited to 64 KiB. Absolute paths, traversal, and symlinks are rejected; Unix builds use pinned descriptor-relative no-follow opens.",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Workspace-relative file path."}},
                "required": ["path"],
                "additionalProperties": false
            }
        }
    ]})
}

fn call_tool(root: &WorkspaceRoot, name: &str, arguments: &Value) -> Value {
    let result = match name {
        "workspace_info" => {
            if !empty_arguments(arguments) {
                Err("workspace_info accepts no arguments".to_owned())
            } else {
                Ok(json!({
                    "root": root.path().display().to_string(),
                    "read_only": true,
                    "max_file_bytes": MAX_FILE_BYTES,
                    "max_list_entries": MAX_LIST_ENTRIES
                })
                .to_string())
            }
        }
        "list_files" => list_files(root, arguments),
        "read_file" => read_file(root, arguments),
        _ => Err(format!("unknown Dcode workspace tool: {name}")),
    };
    match result {
        Ok(text) => json!({"content": [{"type": "text", "text": text}], "isError": false}),
        Err(message) => json!({"content": [{"type": "text", "text": message}], "isError": true}),
    }
}

fn empty_arguments(arguments: &Value) -> bool {
    arguments
        .as_object()
        .is_some_and(|object| object.is_empty())
}

fn list_files(root: &WorkspaceRoot, arguments: &Value) -> Result<String, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be an object".to_owned())?;
    if object.keys().any(|key| key != "path") {
        return Err("list_files accepts only the path argument".into());
    }
    let relative = object.get("path").and_then(Value::as_str).unwrap_or(".");
    let directory = root.read_dir(relative)?;
    let mut entries = Vec::with_capacity(MAX_LIST_ENTRIES + 1);
    let mut truncated = false;
    for entry in directory.take(MAX_LIST_ENTRIES + 1) {
        let entry = entry.map_err(|error| format!("could not list directory: {error}"))?;
        if entries.len() == MAX_LIST_ENTRIES {
            truncated = true;
            break;
        }
        entries.push({
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = match entry.file_type() {
                Ok(file_type) if file_type.is_symlink() => "symlink",
                Ok(file_type) if file_type.is_dir() => "directory",
                Ok(file_type) if file_type.is_file() => "file",
                _ => "other",
            };
            json!({"name": name, "type": kind})
        });
    }
    entries.sort_by(|left, right| {
        left.get("name")
            .and_then(Value::as_str)
            .cmp(&right.get("name").and_then(Value::as_str))
    });
    Ok(json!({"entries": entries, "truncated": truncated}).to_string())
}

fn read_file(root: &WorkspaceRoot, arguments: &Value) -> Result<String, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be an object".to_owned())?;
    if object.keys().any(|key| key != "path") {
        return Err("read_file accepts only the path argument".into());
    }
    let relative = object
        .get("path")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| "read_file requires a non-empty path".to_owned())?;
    let file = root.open_file(relative)?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("could not inspect opened file: {error}"))?;
    if metadata.len() > MAX_FILE_BYTES as u64 {
        return Err(format!("file exceeds the {MAX_FILE_BYTES}-byte read limit"));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take((MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read file: {error}"))?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(format!("file exceeds the {MAX_FILE_BYTES}-byte read limit"));
    }
    String::from_utf8(bytes).map_err(|_| "file is not valid UTF-8 text".to_owned())
}

#[cfg(test)]
mod tests {
    use super::{
        call_tool, handle_message, read_bounded_line, tools_list, InitializationState,
        WorkspaceRoot, MAX_FILE_BYTES,
    };
    use serde_json::{json, Value};
    use std::fs;
    use std::io::{BufReader, Cursor};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("dcode-mcp-server-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn opened_root(temp: &TempDir) -> WorkspaceRoot {
        WorkspaceRoot::open(temp.path()).unwrap()
    }

    #[test]
    fn initialization_exposes_only_the_read_only_tool_capability() {
        let temp = TempDir::new();
        let root = opened_root(&temp);
        let mut initialization_state = InitializationState::Uninitialized;
        let response = handle_message(
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            &root,
            &mut initialization_state,
        )
        .unwrap();
        assert_eq!(response["result"]["capabilities"]["tools"], json!({}));
        assert_eq!(response["result"]["serverInfo"]["name"], "dcode-mcp-server");
        assert_eq!(
            initialization_state,
            InitializationState::AwaitingInitializedNotification
        );
        assert_eq!(tools_list()["tools"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn initialized_notification_before_initialize_does_not_enable_tools() {
        let temp = TempDir::new();
        let root = opened_root(&temp);
        let mut initialization_state = InitializationState::Uninitialized;

        assert!(handle_message(
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            &root,
            &mut initialization_state,
        )
        .is_none());
        assert_eq!(initialization_state, InitializationState::Uninitialized);

        let response = handle_message(
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"workspace_info","arguments":{}}}),
            &root,
            &mut initialization_state,
        )
        .unwrap();
        assert_eq!(response["error"]["code"], -32002);
        assert_eq!(initialization_state, InitializationState::Uninitialized);
    }

    #[test]
    fn notifications_initialize_and_tool_calls_return_mcp_content() {
        let temp = TempDir::new();
        fs::write(temp.path().join("hello.rs"), "fn main() {}\n").unwrap();
        let root = opened_root(&temp);
        let mut initialization_state = InitializationState::Uninitialized;
        handle_message(
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            &root,
            &mut initialization_state,
        );
        assert!(handle_message(
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            &root,
            &mut initialization_state,
        )
        .is_none());
        assert_eq!(initialization_state, InitializationState::Initialized);
        let response = handle_message(
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"hello.rs"}}}),
            &root,
            &mut initialization_state,
        )
        .unwrap();
        assert_eq!(response["result"]["content"][0]["text"], "fn main() {}\n");
        assert_eq!(response["result"]["isError"], false);
    }

    #[test]
    fn workspace_reads_reject_absolute_paths_parent_traversal_and_symlinks() {
        let temp = TempDir::new();
        let outside = TempDir::new();
        fs::write(outside.path().join("secret.txt"), "do not read").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            temp.path().join("shortcut"),
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), temp.path().join("jump")).unwrap();
        let root = opened_root(&temp);
        for path in ["../secret.txt", outside.path().to_str().unwrap()] {
            let result = call_tool(&root, "read_file", &json!({"path":path}));
            assert_eq!(result["isError"], true);
        }
        #[cfg(unix)]
        {
            let result = call_tool(&root, "read_file", &json!({"path":"shortcut"}));
            assert_eq!(result["isError"], true);
            assert!(result["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("symlink"));
            let nested = call_tool(&root, "read_file", &json!({"path":"jump/secret.txt"}));
            assert_eq!(nested["isError"], true);
            assert!(nested["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("symlink"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn pinned_root_cannot_be_redirected_by_replacing_its_path_with_a_symlink() {
        let temp = TempDir::new();
        let workspace_path = temp.path().join("workspace");
        let outside_path = temp.path().join("outside");
        let moved_path = temp.path().join("moved-workspace");
        fs::create_dir_all(&workspace_path).unwrap();
        fs::create_dir_all(&outside_path).unwrap();
        fs::write(outside_path.join("secret.txt"), "outside secret").unwrap();
        let root = WorkspaceRoot::open(&workspace_path).unwrap();

        fs::rename(&workspace_path, &moved_path).unwrap();
        std::os::unix::fs::symlink(&outside_path, &workspace_path).unwrap();

        let result = call_tool(&root, "read_file", &json!({"path":"secret.txt"}));
        assert_eq!(result["isError"], true);
        assert!(!result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("outside secret"));
    }

    #[test]
    fn workspace_reads_enforce_file_size_and_utf8_limits() {
        let temp = TempDir::new();
        fs::write(
            temp.path().join("large.txt"),
            vec![b'x'; MAX_FILE_BYTES + 1],
        )
        .unwrap();
        fs::write(temp.path().join("binary.bin"), [0xff, 0xfe]).unwrap();
        let root = opened_root(&temp);
        assert_eq!(
            call_tool(&root, "read_file", &json!({"path":"large.txt"}))["isError"],
            true
        );
        assert!(
            call_tool(&root, "read_file", &json!({"path":"binary.bin"}))["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("UTF-8")
        );
    }

    #[test]
    fn list_files_is_bounded_and_never_follows_symlink_entries() {
        let temp = TempDir::new();
        for index in 0..105 {
            fs::write(temp.path().join(format!("file-{index:03}.txt")), "x").unwrap();
        }
        #[cfg(unix)]
        {
            let links = temp.path().join("links");
            fs::create_dir(&links).unwrap();
            std::os::unix::fs::symlink(temp.path().join("file-000.txt"), links.join("link"))
                .unwrap();
        }
        let root = opened_root(&temp);
        let result = call_tool(&root, "list_files", &json!({"path":"."}));
        let content: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(content["entries"].as_array().unwrap().len(), 100);
        assert_eq!(content["truncated"], true);
        #[cfg(unix)]
        {
            let links = call_tool(&root, "list_files", &json!({"path":"links"}));
            let links: Value =
                serde_json::from_str(links["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(links["entries"][0]["name"], "link");
            assert_eq!(links["entries"][0]["type"], "symlink");
        }
    }

    #[test]
    fn json_rpc_line_reader_caps_unterminated_input() {
        let input = vec![b'x'; 12];
        let mut reader = BufReader::new(Cursor::new(input));
        let error = read_bounded_line(&mut reader, 8).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }
}
