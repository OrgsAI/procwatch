// procwatch -- a tiny, agent-aware process/memory dashboard.
// Pure Rust, zero dependencies. One binary. Shells out to the system tools
// that already know the answers: ps/lsof/sysctl/vm_stat/git.
//
//   procwatch                      # serves http://127.0.0.1:7788
//   procwatch 9000                 # pick a port
//   procwatch --review 600         # opt in: operator reviews the machine every 10 min
//   procwatch --llm "ollama run llama3.2"   # use a different local model CLI
//
// It only ever binds to 127.0.0.1 (localhost). It can kill processes, so it
// is deliberately not reachable off this machine.

mod operator;
mod sys;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

const INDEX: &str = include_str!("index.html");

const USAGE: &str = "\
procwatch [port] [--review SECS] [--llm \"CMD\"]

  port           listen port on 127.0.0.1 (default 7788)
  --review SECS  opt in to the proactive operator review loop, every SECS
                 seconds (off by default: each pass spends your own tokens)
  --llm CMD      local model CLI the operator thinks with; reads the prompt
                 on stdin, prints the reply (default: claude -p).
                 Also settable via the PROCWATCH_LLM env var.";

fn main() {
    let mut port: u16 = 7788;
    let mut review_secs: u64 = 0; // proactive review is opt-in
    let mut llm: Option<String> = std::env::var("PROCWATCH_LLM").ok();

    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            "--review" => {
                review_secs = args.next().and_then(|s| s.parse().ok()).unwrap_or(600)
            }
            "--llm" => llm = args.next(),
            other => match other.parse() {
                Ok(p) => port = p,
                Err(_) => {
                    eprintln!("procwatch: unknown argument `{other}`\n\n{USAGE}");
                    std::process::exit(2);
                }
            },
        }
    }

    let addr = format!("127.0.0.1:{}", port);
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("procwatch: cannot bind {addr}: {e}");
            std::process::exit(1);
        }
    };

    operator::init(llm, review_secs);
    println!("Activity Monitor 2.0 (procwatch; Rust, zero dependencies) -> http://{addr}  (ctrl-c to stop)");
    println!(
        "  operator: {} | proactive review: {}",
        operator::backend(),
        if review_secs > 0 {
            format!("every {review_secs}s")
        } else {
            "off (enable with --review 600)".to_string()
        }
    );

    for stream in listener.incoming() {
        if let Ok(s) = stream {
            // One thread per connection; requests are short and infrequent.
            std::thread::spawn(move || handle(s));
        }
    }
}

fn handle(mut stream: TcpStream) {
    let (method, path, body) = match read_request(&mut stream) {
        Some(r) => r,
        None => return,
    };

    let (route, query) = path.split_once('?').unwrap_or((path.as_str(), ""));
    match (method.as_str(), route) {
        ("GET", "/") => respond(&mut stream, "200 OK", "text/html; charset=utf-8", INDEX),
        ("GET", "/api/snapshot") => {
            respond(&mut stream, "200 OK", "application/json", &sys::snapshot_json())
        }
        ("GET", "/api/detail") => match query_pid(query) {
            Some(pid) => respond(&mut stream, "200 OK", "application/json", &sys::detail_json(pid)),
            None => respond(&mut stream, "400 Bad Request", "application/json", "{\"error\":\"pid?\"}"),
        },
        ("GET", "/api/tabs") => {
            respond(&mut stream, "200 OK", "application/json", &sys::tabs_json())
        }
        ("GET", "/api/config") => {
            respond(&mut stream, "200 OK", "application/json", &operator::config_json())
        }
        ("POST", "/api/ask") => {
            let q = json_field(&body, "q").unwrap_or_default();
            let pid = json_int(&body, "pid");
            respond(&mut stream, "200 OK", "application/json", &operator::ask(&q, pid))
        }
        ("GET", "/api/reviews") => {
            respond(&mut stream, "200 OK", "application/json", &operator::reviews_json())
        }
        ("POST", "/api/review") => {
            respond(&mut stream, "200 OK", "application/json", &operator::review_now())
        }
        ("POST", "/api/kill") => {
            let (pids, tree) = parse_kill(&body);
            respond(&mut stream, "200 OK", "application/json", &sys::kill(&pids, tree))
        }
        _ => respond(&mut stream, "404 Not Found", "text/plain", "not found"),
    }
}

/// Read one HTTP request: method, path, and (for POST) the body.
fn read_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    // Read until we have the full header block.
    let header_end = loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            break i;
        }
        if buf.len() > 1 << 20 {
            return None; // 1MB header guard
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.lines();
    let mut req = lines.next()?.split_whitespace();
    let method = req.next()?.to_string();
    let path = req.next()?.to_string();

    let content_len: usize = head
        .lines()
        .find_map(|l| {
            let l = l.to_ascii_lowercase();
            l.strip_prefix("content-length:")
                .and_then(|v| v.trim().parse().ok())
        })
        .unwrap_or(0);

    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    Some((method, path, String::from_utf8_lossy(&body).into_owned()))
}

fn respond(stream: &mut TcpStream, status: &str, ctype: &str, body: &str) {
    let msg = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(msg.as_bytes());
    let _ = stream.flush();
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Extract a JSON string field value (handles \" \\ \n \t \r escapes).
fn json_field(body: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let i = body.find(&pat)?;
    let after = body[i + pat.len()..].trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    let mut chars = after.chars();
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for ch in chars {
        if escaped {
            out.push(match ch {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            });
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

/// Extract a JSON integer field like "pid":123 (absent -> None).
fn json_int(body: &str, key: &str) -> Option<i32> {
    let pat = format!("\"{key}\"");
    let i = body.find(&pat)?;
    let after = body[i + pat.len()..].trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    let digits: String = after
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    digits.parse().ok()
}

/// Extract `pid` from a query string like "pid=123".
fn query_pid(query: &str) -> Option<i32> {
    query
        .split('&')
        .find_map(|kv| kv.strip_prefix("pid="))
        .and_then(|v| v.parse().ok())
}

/// Extract pids + tree flag from a tiny JSON body: {"pids":[1,2],"tree":true}
fn parse_kill(body: &str) -> (Vec<i32>, bool) {
    let tree = body.contains("\"tree\":true") || body.contains("\"tree\": true");
    let pids = match (body.find("\"pids\""), body.find('[')) {
        (Some(_), Some(open)) => {
            let close = body[open..].find(']').map(|i| open + i).unwrap_or(body.len());
            body[open + 1..close]
                .split(',')
                .filter_map(|s| s.trim().parse::<i32>().ok())
                .collect()
        }
        _ => Vec::new(),
    };
    (pids, tree)
}
