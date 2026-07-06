// The process operator: a reasoning agent with oversight over this machine's
// processes. It thinks via a local LLM CLI you already have -- by default
// `claude -p` (your Claude Code subscription, no API key), overridable with
// PROCWATCH_LLM or --llm to any command that reads a prompt on stdin and
// prints a reply (e.g. `ollama run llama3.2`, `codex exec`, `llm`). It sees a
// compact machine-state context, answers questions, and PROPOSES actions --
// it never executes them. Every kill still routes through the human confirm
// + /api/kill gate.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::sys;

// ---- backend config -------------------------------------------------------

const DEFAULT_LLM: &str = "claude -p";

fn llm_cmd_cell() -> &'static OnceLock<String> {
    static CMD: OnceLock<String> = OnceLock::new();
    &CMD
}

fn review_secs_cell() -> &'static OnceLock<u64> {
    static SECS: OnceLock<u64> = OnceLock::new();
    &SECS
}

/// Configure the operator once at startup: LLM command (from --llm /
/// PROCWATCH_LLM; None = default `claude -p`) and the proactive review
/// interval (0 = off). Starts the review loop if enabled.
pub fn init(cmd: Option<String>, review_secs: u64) {
    if let Some(c) = cmd {
        let _ = llm_cmd_cell().set(c);
    }
    let _ = review_secs_cell().set(review_secs);
    start_proactive(review_secs);
}

fn llm_cmd() -> String {
    llm_cmd_cell().get().cloned().unwrap_or_else(|| DEFAULT_LLM.to_string())
}

/// The configured backend command, for startup logging.
pub fn backend() -> String {
    llm_cmd()
}

/// Is the backend's executable (first token of the command) on PATH?
fn llm_available() -> bool {
    let cmd = llm_cmd();
    let bin = cmd.split_whitespace().next().unwrap_or("");
    if bin.is_empty() {
        return false;
    }
    Command::new("sh")
        .args(["-c", &format!("command -v {bin} >/dev/null 2>&1")])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Backend status for the UI: which command, whether it resolves, review cadence.
pub fn config_json() -> String {
    format!(
        "{{\"llm\":\"{}\",\"available\":{},\"review_secs\":{}}}",
        sys::esc(&llm_cmd()),
        llm_available(),
        review_secs_cell().get().copied().unwrap_or(0)
    )
}

const SYSTEM: &str = "\
You are the Process Operator for this Mac: a resource steward with oversight over its \
running processes and memory. You reason from the machine state provided and answer the \
human plainly and concisely.

Custody: SHADOW. You PROPOSE, you never execute. You cannot kill anything; the human \
confirms every action. Prefer the cheapest lever (leave it, or note it) over killing. \
Never propose killing: system processes (kernel_task, launchd, WindowServer, loginwindow, \
coreaudiod, mds, cfprefsd, hidd, powerd), pid <= 1, or a claude session that may be mid \
build/commit. A dev server not listening on any port, or leaked waiter shells, are safe.

Answer in a few sentences, no preamble. If (and only if) you want to propose stopping \
specific processes, end your reply with a final line exactly:\nPROPOSE_KILL: <comma-separated pids>\n\
Otherwise do not include that line.";

// ---- LLM bridge -----------------------------------------------------------

// Run the configured command via `sh -c` (so users can write pipes/quotes),
// prompt on stdin, reply on stdout.
fn run_llm(prompt: &str) -> Result<String, String> {
    let cmd = llm_cmd();
    let mut child = Command::new("sh")
        .args(["-c", &cmd])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot launch `{cmd}`: {e}"))?;
    // Write the prompt to stdin, then drop the handle to signal EOF.
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(prompt.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if stdout.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(if err.trim().is_empty() {
            format!("`{cmd}` returned no output")
        } else {
            err.trim().to_string()
        });
    }
    Ok(stdout)
}

/// Split a reply into (human text, proposed kill pids), stripping the marker line.
fn parse_proposal(reply: &str) -> (String, Vec<i32>) {
    let mut pids = Vec::new();
    let mut kept = Vec::new();
    for line in reply.lines() {
        if let Some(rest) = line.trim().strip_prefix("PROPOSE_KILL:") {
            for tok in rest.split(',') {
                if let Ok(n) = tok.trim().parse::<i32>() {
                    pids.push(n);
                }
            }
        } else {
            kept.push(line);
        }
    }
    (kept.join("\n").trim().to_string(), pids)
}

/// Answer a question, optionally focused on one process (pid).
pub fn ask(question: &str, pid: Option<i32>) -> String {
    let mut ctx = sys::context_summary();
    if let Some(p) = pid {
        ctx.push_str("\n\nPROCESS IN FOCUS (json):\n");
        ctx.push_str(&sys::detail_json(p));
    }
    let prompt =
        format!("{SYSTEM}\n\n=== MACHINE STATE ===\n{ctx}\n\n=== HUMAN ===\n{question}\n");
    match run_llm(&prompt) {
        Ok(reply) => {
            let (text, pids) = parse_proposal(&reply);
            let plist = pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
            format!(
                "{{\"answer\":\"{}\",\"propose_kill\":[{}]}}",
                sys::esc(&text),
                plist
            )
        }
        Err(e) => format!(
            "{{\"answer\":\"{}\",\"propose_kill\":[]}}",
            sys::esc(&format!("operator unavailable: {e}"))
        ),
    }
}

// ---- proactive review -----------------------------------------------------

fn store() -> &'static Mutex<Vec<(u64, String)>> {
    static REVIEWS: OnceLock<Mutex<Vec<(u64, String)>>> = OnceLock::new();
    REVIEWS.get_or_init(|| Mutex::new(Vec::new()))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn review_once() {
    let ctx = sys::context_summary();
    let prompt = format!(
        "{SYSTEM}\n\n=== MACHINE STATE ===\n{ctx}\n\n=== TASK ===\n\
        Proactively review this machine. In 1-4 short bullet points flag only what is worth \
        my attention (dead dev servers, memory pressure, idle sessions, anomalies). If nothing \
        stands out, reply exactly: nothing notable. Only propose kills if clearly safe."
    );
    if let Ok(reply) = run_llm(&prompt) {
        let (text, _) = parse_proposal(&reply);
        let mut v = store().lock().unwrap();
        v.push((now(), text));
        let n = v.len();
        if n > 20 {
            v.drain(0..n - 20);
        }
    }
}

/// Trigger a review immediately and return the feed.
pub fn review_now() -> String {
    review_once();
    reviews_json()
}

pub fn reviews_json() -> String {
    let v = store().lock().unwrap();
    let items: Vec<String> = v
        .iter()
        .rev()
        .map(|(t, s)| format!("{{\"t\":{},\"text\":\"{}\"}}", t, sys::esc(s)))
        .collect();
    format!("{{\"reviews\":[{}]}}", items.join(","))
}

/// Spawn the background review loop. OPT-IN (0 = off, the default): every pass
/// spends the user's own tokens/compute, so it never runs unless asked for.
/// First pass after a short delay, then every `interval_secs`.
fn start_proactive(interval_secs: u64) {
    if interval_secs == 0 {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(25));
        loop {
            review_once();
            std::thread::sleep(Duration::from_secs(interval_secs));
        }
    });
}
